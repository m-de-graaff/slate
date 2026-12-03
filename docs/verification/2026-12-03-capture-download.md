# Piece 3 (capture and download): verification results

Plan: `docs/plans/2026-12-03-capture-download.md`. Branch `capture` (from `interface`),
executed 2026-12-03 in the session that wrote the plan.

## Results

| Check | Result |
|---|---|
| `cargo test` unit tests | 184 passed (164 before; fmp4 5, ffmpeg 5, ytdlp 4, detect 3, tools 1, library 1, media 1) |
| `cargo test` integration | 1 passed |
| `pnpm test` | 81 passed (72 before; Downloads 7, ToolsSettings 1, Toolbar 1) |
| `pnpm build` | passed |
| Self-test | 137 PASS, 0 FAIL, exit 0, twice in a row (119 before with online checks; 18 new) |
| Window check (`SLATE_SELFTEST_UI=1`, debug build) | PASS |
| Downloads view, settings card, sidebar count | Looked at in the preview page |

## What the new self-test checks prove

Test videos are made with ffmpeg at run time (an MP4 with its index at the end, carrying a
canary in its metadata, and an HLS copy). Then, in an ephemeral session:

- A video a page plays (`<video src>`) and a playlist a page fetches by script are both offered.
- ffmpeg fetched the video from `dns.slate-selftest.test`, a name only the app's resolver knows:
  it went through the proxy. The page's referrer went with it.
- The library row has the right length (8 s), size (320x180) and title; the type string has
  `avc1.` and `mp4a.40.2`; the index has at least 7 fragments; the blob reads back as `ftyp` …
  `moof`, still holds the canary, and has a JPEG poster.
- No file under the data folder holds the canary: nothing was written unsealed.
- The HLS download carries the site's cookie (the browser's own request was made without it),
  fetches the pieces and lands in the library.
- An address the page did not load is refused.
- A stand-in yt-dlp (`yt-dlp.cmd`, debug builds only) answers with an address; the video is
  saved under the title it gives.
- Cancelling stops a slow download and leaves no `.part` file and no row.
- Locking during a download empties the list and stops every job within 10 s.

## Changes from the plan

1. Cookies go as a `Cookie` header (`-headers`), not with `-cookies`: tested by hand, ffmpeg's
   own cookie matching sends nothing through a proxy or to a non-default port. Consequence: a
   playlist's cookies go to every host its pieces are on (gap below).
2. Playlists get `-bsf:a aac_adtstoasc`: HLS pieces carry ADTS sound that MP4 cannot hold as it
   is (found by the self-test).
3. Detection, the job runner, the table and the commands were written together and tested
   together; the plan's per-task order was not kept.
4. The self-test sets the page area's size before the video check. Earlier lock cycles had left
   it at zero, which hid the tab, and Chromium loads no video in a hidden page.

## Not verified

- The real yt-dlp (not installed; not downloaded without the user's say-so). Its argument list
  and JSON parsing are unit-tested against yt-dlp's documented output only.
- Real sites: HTTPS through the proxy, CDNs that check the referrer, signed playlist addresses,
  separate picture and sound.
- Long downloads (the gate's vouchers are renewed on every progress line; not run past a minute).
- Two downloads at once plus a queued third (the limit is in code, not exercised).
- Release build ignoring the self-test's stand-in names.

## Known gaps

- ffmpeg's command line (referrer, user agent, cookies) is visible to other programs of the
  same Windows user while a download runs.
- A playlist's cookies are sent to every host the playlist names.
- Only what the page's own requests show can be saved without yt-dlp: players that fetch
  pieces by script from a DASH manifest, or through Media Source with no playlist, are not
  detected.
- Sound that MP4 cannot hold without re-encoding (rare) fails as "cannot be saved as it is".
- A download stopped by a lock is not resumed.
