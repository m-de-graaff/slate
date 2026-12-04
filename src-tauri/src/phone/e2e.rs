//! The phone against the desktop's real server, with a library in memory.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use super::*;
use crate::sync::server::{Server, Source as DesktopSource};
use slate_core::sync::client::pairing_text;

/// Larger than one `Read`, so that a copy takes more than one.
fn movie() -> Vec<u8> {
    (0..MAX_READ + 1000).map(|i| (i % 251) as u8).collect()
}

struct Library {
    movie: Vec<u8>,
    devices: Mutex<HashMap<[u8; 16], Key>>,
}

fn video(id: i64, title: &str) -> Video {
    Video { id, title: title.into(), page_url: String::new(), site: String::new(), duration_ms: 5000, width: 640, height: 360, bytes: 0, added_at: 0, has_thumb: id == 1 }
}

impl DesktopSource for Arc<Library> {
    fn profile_name(&self) -> Result<String, &'static str> {
        Ok("Quiet Harbor".into())
    }
    fn videos(&self) -> Result<Reply, &'static str> {
        Ok(Reply::Videos { videos: vec![video(1, "First"), video(2, "Second")] })
    }
    fn playlists(&self) -> Result<Reply, &'static str> {
        Ok(Reply::Playlists { playlists: vec![Playlist { id: 7, name: "Evenings".into(), videos: vec![2] }] })
    }
    fn bookmarks(&self) -> Result<Reply, &'static str> {
        Ok(Reply::Bookmarks { bookmarks: Vec::new() })
    }
    fn info(&self, id: i64) -> Result<Info, &'static str> {
        (id == 1 || id == 2).then(|| Info { mime: "video/mp4; codecs=\"avc1\"".into(), len: self.movie.len() as u64, index: Default::default() }).ok_or("not_found")
    }
    fn read(&self, _id: i64, offset: u64, len: u64) -> Result<Vec<u8>, &'static str> {
        let start = (offset as usize).min(self.movie.len());
        let end = (start + len as usize).min(self.movie.len());
        Ok(self.movie[start..end].to_vec())
    }
    fn poster(&self, id: i64) -> Result<Vec<u8>, &'static str> {
        (id == 1).then(|| b"jpeg".to_vec()).ok_or("not_found")
    }
    fn add_device(&self, _name: &str) -> Result<([u8; 16], Key), &'static str> {
        let id = crate::crypto::random_bytes::<16>();
        let key = crate::crypto::random_key();
        self.devices.lock().unwrap().insert(id, key.clone());
        Ok((id, key))
    }
    fn device_key(&self, id: &[u8; 16]) -> Option<Key> {
        self.devices.lock().unwrap().get(id).cloned()
    }
    fn device_seen(&self, _id: &[u8; 16]) {}
}

fn body(phone: &Phone, path: &str, range: Option<&str>) -> (u16, Vec<u8>) {
    let response = serve::respond(phone, path, range);
    (response.status().as_u16(), response.into_body())
}

#[test]
fn a_phone_pairs_lists_streams_keeps_and_plays_its_copy_alone() {
    let library = Arc::new(Library { movie: movie(), devices: Mutex::default() });
    let server = Server::start("127.0.0.1:0".parse().unwrap(), library.clone()).unwrap();
    let addr: SocketAddr = format!("127.0.0.1:{}", server.port()).parse().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let phone = Phone::new(dir.path().to_path_buf(), KdfParams::TEST);
    phone.create("1234").unwrap();

    let desktop = phone.pair(&pairing_text(addr, &server.new_pairing())).unwrap();
    assert_eq!(desktop, Desktop { profile: "Quiet Harbor".into(), address: addr.to_string() });
    assert_eq!(phone.status().unwrap().desktop, Some(desktop.clone()));

    let shown = phone.videos().unwrap();
    assert!(shown.reachable);
    assert_eq!(shown.videos.iter().map(|v| (v.id, v.on_phone)).collect::<Vec<_>>(), [(1, false), (2, false)]);
    assert_eq!(phone.playlists().unwrap()[0].videos, [2]);

    // Streamed from the desktop.
    assert_eq!(body(&phone, "/video/1", Some("bytes=10-19")), (206, library.movie[10..20].to_vec()));
    assert_eq!(body(&phone, "/poster/1", None), (200, b"jpeg".to_vec()));
    assert_eq!(body(&phone, "/poster/2", None).0, 404);

    let seen = Mutex::new(Vec::new());
    phone.keep(1, |p| seen.lock().unwrap().push(p)).unwrap();
    let seen = seen.into_inner().unwrap();
    assert_eq!((seen.first(), seen.last()), (Some(&0.0), Some(&1.0)));
    assert!(seen.len() >= 4, "one step per read: {seen:?}");
    assert!(phone.videos().unwrap().videos[0].on_phone);

    // The desktop goes away; the copy still plays, and is the only video shown.
    server.stop();
    phone.close();
    assert!(phone.unlock("1234").unwrap());
    let alone = phone.videos().unwrap();
    assert!(!alone.reachable);
    assert_eq!(alone.videos.iter().map(|v| (v.id, v.on_phone, v.has_poster)).collect::<Vec<_>>(), [(1, true, true)]);
    let len = library.movie.len();
    assert_eq!(body(&phone, "/video/1", Some(&format!("bytes={}-", len - 5))), (206, library.movie[len - 5..].to_vec()));
    assert_eq!(body(&phone, "/poster/1", None), (200, b"jpeg".to_vec()));
    assert_eq!(body(&phone, "/video/2", None).0, 502);

    // Nothing of the video is on the phone in the clear.
    let needle = &library.movie[1000..1064];
    for entry in walk(dir.path()) {
        let bytes = std::fs::read(&entry).unwrap();
        assert!(!bytes.windows(needle.len()).any(|w| w == needle), "plaintext in {}", entry.display());
    }

    assert_eq!(phone.delete_copies().unwrap(), 1);
    assert_eq!(body(&phone, "/video/1", None).0, 502);
    phone.forget().unwrap();
    assert_eq!(phone.status().unwrap().desktop, None);
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}
