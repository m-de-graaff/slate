//! Pure: what ffmpeg and ffprobe are asked, and how their answers are read.

use serde::Deserialize;

/// One address ffmpeg reads from, with what the site expects to be sent along.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Input {
    pub url: String,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    /// The value of a `Cookie` header: `a=1; b=2`.
    pub cookies: Option<String>,
}

/// Only what goes through the proxy. No `file`, no `rtmp`, no `udp`: an address from a page
/// or a playlist must not make ffmpeg read this PC's files or connect another way.
const PROTOCOLS: &str = "http,https,tcp,tls,crypto,httpproxy";

/// Arguments that make ffmpeg read `inputs` through the proxy and write fragmented MP4,
/// streams copied as they are, to its standard output. Progress goes to standard error.
pub fn download_args(proxy_url: &str, inputs: &[Input]) -> Vec<String> {
    let mut args: Vec<String> =
        ["-nostdin", "-hide_banner", "-loglevel", "info", "-nostats", "-progress", "pipe:2"].map(String::from).to_vec();
    for input in inputs {
        args.extend(["-protocol_whitelist", PROTOCOLS, "-http_proxy", proxy_url].map(String::from));
        // Give up on a connection that has been silent for 30 seconds.
        args.extend(["-rw_timeout", "30000000"].map(String::from));
        if let Some(agent) = &input.user_agent {
            args.extend(["-user_agent".to_string(), agent.clone()]);
        }
        if let Some(referer) = &input.referer {
            args.extend(["-referer".to_string(), referer.clone()]);
        }
        if let Some(cookies) = &input.cookies {
            args.extend(["-headers".to_string(), format!("Cookie: {cookies}\r\n")]);
        }
        args.extend(["-i".to_string(), input.url.clone()]);
    }
    if inputs.len() > 1 {
        // Picture from the first address, sound from the second.
        args.extend(["-map", "0:v:0", "-map", "1:a:0"].map(String::from));
    }
    if inputs.iter().any(|input| is_playlist(&input.url)) {
        // HLS pieces are MPEG-TS, whose AAC sound MP4 cannot hold as it is. The filter
        // passes sound that is already in MP4's form unchanged.
        args.extend(["-bsf:a", "aac_adtstoasc"].map(String::from));
    }
    args.extend(
        ["-sn", "-dn", "-c", "copy", "-movflags", "frag_keyframe+empty_moov+default_base_moof", "-f", "mp4", "pipe:1"]
            .map(String::from),
    );
    args
}

/// Arguments that make ffmpeg repackage MPEG-TS pieces, joined on its standard input, as
/// fragmented MP4. The app fetches the pieces itself, several at a time.
pub fn remux_args() -> Vec<String> {
    [
        "-nostdin", "-hide_banner", "-loglevel", "info", "-nostats", "-progress", "pipe:2",
        "-f", "mpegts", "-i", "pipe:0",
        "-sn", "-dn", "-c", "copy", "-bsf:a", "aac_adtstoasc",
        "-movflags", "frag_keyframe+empty_moov+default_base_moof", "-f", "mp4", "pipe:1",
    ]
    .map(String::from)
    .to_vec()
}

/// True for the address of an HLS playlist.
pub fn is_playlist(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| u.path().to_ascii_lowercase().ends_with(".m3u8"))
}

/// Arguments that make ffprobe describe a stream given on its standard input.
pub fn probe_args() -> Vec<String> {
    ["-v", "error", "-show_entries", "stream=codec_type,codec_name,profile,level,width,height", "-of", "json", "-i", "pipe:0"]
        .map(String::from)
        .to_vec()
}

/// Arguments that make ffmpeg turn the first picture of its standard input into a JPEG.
pub fn poster_args() -> Vec<String> {
    ["-nostdin", "-hide_banner", "-loglevel", "error", "-i", "pipe:0", "-frames:v", "1", "-vf", "scale=480:-2", "-f", "image2pipe", "-c:v", "mjpeg", "-q:v", "4", "pipe:1"]
        .map(String::from)
        .to_vec()
}

/// What one line of ffmpeg's standard error says.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// How far the output has got, in milliseconds.
    OutTime(u64),
    /// The length of an input, in milliseconds.
    Duration(u64),
    /// Part of the progress report that is of no interest.
    Noise,
    /// Something ffmpeg said.
    Text(String),
}

fn clock_ms(text: &str) -> Option<u64> {
    let mut parts = text.trim().split(':');
    let (h, m, s) = (parts.next()?, parts.next()?, parts.next()?);
    let seconds: f64 = s.parse().ok()?;
    let whole = h.parse::<u64>().ok()? * 3600 + m.parse::<u64>().ok()? * 60;
    Some(whole * 1000 + (seconds * 1000.0).round() as u64)
}

const PROGRESS_KEYS: [&str; 12] = [
    "frame", "fps", "bitrate", "total_size", "out_time_us", "out_time_ms", "out_time", "dup_frames", "drop_frames", "speed",
    "progress", "stream_",
];

pub fn read_line(line: &str) -> Line {
    let line = line.trim();
    if let Some((key, value)) = line.split_once('=') {
        if key == "out_time_us" {
            return value.trim().parse::<i64>().map_or(Line::Noise, |us| Line::OutTime(us.max(0) as u64 / 1000));
        }
        if PROGRESS_KEYS.iter().any(|known| key == *known || (known.ends_with('_') && key.starts_with(known))) {
            return Line::Noise;
        }
    }
    if let Some(rest) = line.strip_prefix("Duration:") {
        if let Some(ms) = rest.split(',').next().and_then(clock_ms) {
            return Line::Duration(ms);
        }
    }
    if line.is_empty() {
        Line::Noise
    } else {
        Line::Text(line.to_string())
    }
}

/// Why a download failed, from what ffmpeg said last. One of the codes the UI knows.
pub fn failure_code(said: &[String]) -> &'static str {
    let all = said.join("\n").to_ascii_lowercase();
    if all.contains("http error 4") || all.contains("server returned 4") || all.contains("http error 5") || all.contains("server returned 5") {
        "refused"
    } else if all.contains("invalid data found") || all.contains("could not find tag for codec") || all.contains("not currently supported in container") {
        "unsupported"
    } else if all.contains("timed out") || all.contains("failed to resolve") || all.contains("connection") || all.contains("i/o error") {
        "network"
    } else {
        "failed"
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub width: u32,
    pub height: u32,
    /// The type string a Media Source needs: `video/mp4; codecs="…"`.
    pub mime: String,
}

#[derive(Deserialize)]
struct ProbeOut {
    #[serde(default)]
    streams: Vec<ProbeStream>,
}

#[derive(Deserialize)]
struct ProbeStream {
    #[serde(default)]
    codec_type: String,
    #[serde(default)]
    codec_name: String,
    #[serde(default)]
    profile: String,
    #[serde(default)]
    level: i64,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
}

fn video_codec(stream: &ProbeStream) -> Option<String> {
    let level = stream.level.clamp(0, 255);
    Some(match stream.codec_name.as_str() {
        "h264" => {
            let (profile, constraints) = match stream.profile.as_str() {
                "Constrained Baseline" => (0x42, 0xe0),
                "Baseline" => (0x42, 0x00),
                "Main" => (0x4d, 0x40),
                "Extended" => (0x58, 0x00),
                "High 10" | "High 10 Intra" => (0x6e, 0x00),
                "High 4:2:2" | "High 4:2:2 Intra" => (0x7a, 0x00),
                "High 4:4:4 Predictive" | "High 4:4:4 Intra" => (0xf4, 0x00),
                _ => (0x64, 0x00),
            };
            format!("avc1.{profile:02x}{constraints:02x}{:02x}", if level == 0 { 40 } else { level })
        }
        "hevc" => {
            let (profile, compat) = if stream.profile == "Main 10" { (2, 4) } else { (1, 6) };
            format!("hev1.{profile}.{compat}.L{}.B0", if level == 0 { 120 } else { level })
        }
        "vp9" => format!("vp09.00.{:02}.08", if level == 0 { 40 } else { level }),
        "av1" => "av01.0.08M.08".to_string(),
        _ => return None,
    })
}

fn audio_codec(stream: &ProbeStream) -> Option<String> {
    Some(match stream.codec_name.as_str() {
        "aac" if stream.profile.starts_with("HE-AACv2") => "mp4a.40.29".to_string(),
        "aac" if stream.profile.starts_with("HE-AAC") => "mp4a.40.5".to_string(),
        "aac" => "mp4a.40.2".to_string(),
        "mp3" => "mp4a.6b".to_string(),
        "opus" => "opus".to_string(),
        "flac" => "flac".to_string(),
        "ac3" => "ac-3".to_string(),
        "eac3" => "ec-3".to_string(),
        _ => return None,
    })
}

/// Reads ffprobe's JSON. `None` if it describes nothing a player could take.
pub fn parse_probe(json: &str) -> Option<Probe> {
    let out: ProbeOut = serde_json::from_str(json).ok()?;
    let video = out.streams.iter().find(|s| s.codec_type == "video");
    let audio = out.streams.iter().find(|s| s.codec_type == "audio");
    let codecs: Vec<String> = [video.and_then(video_codec), audio.and_then(audio_codec)].into_iter().flatten().collect();
    if codecs.is_empty() {
        return None;
    }
    Some(Probe {
        width: video.map_or(0, |v| v.width),
        height: video.map_or(0, |v| v.height),
        mime: format!("{}/mp4; codecs=\"{}\"", if video.is_some() { "video" } else { "audio" }, codecs.join(", ")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_address_is_read_through_the_proxy_and_copied_to_a_pipe() {
        let input = Input {
            url: "https://cdn.example/v.m3u8".into(),
            referer: Some("https://site.example/watch".into()),
            user_agent: Some("UA/1".into()),
            cookies: Some("sid=1; theme=dark".into()),
        };
        let args = download_args("http://127.0.0.1:5555", &[input]);
        let text = args.join(" ");
        assert!(text.contains("-http_proxy http://127.0.0.1:5555 "), "{text}");
        assert!(text.contains("-protocol_whitelist http,https,tcp,tls,crypto,httpproxy "), "{text}");
        assert!(text.contains("-referer https://site.example/watch "), "{text}");
        assert!(text.contains("-user_agent UA/1 "), "{text}");
        assert!(text.ends_with("-sn -dn -c copy -movflags frag_keyframe+empty_moov+default_base_moof -f mp4 pipe:1"), "{text}");
        assert!(!text.contains("-map"), "{text}");
        assert!(text.contains("-bsf:a aac_adtstoasc "), "{text}");
        // Everything about an input comes before its address.
        let at = args.iter().position(|a| a == "-i").unwrap();
        assert_eq!(args[at + 1], "https://cdn.example/v.m3u8");
        let headers = args.iter().position(|a| a == "-headers").unwrap();
        assert!(headers < at);
        assert_eq!(args[headers + 1], "Cookie: sid=1; theme=dark\r\n");
    }

    #[test]
    fn two_addresses_are_joined_as_picture_and_sound() {
        let inputs = [Input { url: "https://a/v".into(), ..Input::default() }, Input { url: "https://a/a".into(), ..Input::default() }];
        let args = download_args("http://127.0.0.1:1", &inputs);
        assert_eq!(args.iter().filter(|a| *a == "-http_proxy").count(), 2);
        assert_eq!(args.iter().filter(|a| *a == "-protocol_whitelist").count(), 2);
        assert!(args.join(" ").contains("-map 0:v:0 -map 1:a:0 -sn"));
        assert!(!args.iter().any(|a| a == "-referer" || a == "-headers" || a == "-user_agent" || a == "-bsf:a"));
    }

    #[test]
    fn progress_and_durations_are_read_from_standard_error() {
        assert_eq!(read_line("out_time_us=1500000"), Line::OutTime(1500));
        assert_eq!(read_line("out_time_us=-9223372036854775807"), Line::OutTime(0));
        assert_eq!(read_line("out_time_us=N/A"), Line::Noise);
        assert_eq!(read_line("  Duration: 00:01:02.50, start: 0.000000, bitrate: 2045 kb/s"), Line::Duration(62_500));
        assert_eq!(read_line("  Duration: N/A, start: 0.000000, bitrate: N/A"), Line::Text("Duration: N/A, start: 0.000000, bitrate: N/A".into()));
        for noise in ["progress=continue", "total_size=4096", "speed=12.5x", "stream_0_0_q=-1.0", "out_time=00:00:01.5", ""] {
            assert_eq!(read_line(noise), Line::Noise, "{noise}");
        }
        assert_eq!(read_line("[https @ 0x1] HTTP error 403 Forbidden"), Line::Text("[https @ 0x1] HTTP error 403 Forbidden".into()));
    }

    #[test]
    fn failures_are_put_into_a_few_kinds() {
        let said = |text: &str| vec![text.to_string()];
        assert_eq!(failure_code(&said("[https @ 0x1] HTTP error 403 Forbidden")), "refused");
        assert_eq!(failure_code(&said("Server returned 404 Not Found")), "refused");
        assert_eq!(failure_code(&said("x: Invalid data found when processing input")), "unsupported");
        assert_eq!(failure_code(&said("Connection to tcp://x timed out")), "network");
        assert_eq!(failure_code(&said("something else")), "failed");
        assert_eq!(failure_code(&[]), "failed");
    }

    #[test]
    fn the_type_string_is_built_from_what_ffprobe_reports() {
        let json = r#"{"programs":[],"streams":[
            {"codec_name":"h264","profile":"Constrained Baseline","codec_type":"video","width":640,"height":360,"level":30},
            {"codec_name":"aac","profile":"LC","codec_type":"audio"}]}"#;
        let probe = parse_probe(json).unwrap();
        assert_eq!(probe.mime, "video/mp4; codecs=\"avc1.42e01e, mp4a.40.2\"");
        assert_eq!((probe.width, probe.height), (640, 360));
        let high = r#"{"streams":[{"codec_name":"h264","profile":"High","codec_type":"video","width":1920,"height":1080,"level":40}]}"#;
        assert_eq!(parse_probe(high).unwrap().mime, "video/mp4; codecs=\"avc1.640028\"");
        let sound = r#"{"streams":[{"codec_name":"aac","profile":"HE-AAC","codec_type":"audio"}]}"#;
        assert_eq!(parse_probe(sound).unwrap().mime, "audio/mp4; codecs=\"mp4a.40.5\"");
        let hevc = r#"{"streams":[{"codec_name":"hevc","profile":"Main 10","codec_type":"video","width":3840,"height":2160,"level":150},{"codec_name":"opus","codec_type":"audio"}]}"#;
        assert_eq!(parse_probe(hevc).unwrap().mime, "video/mp4; codecs=\"hev1.2.4.L150.B0, opus\"");
        assert_eq!(parse_probe(r#"{"streams":[{"codec_name":"mjpeg","codec_type":"video"}]}"#), None);
        assert_eq!(parse_probe(r#"{"streams":[]}"#), None);
        assert_eq!(parse_probe("not json"), None);
    }
}
