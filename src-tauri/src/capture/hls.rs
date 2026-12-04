//! Pure: reading HLS playlists. A master playlist lists the same video at several qualities;
//! only the best one is fetched. A media playlist lists the pieces of one quality.

use url::Url;

#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    pub url: String,
    pub bandwidth: u64,
    pub height: u32,
    /// The `GROUP-ID` of the separate sound this quality plays with, if any.
    pub audio: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rendition {
    pub group: String,
    pub url: String,
    pub default: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub segments: Vec<String>,
    /// Seconds, summed from `#EXTINF`.
    pub duration_ms: u64,
    /// Pieces are encrypted (`#EXT-X-KEY` other than `NONE`).
    pub encrypted: bool,
    /// Pieces are fragmented MP4 with an initialisation section (`#EXT-X-MAP`).
    pub init: Option<String>,
    /// The list is complete (`#EXT-X-ENDLIST`); without it the stream is live.
    pub ended: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Playlist {
    Master { variants: Vec<Variant>, audio: Vec<Rendition> },
    Media(Media),
}

/// The value of `key` in an attribute list such as `BANDWIDTH=800000,CODECS="a,b"`.
fn attribute(list: &str, key: &str) -> Option<String> {
    let mut rest = list;
    while !rest.is_empty() {
        let (name, after) = rest.split_once('=')?;
        let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
            let end = quoted.find('"')?;
            (&quoted[..end], quoted[end + 1..].trim_start_matches(','))
        } else {
            match after.split_once(',') {
                Some((value, next)) => (value, next),
                None => (after, ""),
            }
        };
        if name.trim().eq_ignore_ascii_case(key) {
            return Some(value.to_string());
        }
        rest = next;
    }
    None
}

fn resolve(base: &Url, reference: &str) -> Option<String> {
    let url = base.join(reference.trim()).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

/// Reads a playlist fetched from `base`. `None` if it is not one.
pub fn parse(text: &str, base: &str) -> Option<Playlist> {
    let base = Url::parse(base).ok()?;
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    if lines.next()? != "#EXTM3U" {
        return None;
    }
    let (mut variants, mut audio) = (Vec::new(), Vec::new());
    let mut pending: Option<(u64, u32, Option<String>)> = None;
    let mut media = Media { segments: Vec::new(), duration_ms: 0, encrypted: false, init: None, ended: false };
    for line in lines {
        if let Some(list) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let bandwidth = attribute(list, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0);
            let height = attribute(list, "RESOLUTION")
                .and_then(|r| r.split_once(['x', 'X']).and_then(|(_, h)| h.parse().ok()))
                .unwrap_or(0);
            pending = Some((bandwidth, height, attribute(list, "AUDIO")));
        } else if let Some(list) = line.strip_prefix("#EXT-X-MEDIA:") {
            let is_audio = attribute(list, "TYPE").is_some_and(|t| t.eq_ignore_ascii_case("AUDIO"));
            if let (true, Some(group), Some(uri)) = (is_audio, attribute(list, "GROUP-ID"), attribute(list, "URI")) {
                if let Some(url) = resolve(&base, &uri) {
                    let default = attribute(list, "DEFAULT").is_some_and(|d| d.eq_ignore_ascii_case("YES"));
                    audio.push(Rendition { group, url, default });
                }
            }
        } else if let Some(info) = line.strip_prefix("#EXTINF:") {
            let seconds: f64 = info.split(',').next().and_then(|s| s.trim().parse().ok()).unwrap_or(0.0);
            media.duration_ms += (seconds * 1000.0).round() as u64;
        } else if let Some(list) = line.strip_prefix("#EXT-X-KEY:") {
            if !attribute(list, "METHOD").is_some_and(|m| m.eq_ignore_ascii_case("NONE")) {
                media.encrypted = true;
            }
        } else if let Some(list) = line.strip_prefix("#EXT-X-MAP:") {
            media.init = attribute(list, "URI").and_then(|uri| resolve(&base, &uri));
        } else if line == "#EXT-X-ENDLIST" {
            media.ended = true;
        } else if line.starts_with('#') {
            continue;
        } else if let Some((bandwidth, height, audio_group)) = pending.take() {
            if let Some(url) = resolve(&base, line) {
                variants.push(Variant { url, bandwidth, height, audio: audio_group });
            }
        } else if let Some(url) = resolve(&base, line) {
            media.segments.push(url);
        }
    }
    if !variants.is_empty() {
        Some(Playlist::Master { variants, audio })
    } else {
        Some(Playlist::Media(media))
    }
}

/// The quality to save: the tallest picture, then the highest bit rate.
pub fn best(variants: &[Variant]) -> Option<&Variant> {
    variants.iter().max_by_key(|v| (v.height, v.bandwidth))
}

/// The separate sound that goes with `variant`, if it has one: the group's default, else its first.
pub fn sound_for<'a>(variant: &Variant, audio: &'a [Rendition]) -> Option<&'a Rendition> {
    let group = variant.audio.as_deref()?;
    let in_group: Vec<&Rendition> = audio.iter().filter(|r| r.group == group).collect();
    in_group.iter().find(|r| r.default).or(in_group.first()).copied()
}

/// True when the app can fetch the pieces itself and hand them to ffmpeg joined: a complete,
/// unencrypted list of MPEG-TS pieces. Anything else is left to ffmpeg.
pub fn fetchable(media: &Media) -> bool {
    media.ended && !media.encrypted && media.init.is_none() && !media.segments.is_empty()
}

/// Two playlist addresses that are most likely the same video: on the same host, in the same
/// folder. A player loads the master playlist and then the one quality it picked.
pub fn same_video(a: &str, b: &str) -> bool {
    let (Ok(a), Ok(b)) = (Url::parse(a), Url::parse(b)) else { return false };
    let folder = |u: &Url| u.path().rsplit_once('/').map(|(dir, _)| dir.to_string()).unwrap_or_default();
    a.host_str() == b.host_str() && folder(&a) == folder(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MASTER: &str = "#EXTM3U
#EXT-X-VERSION:3
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"en\",DEFAULT=NO,URI=\"audio/en2.m3u8\"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"en\",DEFAULT=YES,URI=\"audio/en.m3u8\"
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\"
index-v1-a1.m3u8?token=x
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080,AUDIO=\"aud\"
/hls/1080/index-v1-a1.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720
https://other.example/720.m3u8
";

    const MEDIA: &str = "#EXTM3U
#EXT-X-TARGETDURATION:4
#EXTINF:4.000,
seg-1.ts
#EXTINF:3.5,
seg-2.ts?t=1
#EXT-X-ENDLIST
";

    #[test]
    fn a_master_playlist_lists_its_qualities_and_the_best_is_chosen() {
        let Some(Playlist::Master { variants, audio }) = parse(MASTER, "https://cdn.example/hls/v/master.m3u8?token=x") else {
            panic!("not a master playlist")
        };
        assert_eq!(variants.len(), 3);
        assert_eq!(variants[0].url, "https://cdn.example/hls/v/index-v1-a1.m3u8?token=x");
        assert_eq!((variants[0].bandwidth, variants[0].height), (800_000, 360));
        let chosen = best(&variants).unwrap();
        assert_eq!(chosen.url, "https://cdn.example/hls/1080/index-v1-a1.m3u8");
        assert_eq!(sound_for(chosen, &audio).unwrap().url, "https://cdn.example/hls/v/audio/en.m3u8", "the default rendition");
        assert_eq!(sound_for(&variants[0], &audio), None);
    }

    #[test]
    fn a_media_playlist_lists_its_pieces_and_length() {
        let Some(Playlist::Media(media)) = parse(MEDIA, "https://cdn.example/a/index.m3u8") else { panic!() };
        assert_eq!(media.segments, ["https://cdn.example/a/seg-1.ts", "https://cdn.example/a/seg-2.ts?t=1"]);
        assert_eq!(media.duration_ms, 7500);
        assert!(media.ended && fetchable(&media));
    }

    #[test]
    fn encrypted_fmp4_or_live_lists_are_left_to_ffmpeg() {
        let with = |extra: &str| {
            let text = MEDIA.replace("#EXT-X-TARGETDURATION:4\n", &format!("#EXT-X-TARGETDURATION:4\n{extra}\n"));
            let Some(Playlist::Media(media)) = parse(&text, "https://cdn.example/a/i.m3u8") else { panic!() };
            media
        };
        assert!(!fetchable(&with("#EXT-X-KEY:METHOD=AES-128,URI=\"k.key\"")));
        assert!(fetchable(&with("#EXT-X-KEY:METHOD=NONE")));
        let fmp4 = with("#EXT-X-MAP:URI=\"init.mp4\"");
        assert_eq!(fmp4.init.as_deref(), Some("https://cdn.example/a/init.mp4"));
        assert!(!fetchable(&fmp4));
        let Some(Playlist::Media(live)) = parse(&MEDIA.replace("#EXT-X-ENDLIST\n", ""), "https://cdn.example/a/i.m3u8") else { panic!() };
        assert!(!fetchable(&live));
    }

    #[test]
    fn only_web_addresses_are_followed_and_non_playlists_are_refused() {
        let text = "#EXTM3U\n#EXTINF:1,\nfile:///C:/secret.ts\n#EXTINF:1,\nok.ts\n#EXT-X-ENDLIST\n";
        let Some(Playlist::Media(media)) = parse(text, "https://cdn.example/a/i.m3u8") else { panic!() };
        assert_eq!(media.segments, ["https://cdn.example/a/ok.ts"]);
        assert_eq!(parse("<html>", "https://cdn.example/a/i.m3u8"), None);
    }

    #[test]
    fn playlists_in_one_folder_are_one_video() {
        assert!(same_video("https://hv.cdn.com/hls/v/1/master.m3u8?a=1", "https://hv.cdn.com/hls/v/1/index-v1-a1.m3u8?b=2"));
        assert!(!same_video("https://hv.cdn.com/hls/v/1/master.m3u8", "https://hv.cdn.com/hls/v/2/master.m3u8"));
        assert!(!same_video("https://a.cdn.com/x/master.m3u8", "https://b.cdn.com/x/master.m3u8"));
    }
}
