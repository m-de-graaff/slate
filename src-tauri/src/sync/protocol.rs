//! What the phone asks and what the desktop answers, inside a `Channel`. Every answer is one
//! frame: a JSON frame starts with byte 0, a frame of raw bytes with byte 1.

use serde::{Deserialize, Serialize};

use crate::browser::places::Bookmark;
use crate::capture::fmp4::Index;
use crate::capture::library::Video;
use crate::library::playlists::Playlist;

/// The most one `Read` returns.
pub const MAX_READ: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// The first request of every connection.
    Hello { name: String },
    Videos,
    Playlists,
    Bookmarks,
    Info { id: i64 },
    Read { id: i64, offset: u64, len: u64 },
    Poster { id: i64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Info {
    pub mime: String,
    pub len: u64,
    pub index: Index,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Reply {
    /// To `Hello` on first contact: what the phone needs to come back without a QR code.
    Paired { device_id: String, device_key: String, profile: String },
    /// To `Hello` from a paired device.
    Welcome { profile: String },
    Videos { videos: Vec<Video> },
    Playlists { playlists: Vec<Playlist> },
    Bookmarks { bookmarks: Vec<Bookmark> },
    Info { info: Info },
    /// "not_found", "locked", "bad_request".
    Error { code: String },
}

pub fn json_frame(reply: &Reply) -> Vec<u8> {
    let mut frame = vec![0u8];
    frame.extend(serde_json::to_vec(reply).unwrap_or_default());
    frame
}

pub fn bytes_frame(bytes: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(bytes.len() + 1);
    frame.push(1);
    frame.extend_from_slice(bytes);
    frame
}

/// What a frame from the desktop holds.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Reply(Reply),
    Bytes(Vec<u8>),
}

pub fn read_frame(frame: &[u8]) -> Option<Answer> {
    match frame.split_first()? {
        (0, json) => serde_json::from_slice(json).ok().map(Answer::Reply),
        (1, bytes) => Some(Answer::Bytes(bytes.to_vec())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_and_replies_survive_the_wire() {
        let request = Request::Read { id: 3, offset: 10, len: 20 };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(text, r#"{"op":"read","id":3,"offset":10,"len":20}"#);
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);
        let reply = Reply::Error { code: "not_found".into() };
        assert_eq!(read_frame(&json_frame(&reply)), Some(Answer::Reply(reply)));
        assert_eq!(read_frame(&bytes_frame(b"abc")), Some(Answer::Bytes(b"abc".to_vec())));
        assert_eq!(read_frame(&[2, 1]), None);
        assert_eq!(read_frame(&[]), None);
    }
}
