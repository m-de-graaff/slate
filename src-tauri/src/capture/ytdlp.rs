//! Pure: yt-dlp is only asked where a page's video is. This reads its answer.

use std::collections::HashMap;

use serde::Deserialize;

use crate::capture::ffmpeg::Input;

/// Arguments that make yt-dlp print what it found for `page_url` as JSON, downloading nothing.
pub fn args(proxy_url: &str, page_url: &str) -> Vec<String> {
    [
        "--ignore-config", "--no-cache-dir", "--no-warnings", "--no-playlist", "--proxy", proxy_url, "-f", "bv*+ba/b", "-J", "--", page_url,
    ]
    .map(String::from)
    .to_vec()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub title: Option<String>,
    /// One address, or picture then sound.
    pub inputs: Vec<Input>,
}

#[derive(Deserialize)]
struct Format {
    url: Option<String>,
    #[serde(default)]
    http_headers: HashMap<String, String>,
    vcodec: Option<String>,
    /// Present when the format is a list of pieces only yt-dlp itself can fetch.
    fragments: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Answer {
    title: Option<String>,
    requested_formats: Option<Vec<Format>>,
    #[serde(flatten)]
    single: Format,
}

fn header(headers: &HashMap<String, String>, name: &str) -> Option<String> {
    headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.clone())
}

fn input(format: &Format) -> Option<Input> {
    let url = format.url.clone()?;
    if format.fragments.is_some() || !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    Some(Input {
        url,
        referer: header(&format.http_headers, "referer"),
        user_agent: header(&format.http_headers, "user-agent"),
        cookies: None,
    })
}

/// `None` if the answer names nothing ffmpeg could read.
pub fn parse(json: &str) -> Option<Found> {
    let answer: Answer = serde_json::from_str(json).ok()?;
    let inputs = match answer.requested_formats {
        Some(mut formats) if !formats.is_empty() => {
            if formats.len() > 2 {
                return None;
            }
            // Picture first: `download_args` maps the first address to the picture.
            formats.sort_by_key(|format| format.vcodec.as_deref() == Some("none"));
            formats.iter().map(input).collect::<Option<Vec<_>>>()?
        }
        _ => vec![input(&answer.single)?],
    };
    Some(Found { title: answer.title.filter(|title| !title.trim().is_empty()), inputs })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_downloaded_and_the_proxy_is_used() {
        let args = args("http://127.0.0.1:7", "https://site.example/watch?v=1");
        let text = args.join(" ");
        assert!(text.contains("--proxy http://127.0.0.1:7 "), "{text}");
        assert!(text.contains(" -J "), "{text}");
        assert!(text.contains("--ignore-config"), "{text}");
        // The address comes after `--`, so it cannot be taken for an option.
        assert_eq!(&args[args.len() - 2..], ["--", "https://site.example/watch?v=1"]);
    }

    #[test]
    fn a_single_address_is_read_with_its_headers() {
        let found = parse(
            r#"{"id":"1","title":"A clip","url":"https://cdn.example/v.m3u8","protocol":"m3u8_native",
                "http_headers":{"User-Agent":"UA/2","Referer":"https://site.example/"}}"#,
        )
        .unwrap();
        assert_eq!(found.title.as_deref(), Some("A clip"));
        assert_eq!(
            found.inputs,
            [Input {
                url: "https://cdn.example/v.m3u8".into(),
                referer: Some("https://site.example/".into()),
                user_agent: Some("UA/2".into()),
                cookies: None
            }]
        );
    }

    #[test]
    fn separate_picture_and_sound_come_out_picture_first() {
        let found = parse(
            r#"{"title":" ","requested_formats":[
                {"url":"https://cdn.example/a.m4a","vcodec":"none","acodec":"mp4a.40.2","http_headers":{}},
                {"url":"https://cdn.example/v.mp4","vcodec":"avc1.640028","acodec":"none"}]}"#,
        )
        .unwrap();
        assert_eq!(found.title, None);
        assert_eq!(found.inputs.iter().map(|i| i.url.as_str()).collect::<Vec<_>>(), ["https://cdn.example/v.mp4", "https://cdn.example/a.m4a"]);
    }

    #[test]
    fn answers_ffmpeg_could_not_read_are_refused() {
        assert_eq!(parse("{}"), None);
        assert_eq!(parse("nonsense"), None);
        assert_eq!(parse(r#"{"url":"rtmp://x/y"}"#), None);
        assert_eq!(parse(r#"{"url":"https://x/y.mpd","fragments":[{"path":"a"}]}"#), None);
        assert_eq!(parse(r#"{"requested_formats":[{"url":"https://x/v"},{"vcodec":"none"}]}"#), None);
    }
}
