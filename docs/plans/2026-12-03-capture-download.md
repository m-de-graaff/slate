# Piece 3: capture and download

Branch `capture`, from `interface` (`96aa9ee`). Written and executed in the same session, so
this plan records the design and the task list, not the code.

## What it does

A page plays a video. The toolbar's save button lists what the page loaded (video files, HLS
playlists); choosing one saves it into the open profile's encrypted media store. A Downloads
view shows progress. Piece 4 plays what was saved.

## Design

**One pipeline.** Every download is one `ffmpeg` process that reads the address itself and
writes fragmented MP4 to its standard output. The app reads that pipe, indexes the fragments
as they pass, and seals them into `MediaStore`. Nothing unencrypted is ever written to disk.

- Fragmented MP4 (`frag_keyframe+empty_moov+default_base_moof`, streams copied, never
  re-encoded) because it is the only MP4 that can be written to a pipe, and it is what Media
  Source Extensions (piece 4) and Android's player (piece 5) take directly.
- A plain MP4 with its index at the end cannot be remuxed from a pipe (checked: ffmpeg fails
  with "partial file"). So ffmpeg fetches over HTTP, where it can seek, rather than the app
  fetching and piping.
- ffmpeg is given the app's proxy (`-http_proxy` and the `http_proxy` environment variable)
  and a protocol whitelist without anything that could connect another way. Its lookups are
  therefore the proxy's lookups.
- The page's `Referer`, the engine's user agent and the cookies the session holds for the
  address are passed along. They are on ffmpeg's command line while it runs: visible to other
  programs of the same Windows user. Accepted; recorded as a gap.

**Detection.** The request hook already sees every request. An allowed request becomes a
candidate when the engine marks it as media (a `<video>`/`<audio>` source), or when its path
ends in `.m3u8`, whatever fetched it. Candidates are kept per tab (newest 12, no duplicates),
cleared when the tab starts a new page, and the tab's snapshot carries their count.

**yt-dlp is an address finder only.** `yt-dlp -J` prints what it found (addresses, headers,
title); ffmpeg then downloads as above, with one input per address when video and sound are
separate. Sites whose downloads only yt-dlp's own downloader can do are out of scope.
yt-dlp is optional: looked for in `<data>\tools` and on `PATH`. It is not installed on this
PC and may not be downloaded without the user's say-so, so its path is tested with a stand-in
program and marked unverified against the real tool.

**Index.** While the stream passes, a scanner reads the top-level boxes: `ftyp`+`moov` are
the init segment (length recorded; time scales and the video track read from `moov`), and
each `moof` gives a fragment's offset and start time (`tfdt`). The index is stored with the
video so that a player can seek without reading the file.

**After the stream ends.** ffprobe reads the init segment plus first fragment from a pipe:
codecs, size. ffmpeg makes a JPEG poster from the init segment plus a fragment near 10 % in,
also through pipes; the poster is sealed in the media store too. Duration is the last value
ffmpeg's progress output reported.

**Jobs.** `capture::Jobs` (Tauri state): at most 2 running, the rest queued. A job belongs to
the session generation it started in. Locking kills every ffmpeg, waits for the job threads,
and removes partial blobs; a finished video is only recorded through `with_session_of`. The UI
gets `downloads-changed` (throttled) with every job's state, progress (0..1 or unknown), bytes
and a short error.

**Database.** New table `videos (id, blob, thumb, title, page_url, site, duration_ms, width,
height, bytes, mime, idx, added_at)`. `mime` is the full MSE type string.

**Interface.** Toolbar: a save button with the candidate count; its menu lists candidates
(host, file name, kind) and "Find the video with yt-dlp" when the tool is present. Sidebar: a
Downloads row with the number running. Downloads view: rows with a progress bar, state,
cancel, and "clear finished". Settings: a Tools card (ffmpeg, yt-dlp: found or where to put
them).

## Tasks

1. `media.rs`: `MediaStore` cloneable; `put` removes its partial file on failure.
2. `capture/fmp4.rs`: box scanner and index (unit tests on hand-built boxes).
3. `capture/tools.rs`: find ffmpeg, ffprobe, yt-dlp; `capture/ffmpeg.rs`: argument builder,
   progress and duration parsing, codec string; `capture/ytdlp.rs`: parse `-J` output.
4. `capture/detect.rs` + model: candidates per tab; hook wiring; cookie header for an address.
5. `capture/mod.rs`: jobs, the pipeline, events, cancel-on-lock; `db.rs` table; commands.
6. Self-test: local video file and HLS playlist (made with ffmpeg at run time) saved through
   the proxy under a name only the app's resolver knows; index, poster, database row, no
   plaintext; cancel; lock while running; stand-in yt-dlp.
7. Interface: api, toolbar menu, sidebar row, downloads view, tools card, preview fixtures,
   tests.
8. Verification file.

## Not in this piece

Playing or listing saved videos (piece 4). Installing tools from inside the app. DASH
manifests without yt-dlp. Re-encoding. Resuming a download after a lock.
