# Device sync: design

Status: phases 1 (library sync), 2 (website sync) and 3 (local making) are built, along with
local matching against the user's folder and online lookup on FapTap (off by default).
Android is deferred.

## What the user asked for

Play a funscript on a connected device (the Handy, the Svakom Sam Neo 2 Pro, others) in time
with a video. That covers both videos in the library and videos playing on websites. Scripts
should be found online automatically, or made locally by analysing the video. On websites a
badge should mark videos that have a script, with an option to show only those.

Decided with the user (2026-12-04):

- Devices are reached through **Intiface Central**, which the user runs. Slate speaks the
  Buttplug protocol to it over a local WebSocket. Intiface handles Bluetooth and USB pairing
  and the per-brand details.
  *Changed 2026-12-04:* the user's own devices (The Handy, Svakom Sam Neo 2 Pro) are now
  driven by Slate itself over Bluetooth (`src-tauri/src/haptics/bluetooth/`, protocols from
  Buttplug's device config), switched on in Settings → Sync. Intiface stays for other devices.
- Scripts come from **online script sites** and from **local generation**.
- Websites get **badges plus a filter**.

## Findings that shape the design

- **No script site has a public search API.** That covers EroScripts, FapTap, ScriptAxis and the
  Handy's script database. Finding a script for a video online means reading each site's
  pages or using the user's login there, site by site, within that site's terms. It also
  sends the video's title or address to that site, which is a privacy cost in an app built
  to keep browsing private.
- **Matching a web video to a script is fuzzy.** Scripts are published per scene, named by
  title and performer. A page's title is the only key. Badges on a page of thumbnails mean
  one lookup per thumbnail.
- **Local generation is feasible.** Open-source tools do it:
  - Python-Funscript-Editor's motion tracker tracks a region the user marks.
  - FunGen and VR-Funscript-AI-Generator use YOLO object detection.
  - funscript-ai works from the audio.

  Tracking a static or POV scene works well. A moving camera works poorly without AI.
- **Device commands differ by kind.** A stroker (the Handy) takes position-over-time moves
  (`LinearCmd`). The Sam Neo 2 Pro is driven by intensity (`ScalarCmd`: vibrate, suction).
  A funscript is positions over time, so for intensity devices the speed of movement becomes
  the intensity.

## Architecture

- `sync::buttplug`: a small client for Buttplug spec v3 over `ws://127.0.0.1:12345`. It
  handles the handshake, scanning, the device list, `LinearCmd`, `ScalarCmd` and `StopAllDevices`.
  It is written directly against the JSON messages rather than the heavy `buttplug` crate,
  and is local only, never through the proxy.
- `sync::funscript`: pure code that parses `.funscript` JSON and answers "where should the
  device be at time t, and where next", with the offset and range the user sets.
- `sync::player`: a clock-follower. Given the video's time and paused state, it sends the next
  move ahead of time. It re-seeks on jumps and stops everything on pause, on lock and on the
  panic key.
- Video time comes from:
  - **the library player:** the app's own `<video>`, which reports its time directly.
  - **websites:** a small script in the tab reports the playing `<video>`'s time and pause
    state about every 100 ms. It is the same idea as the media probe used for the idle lock.
- Scripts are stored encrypted in the profile, like videos, and linked to a library video or
  a page address.

## Phases

1. **Library sync.** Connect to Intiface, list devices, attach a `.funscript` to a library
   video (pick a file, or auto-match by name in a folder), and play in sync. Settings gets a
   Devices section with an offset (latency), a stroke range and Test. The panic key, lock and
   pause stop the device.
2. **Website sync.** A Sync button in the toolbar for the video playing in the tab, with a
   script chosen by hand. Sync follows seeking and pausing.
3. **Local generation.** "Make a script" for a library video, or a saved stream:
   - ffmpeg decodes small grey frames.
   - Slate tracks vertical motion in a region the user marks, or the whole frame.
   - Slate turns peaks and troughs into actions and lets the user preview and adjust.

   This starts as plain motion tracking, which runs on any PC; an AI model could come later.
4. **Online lookup, badges, filter.** Per-site adapters, only for sites the user names and
   switches on. Each one searches by title and offers matches for the user to confirm.
   Badges and the "only with scripts" filter work on top of the adapters, one supported site
   at a time.

Phases 1 and 2 are useful on their own and need no third party. Phase 4 depends on the open
questions.

### Website sync as built

- A script is remembered per page address, without the `#` part. The device follows the page
  whenever it is in front, until the tab goes to another page.
- The tab is asked about ten times a second for its main video. That is the biggest video
  playing, or else the biggest that has started, and the clock runs on between answers.
- Only one source drives the device. The library player takes over from a tab, and a tab
  takes over again when it is in front once the player has closed.
- **Limit:** a player inside a frame from another site, an embedded player, cannot be read.
  WebView2 does not let a page script look into it.

### Local script making: design

Made for a library video from the player, with "Make a script". One video at a time. Locking
the app cancels it.

1. **Reading the video.** Videos are encrypted at rest. A server bound to 127.0.0.1, with a
   random path, serves the decrypted video by range for as long as the job runs. ffmpeg reads
   it from there with no proxy, so no plaintext copy is written to disk.
2. **Frames.** ffmpeg decodes 96×96 grey frames at 24 per second to a pipe.
3. **Motion** (`slate_core::motion`, pure).
   - The frame is split into 8×8 blocks.
   - For each textured block, block matching finds its vertical shift since the last frame,
     with sub-pixel refinement.
   - Camera motion is not subtracted per frame: in a close-up the action fills most of the
     frame, so its median would be the action itself. Slow pans go with the drift (step 5).
4. **Region.** In each window of a few seconds, the blocks that move most are taken as the
   action. Their mean shift is the motion signal, so no region needs marking in the
   common case.
5. **Positions.**
   - The signal is integrated into a position.
   - Drift is removed with a high-pass filter, and the result is smoothed.
   - Turning points are kept when they reverse by enough of the local range.
   - Each turning point is scaled to 0–100 against its neighbourhood.
   - Quiet stretches produce no actions.
6. The result is attached as "Made by Slate". It is offered only for a video with no script,
   so it never replaces one the user added.

Limits: it follows visible up-and-down motion. A moving camera, cuts and off-screen action
make it worse; a marked region or an AI model could improve on it later.

### Your own script folder (built)

A local stand-in for online lookup that sends nothing anywhere. In Settings → Sync the user
names a folder of `.funscript` files.
- Slate looks through it by file name, up to 8 folders deep and 50,000 files. What it finds
  is kept in memory for 30 seconds and forgotten on lock.
- Names are compared with video and page titles as sets of meaningful words, dropping words
  like "1080p", "mp4" and "the". A pair needs at least two words in common.
- The best fit is offered in the player and in the sync bar as "Found in your folder".
- Only files the folder holds can be attached: the command reads nothing outside it.

### Marks on web pages (built)

An option under the folder, off by default.
- Every 2.5 seconds the tab in front is looked at for links with a picture in them, that is,
  video thumbnails.
- The words of each link's title, its picture's alt text and its card are matched against the
  folder. A match gets a small "Script" badge.
- The sync bar can narrow the page to only those videos.
- The page can see the marks, because they are in its own document. It never sees the scripts'
  names: only link numbers and an on/off switch go into the page.

### Online lookup (built)

The user chose an automatic resolver, with badges first on the sites their library videos
come from. What the script sites allow, checked on 2026-12-05:

- **FapTap**: its public search (`/api/videos?q=`) answers without an account, with each
  match's title, length and number of moves. The script itself needs the user's FapTap
  sign-in.
- **EroScripts**: the forum's search is public, but its script categories are hidden unless
  signed in, so an anonymous search finds no scripts.

So the resolver **finds** automatically and the user's own sign-in **fetches**:

1. **Setting.** "Look for scripts online" in Settings → Sync, off by default. Its note says
   what it sends: the video's title, to FapTap, through the app's proxy.
2. **Search.**
   - The query is up to 8 meaningful words of the title.
   - Results are scored with the same matcher as the folder.
   - One request at a time, at least 700 ms apart.
   - Answers are kept in memory for the session and forgotten on lock.
3. **Offer.** When neither the video nor the folder has a script, the player and the sync bar
   say "Found on FapTap: …" with Open. Open shows the match in a new tab and remembers which
   video or page asked.
4. **Catch.** While that request is open (15 minutes):
   - A download ending in `.funscript` is not cancelled. It is saved into the session's
     working folder, read, attached to the video or page that asked, and then deleted.
   - Every other download is still cancelled, as before.
5. **Badges online.** With the setting on, marks also look up page thumbnails online, on any
   site. Every thumbnail's title is sent, so it is capped at a few new lookups per pass and
   40 per page.
   - The folder is still checked first.
   - A link found only online gets a badge naming the site: "FapTap" or "EroScripts".
6. **EroScripts with the user's sign-in** (added 2026-12-05). While the user is signed in to
   the forum in the app's browser (a `_t` cookie), searches go there too with that cookie
   and the browser's user agent:
   - `site.json` names the script categories the account can see (named for scripts, not
     reviews or requests), read once per sign-in.
   - `search.json?q=` with up to 5 words (the forum wants every word), at least 2.5 s apart.
     Only topics in those categories count, scored like the rest.
   - Open shows the topic; its `.funscript` attachment is caught as above.
   - Signed out, nothing is sent to EroScripts; settings and the sync bar say so and offer
     the sign-in.
7. **Why nothing.** The sync bar says why it has no script: looking online is off; the page is
   a list of videos (a search address, or many video links), where the marks answer and the
   page's own title does not; or the sites had nothing, with EroScripts' sign-in offered.
8. **Narrower EroScripts searches** (after a report that a popular scene was not found). The
   forum needs every word of a search, so five words from a title rarely match. Each lookup
   now tries 5 words, then 3, and for the video in front also neighbouring pairs ("lana
   rhoades"), each limited to the script category, until something fits. Settings shows what
   the last lookup did.
   - Speed: FapTap and EroScripts are searched at the same time. FapTap's searches run side by
     side (at most 4 at once across the app); EroScripts' go one at a time, 1 s apart, slowing
     to up to 10 s when the forum answers "too many", and easing back after. Badges look up a
     page's next few thumbnails side by side.
   - More sources: none found with a public search (checked 2026-12-05). ScriptAxis has no
     documented one, so it is not used.
9. **Apply script.** An EroScripts match is fetched with the user's sign-in: the topic's
   `.json`, its first `.funscript` attachment on the forum (the stroke, not an extra axis),
   attached at once. A paid script or one kept elsewhere opens the topic instead.
10. **Video pages and lists.** A video's page (`view_video.php`, `/watch`, `?v=`…) is about
    that video, whatever related thumbnails it shows: no "Only the N" there. Narrowing hides
    only cards in lists of three or more, and only links shown on the page are marked.
11. **Saving.** A saved video takes the page's script into the library with it (a checkbox in
    Downloads, on by default); "Save script file" writes the script to the Downloads folder,
    outside the vault, and not in an ephemeral session.

As built, the self-test serves a `.funscript` download while a page wants one and checks that
it is attached, that the working copy is gone, and that the next one is cancelled again.
Chromium holds back a second automatic download from the same page, so to fetch again the
user opens the match again.

## Answered

On 2026-12-05 the user chose automatic lookup, with badges first on the sites the library
already comes from, and left the choice of script sites open. Later the same day, after a
search page on a big site said only "No script for this page", they chose badges on any site
they visit, and EroScripts searched with their own sign-in.
