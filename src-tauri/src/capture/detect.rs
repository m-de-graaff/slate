//! Pure: which of a page's requests are a video that could be saved, and which of the
//! session's cookies belong with it.

use serde::Serialize;
use url::Url;

use crate::browser::cookies::Cookie;

/// How many a tab remembers. The newest win.
pub const MAX_CANDIDATES: usize = 12;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Candidate {
    pub url: String,
    /// "hls" for a playlist, "file" for a media file.
    pub kind: &'static str,
    /// What the page sent as referrer, or the page's own address.
    #[serde(skip)]
    pub referer: String,
}

/// The kind of candidate a request is, if any. `media` is true when the engine says the
/// request feeds a `<video>` or `<audio>` element.
pub fn classify(url: &str, media: bool) -> Option<&'static str> {
    let parsed = Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let path = parsed.path().to_ascii_lowercase();
    if path.ends_with(".m3u8") {
        return Some("hls");
    }
    // Pieces of a stream are not the video.
    let piece = [".ts", ".m4s", ".m4f", ".aac", ".vtt", ".key"].iter().any(|end| path.ends_with(end));
    (media && !piece).then_some("file")
}

fn is_master(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| u.path().rsplit('/').next().is_some_and(|name| name.to_ascii_lowercase().contains("master")))
}

/// Adds `candidate` unless its address is already there. True if the list changed.
///
/// A player loads a video's master playlist and then the quality it picked, both from one
/// folder: that is one video, kept once. The master is the one kept, since saving picks the
/// best quality from it.
pub fn remember(list: &mut Vec<Candidate>, candidate: Candidate) -> bool {
    if list.iter().any(|known| known.url == candidate.url) {
        return false;
    }
    if candidate.kind == "hls" {
        if let Some(known) = list.iter_mut().find(|known| known.kind == "hls" && super::hls::same_video(&known.url, &candidate.url)) {
            if is_master(&candidate.url) && !is_master(&known.url) {
                *known = candidate;
                return true;
            }
            return false;
        }
    }
    if list.len() >= MAX_CANDIDATES {
        list.remove(0);
    }
    list.push(candidate);
    true
}

fn domain_matches(host: &str, domain: &str) -> bool {
    let domain = domain.trim_start_matches('.').to_ascii_lowercase();
    !domain.is_empty() && (host == domain || host.ends_with(&format!(".{domain}")))
}

/// The `Cookie` header a browser would send to `url`. ffmpeg's own `-cookies` option cannot be
/// used: it matches nothing once a proxy or a port is involved. A header goes with every
/// request of the download, so a playlist's cookies also reach the hosts its pieces are on.
pub fn cookies_for(cookies: &[Cookie], url: &str, now: i64) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let path = parsed.path();
    let secure = parsed.scheme() == "https";
    let pairs: Vec<String> = cookies
        .iter()
        .filter(|c| domain_matches(&host, &c.domain))
        .filter(|c| secure || !c.secure)
        .filter(|c| c.path.is_empty() || path.starts_with(c.path.as_str()))
        .filter(|c| c.expires.is_none_or(|at| at > now))
        // A value that could break out of the header is left out.
        .filter(|c| !c.name.contains([';', '\n', '\r']) && !c.value.contains([';', '\n', '\r']))
        .map(|c| format!("{}={}", c.name, c.value))
        .collect();
    (!pairs.is_empty()).then(|| pairs.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(name: &str, domain: &str, secure: bool, expires: Option<i64>) -> Cookie {
        Cookie {
            name: name.into(),
            value: "v".into(),
            domain: domain.into(),
            path: "/".into(),
            expires,
            http_only: true,
            secure,
            same_site: 1,
        }
    }

    #[test]
    fn playlists_always_count_and_files_only_when_a_player_asked() {
        assert_eq!(classify("https://cdn.example/a/master.m3u8?token=1", false), Some("hls"));
        assert_eq!(classify("https://cdn.example/a/MASTER.M3U8", true), Some("hls"));
        assert_eq!(classify("https://cdn.example/v/clip.mp4", true), Some("file"));
        assert_eq!(classify("https://cdn.example/get?id=5", true), Some("file"));
        assert_eq!(classify("https://cdn.example/v/clip.mp4", false), None);
        assert_eq!(classify("https://cdn.example/v/seg-5.ts", true), None);
        assert_eq!(classify("https://cdn.example/v/seg-5.m4s", true), None);
        assert_eq!(classify("blob:https://site.example/1234", true), None);
        assert_eq!(classify("data:video/mp4;base64,AAAA", true), None);
        assert_eq!(classify("not an address", true), None);
    }

    #[test]
    fn a_tab_keeps_each_address_once_and_only_the_newest() {
        let mut list = Vec::new();
        let candidate = |n: usize| Candidate { url: format!("https://x/{n}.mp4"), kind: "file", referer: String::new() };
        assert!(remember(&mut list, candidate(0)));
        assert!(!remember(&mut list, candidate(0)));
        for n in 1..=MAX_CANDIDATES {
            assert!(remember(&mut list, candidate(n)));
        }
        assert_eq!(list.len(), MAX_CANDIDATES);
        assert_eq!(list[0].url, "https://x/1.mp4");
        assert_eq!(list.last().unwrap().url, format!("https://x/{MAX_CANDIDATES}.mp4"));
    }

    #[test]
    fn a_master_playlist_and_the_quality_the_player_chose_are_one_video() {
        let hls = |url: &str| Candidate { url: url.into(), kind: "hls", referer: String::new() };
        let mut list = Vec::new();
        assert!(remember(&mut list, hls("https://hv.cdn.example/v/1/index-v1-a1.m3u8?t=1")));
        assert!(remember(&mut list, hls("https://hv.cdn.example/v/1/master.m3u8?t=1")), "the master replaces the variant");
        assert!(!remember(&mut list, hls("https://hv.cdn.example/v/1/index-v2-a1.m3u8?t=1")));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].url, "https://hv.cdn.example/v/1/master.m3u8?t=1");
        assert!(remember(&mut list, hls("https://hv.cdn.example/v/2/master.m3u8")), "another folder is another video");
        assert_eq!(list.len(), 2);
    }

    #[test]
    fn only_the_cookies_a_browser_would_send_are_passed_on() {
        let cookies = [
            cookie("site", ".example.com", false, None),
            cookie("exact", "cdn.example.com", true, Some(2000)),
            cookie("other", "example.org", false, None),
            cookie("suffix", "ample.com", false, None),
            cookie("old", ".example.com", false, Some(999)),
        ];
        assert_eq!(
            cookies_for(&cookies, "https://cdn.example.com/v.mp4", 1000).unwrap(),
            "site=v; exact=v"
        );
        // A cookie marked secure does not go over plain HTTP.
        assert_eq!(cookies_for(&cookies, "http://cdn.example.com/v.mp4", 1000).unwrap(), "site=v");
        let mut deep = cookie("deep", "example.com", false, None);
        deep.path = "/members".into();
        assert_eq!(cookies_for(&[deep.clone()], "https://example.com/members/v.mp4", 0).unwrap(), "deep=v");
        assert_eq!(cookies_for(&[deep], "https://example.com/public/v.mp4", 0), None);
        assert_eq!(cookies_for(&cookies, "https://elsewhere.net/v.mp4", 1000), None);
        let mut odd = cookie("odd", "example.com", false, None);
        odd.value = "a;b".into();
        assert_eq!(cookies_for(&[odd], "https://example.com/", 0), None);
    }
}
