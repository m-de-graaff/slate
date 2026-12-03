use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

use zeroize::Zeroizing;

use crate::crypto::{self, CryptoError, Key, PREFIX_LEN, TAG_LEN};

pub const CHUNK: usize = 64 * 1024;
const MAGIC: &[u8; 8] = b"SLATEM01";
const HEADER_LEN: u64 = (MAGIC.len() + PREFIX_LEN) as u64;
const SEALED: u64 = (CHUNK + TAG_LEN) as u64;

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("crypto: {0}")]
    Crypto(#[from] CryptoError),
    #[error("invalid blob id")]
    BadId,
    #[error("corrupt blob")]
    Corrupt,
}

/// Cloneable so that long writes can run outside the lock that guards the session.
#[derive(Clone)]
pub struct MediaStore {
    dir: PathBuf,
    key: Key,
}

/// Fills `buf` as far as the source allows. Returns fewer bytes than `buf.len()` only at EOF.
fn read_full(src: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match src.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// From the encrypted body length, returns (number of chunks, plaintext length).
fn layout(body: u64) -> Result<(u64, u64), MediaError> {
    if body < TAG_LEN as u64 {
        return Err(MediaError::Corrupt);
    }
    let chunks = body.div_ceil(SEALED);
    let last_sealed = body - (chunks - 1) * SEALED;
    if last_sealed < TAG_LEN as u64 {
        return Err(MediaError::Corrupt);
    }
    Ok((chunks, body - chunks * TAG_LEN as u64))
}

impl MediaStore {
    pub fn new(dir: PathBuf, key: Key) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        Ok(Self { dir, key })
    }

    fn path(&self, id: &str) -> Result<PathBuf, MediaError> {
        if id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit()) {
            Ok(self.dir.join(id))
        } else {
            Err(MediaError::BadId)
        }
    }

    /// Opens a blob and returns (file, prefix, chunk count, plaintext length, body length).
    fn open(&self, id: &str) -> Result<(File, [u8; PREFIX_LEN], u64, u64, u64), MediaError> {
        let mut file = File::open(self.path(id)?)?;
        let file_len = file.metadata()?.len();
        if file_len < HEADER_LEN {
            return Err(MediaError::Corrupt);
        }
        let mut magic = [0u8; 8];
        file.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(MediaError::Corrupt);
        }
        let mut prefix = [0u8; PREFIX_LEN];
        file.read_exact(&mut prefix)?;
        let body = file_len - HEADER_LEN;
        let (chunks, plain_len) = layout(body)?;
        Ok((file, prefix, chunks, plain_len, body))
    }

    /// Seals everything `src` yields into a new blob. If `src` fails, nothing is left behind.
    pub fn put(&self, src: impl Read) -> Result<String, MediaError> {
        let id = hex::encode(crypto::random_bytes::<16>());
        let tmp = self.dir.join(format!("{id}.part"));
        let written = self.write(&id, &tmp, src);
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written.map(|()| id)
    }

    /// Removes what interrupted writes left behind (the process was killed mid-download).
    pub fn remove_partials(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else { return };
        for entry in entries.flatten() {
            if entry.path().extension().is_some_and(|e| e == "part") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    fn write(&self, id: &str, tmp: &PathBuf, mut src: impl Read) -> Result<(), MediaError> {
        let prefix = crypto::random_bytes::<PREFIX_LEN>();
        let mut out = File::create(tmp)?;
        out.write_all(MAGIC)?;
        out.write_all(&prefix)?;

        let mut cur = Zeroizing::new(vec![0u8; CHUNK]);
        let mut next = Zeroizing::new(vec![0u8; CHUNK]);
        let mut cur_len = read_full(&mut src, &mut cur)?;
        let mut index: u32 = 0;
        loop {
            // Read one chunk ahead so the final chunk can be sealed with last = true.
            let next_len = if cur_len == CHUNK { read_full(&mut src, &mut next)? } else { 0 };
            let last = next_len == 0;
            out.write_all(&crypto::seal_chunk(&self.key, &prefix, index, last, &cur[..cur_len]))?;
            if last {
                break;
            }
            std::mem::swap(&mut cur, &mut next);
            cur_len = next_len;
            index = index.checked_add(1).ok_or(MediaError::Corrupt)?;
        }
        out.sync_all()?;
        drop(out);
        fs::rename(tmp, self.dir.join(id))?;
        Ok(())
    }

    pub fn len(&self, id: &str) -> Result<u64, MediaError> {
        let (_file, _prefix, _chunks, plain_len, _body) = self.open(id)?;
        Ok(plain_len)
    }

    pub fn read_range(&self, id: &str, offset: u64, len: usize) -> Result<Vec<u8>, MediaError> {
        let (mut file, prefix, chunks, plain_len, body) = self.open(id)?;
        if len == 0 || offset >= plain_len {
            return Ok(Vec::new());
        }
        let end = plain_len.min(offset + len as u64);
        let chunk = CHUNK as u64;
        let first = offset / chunk;
        let last = (end - 1) / chunk;
        let mut out = Vec::with_capacity((end - offset) as usize);
        for i in first..=last {
            let is_last = i == chunks - 1;
            let sealed_len = if is_last { body - i * SEALED } else { SEALED };
            let mut sealed = vec![0u8; sealed_len as usize];
            file.seek(SeekFrom::Start(HEADER_LEN + i * SEALED))?;
            file.read_exact(&mut sealed)?;
            let index = u32::try_from(i).map_err(|_| MediaError::Corrupt)?;
            let plain =
                Zeroizing::new(crypto::open_chunk(&self.key, &prefix, index, is_last, &sealed)?);
            let from = if i == first { (offset - i * chunk) as usize } else { 0 };
            let to = (chunk.min(end - i * chunk) as usize).min(plain.len());
            if from > to {
                return Err(MediaError::Corrupt);
            }
            out.extend_from_slice(&plain[from..to]);
        }
        Ok(out)
    }

    pub fn delete(&self, id: &str) -> Result<(), MediaError> {
        fs::remove_file(self.path(id)?)?;
        Ok(())
    }
}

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
    fn a_source_that_fails_leaves_nothing_behind() {
        struct Failing(usize);
        impl Read for Failing {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.0 == 0 {
                    return Err(io::Error::other("cancelled"));
                }
                self.0 -= 1;
                buf.fill(7);
                Ok(buf.len())
            }
        }
        let (d, s) = store();
        assert!(matches!(s.put(Failing(40)), Err(MediaError::Io(_))));
        assert_eq!(fs::read_dir(d.path().join("media")).unwrap().count(), 0);
        fs::write(d.path().join("media").join("x.part"), b"left").unwrap();
        let kept = s.put(&b"kept"[..]).unwrap();
        s.remove_partials();
        assert_eq!(fs::read_dir(d.path().join("media")).unwrap().count(), 1);
        assert_eq!(s.read_range(&kept, 0, 10).unwrap(), b"kept");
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
