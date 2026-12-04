//! Pure: what a request to the app's `media` scheme asks for, and which bytes of a blob
//! answer a `Range` header. The desktop and the phone serve the scheme the same way.

/// The most one answer carries. The player asks again for more.
pub const MAX_RANGE: u64 = 4 * 1024 * 1024;

/// What a request asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asked {
    Video(i64),
    Poster(i64),
}

pub fn parse_path(path: &str) -> Option<Asked> {
    let mut parts = path.trim_start_matches('/').split('/');
    let (kind, id) = (parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let id: i64 = id.parse().ok().filter(|id| *id > 0)?;
    match kind {
        "video" => Some(Asked::Video(id)),
        "poster" => Some(Asked::Poster(id)),
        _ => None,
    }
}

/// The bytes `[start, end)` to send for a `Range` header on a blob of `len` bytes, or `None`
/// if the range cannot be satisfied. No header means from the start.
pub fn range(header: Option<&str>, len: u64) -> Option<(u64, u64)> {
    let (start, end) = match header {
        None => (0, len),
        Some(text) => {
            let spec = text.trim().strip_prefix("bytes=")?;
            // One range only; a player never asks for more.
            let (a, b) = spec.split_once('-')?;
            if spec.contains(',') {
                return None;
            }
            match (a.trim(), b.trim()) {
                ("", suffix) => {
                    let n: u64 = suffix.parse().ok()?;
                    (len.saturating_sub(n), len)
                }
                (a, "") => (a.parse().ok()?, len),
                (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.saturating_add(1).min(len)),
            }
        }
    };
    if start >= len || end <= start {
        return None;
    }
    Some((start, end.min(start + MAX_RANGE)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_name_a_video_or_a_poster_by_row() {
        assert_eq!(parse_path("/video/12"), Some(Asked::Video(12)));
        assert_eq!(parse_path("poster/3"), Some(Asked::Poster(3)));
        for bad in ["/video/0", "/video/-1", "/video/x", "/video/1/2", "/video", "/other/1", "/", "/video/1e3"] {
            assert_eq!(parse_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn ranges_are_read_as_a_player_sends_them() {
        let len = 10 * 1024 * 1024;
        assert_eq!(range(Some("bytes=0-"), len), Some((0, MAX_RANGE)));
        assert_eq!(range(None, 100), Some((0, 100)));
        assert_eq!(range(Some("bytes=10-19"), 100), Some((10, 20)));
        assert_eq!(range(Some("bytes=90-500"), 100), Some((90, 100)));
        assert_eq!(range(Some("bytes=-10"), 100), Some((90, 100)));
        assert_eq!(range(Some("bytes=-500"), 100), Some((0, 100)));
        assert_eq!(range(Some("bytes=99-"), 100), Some((99, 100)));
    }

    #[test]
    fn ranges_that_cannot_be_met_are_refused() {
        for bad in ["bytes=100-", "bytes=20-10", "bytes=0-1,5-6", "items=0-1", "bytes=a-b", "bytes=-0", "0-1"] {
            assert_eq!(range(Some(bad), 100), None, "{bad}");
        }
        assert_eq!(range(None, 0), None);
    }
}
