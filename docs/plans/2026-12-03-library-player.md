# Piece 4: library and player

Branch `capture` (continues from piece 3). Written and executed in the same session.

## What it does

A Library view lists the profile's saved videos (poster, title, length, site, size) with a
search field. Clicking one plays it. Videos can be renamed, deleted and put in playlists;
a playlist plays in order, one video after the other.

## Design

**Playback without a plaintext file.** The app's window registers a private URI scheme,
`media` (served on Windows as `http://media.localhost/`). `/video/<row id>` answers byte
ranges of the video, decrypted from the media store on request; `/poster/<row id>` answers the
poster. The window's own `<video>` element plays it, seeking with range requests; ffmpeg's
fragmented MP4 carries an `mfra` index at its end, which the player uses to seek.

- Only the app's own window can reach the scheme (tabs are a separate engine instance, and
  the handler checks the window label). Only the open session's rows are served; a locked app
  answers 404.
- A response is at most 4 MiB; the player asks again for more.
- The store is cloned out of the session lock, so reading never blocks other commands.
- CSP gains `media-src` and `img-src` for `http://media.localhost`.

**Idle lock.** The player reports when it plays; the lock watcher counts that as activity, as
it does a tab playing a video. Locking unmounts the interface, which stops playback.

**Playlists.** Tables `playlists (id, name, created_at)` and
`playlist_items (playlist_id, video_id, position)`. Deleting a video removes it from every
playlist and deletes its blobs.

**Interface.** Sidebar row "Library". Library view: playlists on the left (All videos, each
playlist with its count, New playlist), a grid of cards on the right. Player view: the video,
its title (rename in place), source page, delete, and for a playlist the queue with the
current one marked; next starts when one ends.

## Tasks

1. `library/serve.rs`: pure range parsing and response shaping (unit tests); handler wiring;
   CSP.
2. `library/playlists.rs` (unit tests), deleting a video, commands, playing flag in the lock
   watcher.
3. Self-test: answers of the scheme (ranges, poster, out of range, unknown id, locked), and
   real playback in the app's window: a `<video>` loads a saved video and seeks to 5 s.
4. Interface: api, Library view, Player, sidebar row, preview fixtures, tests.
5. Verification file.
