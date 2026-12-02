#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::random_key;
    use std::fs;

    fn store() -> (tempfile::TempDir, MediaStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = MediaStore::new(dir.path().join("media"), random_key()).unwrap();
        (dir, store)
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn small_blob_round_trips() {
        let (_d, s) = store();
        let id = s.put(&b"hello world"[..]).unwrap();
        assert_eq!(s.len(&id).unwrap(), 11);
        assert_eq!(s.read_range(&id, 0, 100).unwrap(), b"hello world");
        assert_eq!(s.read_range(&id, 6, 5).unwrap(), b"world");
    }

    #[test]
    fn empty_blob_round_trips() {
        let (_d, s) = store();
        let id = s.put(&b""[..]).unwrap();
        assert_eq!(s.len(&id).unwrap(), 0);
        assert!(s.read_range(&id, 0, 10).unwrap().is_empty());
    }

    #[test]
    fn multi_chunk_blob_reads_whole_and_across_boundaries() {
        let (_d, s) = store();
        let data = pattern(CHUNK * 2 + 123);
        let id = s.put(&data[..]).unwrap();
        assert_eq!(s.len(&id).unwrap(), data.len() as u64);
        assert_eq!(s.read_range(&id, 0, data.len()).unwrap(), data);
        let start = CHUNK - 10;
        assert_eq!(s.read_range(&id, start as u64, 20).unwrap(), &data[start..start + 20]);
        let tail = CHUNK * 2 + 100;
        assert_eq!(s.read_range(&id, tail as u64, 1000).unwrap(), &data[tail..]);
        assert!(s.read_range(&id, data.len() as u64, 10).unwrap().is_empty());
    }

    #[test]
    fn blob_of_exactly_one_chunk_round_trips() {
        let (_d, s) = store();
        let data = pattern(CHUNK);
        let id = s.put(&data[..]).unwrap();
        assert_eq!(s.len(&id).unwrap(), CHUNK as u64);
        assert_eq!(s.read_range(&id, 0, CHUNK + 5).unwrap(), data);
    }

    #[test]
    fn file_on_disk_does_not_contain_the_plaintext() {
        let (d, s) = store();
        let canary = b"CANARY-PLAINTEXT-0123456789";
        let id = s.put(&canary[..]).unwrap();
        let raw = fs::read(d.path().join("media").join(&id)).unwrap();
        assert!(!raw.windows(canary.len()).any(|w| w == canary));
        assert_eq!(id.len(), 32);
    }

    #[test]
    fn tampered_blob_fails_to_read() {
        let (d, s) = store();
        let id = s.put(&pattern(1000)[..]).unwrap();
        let path = d.path().join("media").join(&id);
        let mut raw = fs::read(&path).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 1;
        fs::write(&path, raw).unwrap();
        assert!(matches!(s.read_range(&id, 0, 10), Err(MediaError::Crypto(_))));
    }

    #[test]
    fn truncated_blob_fails_to_read() {
        let (d, s) = store();
        let id = s.put(&pattern(CHUNK * 2 + 123)[..]).unwrap();
        let path = d.path().join("media").join(&id);
        let raw = fs::read(&path).unwrap();
        let keep = 24 + 2 * (CHUNK + 16);
        fs::write(&path, &raw[..keep]).unwrap();
        let from = (CHUNK + 1) as u64;
        assert!(matches!(s.read_range(&id, from, 10), Err(MediaError::Crypto(_))));
    }

    #[test]
    fn ids_that_are_not_32_hex_are_rejected() {
        let (_d, s) = store();
        assert!(matches!(s.read_range("../header.json", 0, 1), Err(MediaError::BadId)));
        assert!(matches!(s.len("abc"), Err(MediaError::BadId)));
        assert!(matches!(s.delete("..\\x"), Err(MediaError::BadId)));
    }

    #[test]
    fn delete_removes_the_blob() {
        let (d, s) = store();
        let id = s.put(&b"x"[..]).unwrap();
        s.delete(&id).unwrap();
        assert!(!d.path().join("media").join(&id).exists());
        assert!(matches!(s.len(&id), Err(MediaError::Io(_))));
    }
}
