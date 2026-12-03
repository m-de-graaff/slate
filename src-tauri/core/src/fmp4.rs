//! Pure: reads the box structure of a fragmented MP4 while it streams past, and notes where
//! each fragment starts. With that index a player can seek without reading the file.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// A `moov` or `moof` larger than this is not one ffmpeg wrote; it is skipped, not buffered.
const MAX_HEADER_BOX: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Index {
    /// Length of the init segment: everything before the first fragment.
    pub init_len: u64,
    /// Where the fragments end: the length of the file, or the start of ffmpeg's trailer.
    pub end: u64,
    /// (offset of the fragment, its start time in milliseconds), in file order.
    pub fragments: Vec<(u64, u64)>,
}

impl Index {
    /// The byte range of fragment `i`.
    pub fn range(&self, i: usize) -> Option<(u64, u64)> {
        let start = self.fragments.get(i)?.0;
        let end = self.fragments.get(i + 1).map_or(self.end, |next| next.0);
        Some((start, end))
    }

    /// The fragment that is playing at `ms`.
    pub fn at(&self, ms: u64) -> Option<usize> {
        if self.fragments.is_empty() {
            return None;
        }
        Some(self.fragments.partition_point(|&(_, start)| start <= ms).saturating_sub(1))
    }
}

#[derive(Default)]
pub struct Scanner {
    /// Offset in the stream of the first byte of `pending`.
    offset: u64,
    /// Bytes of a box header, or of a `moov`/`moof`, that is not complete yet.
    pending: Vec<u8>,
    /// Bytes of the current box still to pass by unread.
    skip: u64,
    timescales: HashMap<u32, u32>,
    video_track: Option<u32>,
    trailer: Option<u64>,
    index: Index,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// The boxes directly inside `bytes`: (type, payload).
fn children(bytes: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut found = Vec::new();
    let mut at = 0usize;
    while let Some(size) = u32_at(bytes, at) {
        let Some(kind) = bytes.get(at + 4..at + 8) else { break };
        let (header, size) = match size {
            1 => match u64_at(bytes, at + 8) {
                Some(large) => (16usize, large as usize),
                None => break,
            },
            0 => (8, bytes.len() - at),
            n => (8, n as usize),
        };
        if size < header || at + size > bytes.len() {
            break;
        }
        found.push(([kind[0], kind[1], kind[2], kind[3]], &bytes[at + header..at + size]));
        at += size;
    }
    found
}

fn child<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    children(bytes).into_iter().find(|(k, _)| k == kind).map(|(_, payload)| payload)
}

impl Scanner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds the next bytes of the stream.
    pub fn push(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            // `pending` is empty whenever a box is being skipped.
            if self.skip > 0 {
                let pass = self.skip.min(data.len() as u64);
                self.skip -= pass;
                self.offset += pass;
                data = &data[pass as usize..];
                continue;
            }
            self.pending.extend_from_slice(data);
            data = &[];
            while self.step() {}
        }
    }

    /// Passes `size` bytes by, starting with what is in `pending`. True if the box ended there.
    fn pass(&mut self, size: u64) -> bool {
        let here = size.min(self.pending.len() as u64);
        self.pending.drain(..here as usize);
        self.offset += here;
        self.skip = size - here;
        self.skip == 0
    }

    /// Looks at the box at the start of `pending`. False when more bytes are needed first.
    fn step(&mut self) -> bool {
        if self.pending.len() < 8 {
            return false;
        }
        let Some(size) = u32_at(&self.pending, 0) else { return false };
        let kind = [self.pending[4], self.pending[5], self.pending[6], self.pending[7]];
        let (header, size) = match size {
            1 => match u64_at(&self.pending, 8) {
                Some(large) => (16u64, large),
                None => return false,
            },
            // "To the end of the file."
            0 => (8, u64::MAX),
            n => (8, n as u64),
        };
        if size < header {
            // Not a box. Nothing after this can be trusted: pass everything by.
            return self.pass(u64::MAX);
        }
        let wanted = (&kind == b"moov" || &kind == b"moof") && size <= MAX_HEADER_BOX;
        if !wanted {
            if self.index.fragments.is_empty() || &kind == b"mdat" || self.trailer.is_some() {
                // Before the first fragment, or a fragment's data.
            } else {
                // Something after the last fragment's data that is not a fragment: the trailer.
                self.trailer = Some(self.offset);
            }
            return self.pass(size);
        }
        if (self.pending.len() as u64) < size {
            return false;
        }
        let body: Vec<u8> = self.pending.drain(..size as usize).collect();
        let payload = &body[header as usize..];
        if &kind == b"moov" {
            self.read_moov(payload);
        } else {
            if self.index.fragments.is_empty() {
                self.index.init_len = self.offset;
            }
            let ms = self.fragment_start(payload);
            self.index.fragments.push((self.offset, ms));
            self.trailer = None;
        }
        self.offset += size;
        true
    }

    fn read_moov(&mut self, moov: &[u8]) {
        for (kind, trak) in children(moov) {
            if &kind != b"trak" {
                continue;
            }
            let Some(tkhd) = child(trak, b"tkhd") else { continue };
            let id = if tkhd.first() == Some(&1) { u32_at(tkhd, 20) } else { u32_at(tkhd, 12) };
            let Some(mdia) = child(trak, b"mdia") else { continue };
            let Some(mdhd) = child(mdia, b"mdhd") else { continue };
            let scale = if mdhd.first() == Some(&1) { u32_at(mdhd, 20) } else { u32_at(mdhd, 12) };
            let (Some(id), Some(scale)) = (id, scale) else { continue };
            self.timescales.insert(id, scale.max(1));
            let is_video = child(mdia, b"hdlr").and_then(|hdlr| hdlr.get(8..12)) == Some(&b"vide"[..]);
            if is_video && self.video_track.is_none() {
                self.video_track = Some(id);
            }
        }
    }

    /// Start time of a fragment in milliseconds: the video track's if it has one.
    fn fragment_start(&self, moof: &[u8]) -> u64 {
        let mut first = None;
        for (kind, traf) in children(moof) {
            if &kind != b"traf" {
                continue;
            }
            let Some(track) = child(traf, b"tfhd").and_then(|tfhd| u32_at(tfhd, 4)) else { continue };
            let Some(tfdt) = child(traf, b"tfdt") else { continue };
            let time = if tfdt.first() == Some(&1) { u64_at(tfdt, 4) } else { u32_at(tfdt, 4).map(u64::from) };
            let Some(time) = time else { continue };
            let scale = u64::from(*self.timescales.get(&track).unwrap_or(&1000));
            let ms = (u128::from(time) * 1000 / u128::from(scale)) as u64;
            if Some(track) == self.video_track {
                return ms;
            }
            first.get_or_insert(ms);
        }
        first.unwrap_or(0)
    }

    /// The index of everything fed so far.
    pub fn finish(mut self) -> Index {
        let end = self.offset + self.pending.len() as u64;
        self.index.end = self.trailer.unwrap_or(end);
        self.index
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn boxed(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    fn full(version: u8, rest: &[u8]) -> Vec<u8> {
        let mut out = vec![version, 0, 0, 0];
        out.extend_from_slice(rest);
        out
    }

    fn trak(id: u32, scale: u32, handler: &[u8; 4]) -> Vec<u8> {
        let tkhd = boxed(b"tkhd", &full(0, &[&[0u8; 8][..], &id.to_be_bytes()].concat()));
        let mdhd = boxed(b"mdhd", &full(0, &[&[0u8; 8][..], &scale.to_be_bytes()].concat()));
        let hdlr = boxed(b"hdlr", &full(0, &[&[0u8; 4][..], handler].concat()));
        boxed(b"trak", &[tkhd, boxed(b"mdia", &[mdhd, hdlr].concat())].concat())
    }

    fn moof(times: &[(u32, u64)]) -> Vec<u8> {
        let trafs: Vec<u8> = times
            .iter()
            .flat_map(|&(track, time)| {
                let tfhd = boxed(b"tfhd", &full(0, &track.to_be_bytes()));
                let tfdt = boxed(b"tfdt", &full(1, &time.to_be_bytes()));
                boxed(b"traf", &[tfhd, tfdt].concat())
            })
            .collect();
        boxed(b"moof", &trafs)
    }

    /// A small file: sound is track 1 (48 kHz), picture is track 2 (90 kHz), three fragments
    /// two seconds apart, then a trailer.
    pub fn sample() -> Vec<u8> {
        let mut file = boxed(b"ftyp", b"isom");
        file.extend(boxed(b"moov", &[trak(1, 48_000, b"soun"), trak(2, 90_000, b"vide")].concat()));
        for i in 0..3u64 {
            file.extend(moof(&[(1, i * 2 * 48_000 + 480), (2, i * 2 * 90_000)]));
            file.extend(boxed(b"mdat", &vec![i as u8; 5000]));
        }
        file.extend(boxed(b"mfra", &[0u8; 20]));
        file
    }

    fn scan(file: &[u8], piece: usize) -> Index {
        let mut scanner = Scanner::new();
        for part in file.chunks(piece) {
            scanner.push(part);
        }
        scanner.finish()
    }

    #[test]
    fn fragments_are_found_with_the_video_tracks_time() {
        let file = sample();
        let index = scan(&file, file.len());
        assert_eq!(index.fragments.len(), 3);
        assert_eq!(index.fragments.iter().map(|f| f.1).collect::<Vec<_>>(), [0, 2000, 4000]);
        let init = index.init_len as usize;
        assert_eq!(&file[init + 4..init + 8], b"moof");
        assert_eq!(&file[4..8], b"ftyp");
        for &(offset, _) in &index.fragments {
            assert_eq!(&file[offset as usize + 4..offset as usize + 8], b"moof");
        }
        assert_eq!(&file[index.end as usize + 4..index.end as usize + 8], b"mfra");
    }

    #[test]
    fn the_result_does_not_depend_on_how_the_stream_is_cut() {
        let file = sample();
        let whole = scan(&file, file.len());
        for piece in [1, 3, 7, 8, 9, 100, 4999, 5008] {
            assert_eq!(scan(&file, piece), whole, "pieces of {piece}");
        }
    }

    #[test]
    fn ranges_and_lookups_by_time() {
        let file = sample();
        let index = scan(&file, 64);
        let (start, end) = index.range(2).unwrap();
        assert_eq!(start, index.fragments[2].0);
        assert_eq!(end, index.end);
        assert_eq!(index.range(0).unwrap().1, index.fragments[1].0);
        assert_eq!(index.range(3), None);
        assert_eq!(index.at(0), Some(0));
        assert_eq!(index.at(1999), Some(0));
        assert_eq!(index.at(2000), Some(1));
        assert_eq!(index.at(999_999), Some(2));
        assert_eq!(Index::default().at(0), None);
    }

    #[test]
    fn a_stream_without_a_trailer_ends_at_its_length() {
        let mut file = sample();
        file.truncate(file.len() - 28);
        assert_eq!(scan(&file, 50).end, file.len() as u64);
    }

    #[test]
    fn rubbish_yields_no_fragments_and_does_not_panic() {
        assert!(scan(&[0u8; 100], 7).fragments.is_empty());
        assert!(scan(b"\x00\x00\x00\x04moovxxxxxxxxxxxxxxxx", 5).fragments.is_empty());
        let mut cut = boxed(b"moov", &[0xff; 40]);
        cut.extend(boxed(b"moof", &[0xff; 40]));
        assert_eq!(scan(&cut, 9).fragments.len(), 1);
    }
}
