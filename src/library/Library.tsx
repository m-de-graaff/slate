import { useEffect, useState, type FormEvent } from "react";
import { errorMessage } from "../api";
import { formatBytes } from "../capture/api";
import Icon from "../Icon";
import { hapticsApi } from "../haptics/api";
import { formatDuration, libraryApi, posterUrl, type Playlist, type Video } from "./api";
import KeptScripts from "./KeptScripts";

type Props = {
  /** Plays `queue` (video ids) from position `index`. */
  onPlay: (queue: number[], index: number) => void;
};

type Shown = "all" | "scripts" | number;

export default function Library({ onPlay }: Props) {
  const [videos, setVideos] = useState<Video[] | null>(null);
  const [playlists, setPlaylists] = useState<Playlist[]>([]);
  const [shown, setShown] = useState<Shown>("all");
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<Sort>("default");
  const [newName, setNewName] = useState("");
  const [renaming, setRenaming] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<number | null>(null);
  const [error, setError] = useState("");
  // Videos with a script attached, and whether only those are shown.
  const [scripted, setScripted] = useState<Set<number>>(new Set());
  const [onlyScripted, setOnlyScripted] = useState(false);

  useEffect(() => {
    let cancelled = false;
    const load = () => {
      void libraryApi.videos().then((all) => !cancelled && setVideos(all ?? []));
      void libraryApi.playlists().then((all) => !cancelled && setPlaylists(all ?? []));
      void hapticsApi
        .scripts()
        .then((all) => !cancelled && setScripted(new Set((all ?? []).map((s) => s.video))))
        .catch(() => {});
    };
    load();
    const stop = libraryApi.onChanged(load);
    return () => {
      cancelled = true;
      void stop.then((unlisten) => unlisten());
    };
  }, []);

  async function run<T>(action: () => Promise<T>, then: (value: T) => void) {
    setError("");
    try {
      then(await action());
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  const playlist = typeof shown === "number" ? (playlists.find((p) => p.id === shown) ?? null) : null;
  const byId = new Map((videos ?? []).map((video) => [video.id, video]));
  const inView = playlist
    ? playlist.videos.map((id) => byId.get(id)).filter((video): video is Video => video !== undefined)
    : (videos ?? []);
  const needle = query.trim().toLowerCase();
  const matching = needle
    ? inView.filter((video) => `${video.title} ${video.site}`.toLowerCase().includes(needle))
    : inView;
  const found = onlyScripted ? matching.filter((video) => scripted.has(video.id)) : matching;
  const listed = sorted(found, sort);

  function createPlaylist(event: FormEvent) {
    event.preventDefault();
    const name = newName.trim();
    if (!name) return;
    void run(
      () => libraryApi.createPlaylist(name),
      (all) => {
        setPlaylists(all);
        setNewName("");
        const made = all.filter((p) => p.name === name).sort((a, b) => b.id - a.id)[0];
        if (made) setShown(made.id);
      },
    );
  }

  function renamePlaylist(event: FormEvent) {
    event.preventDefault();
    if (!playlist || renaming === null) return;
    void run(
      () => libraryApi.renamePlaylist(playlist.id, renaming),
      (all) => {
        setPlaylists(all);
        setRenaming(null);
      },
    );
  }

  const nav = (
    <nav className="library-nav" aria-label="Playlists">
      <button
        type="button"
        className={shown === "all" ? "library-nav-item active" : "library-nav-item"}
        aria-current={shown === "all" ? "page" : undefined}
        onClick={() => setShown("all")}
      >
        <span>All videos</span>
        <span className="count">{videos?.length ?? 0}</span>
      </button>
      <button
        type="button"
        className={shown === "scripts" ? "library-nav-item active" : "library-nav-item"}
        aria-current={shown === "scripts" ? "page" : undefined}
        onClick={() => setShown("scripts")}
      >
        <span>Scripts</span>
      </button>
      {playlists.map((p) => (
        <button
          key={p.id}
          type="button"
          className={shown === p.id ? "library-nav-item active" : "library-nav-item"}
          aria-current={shown === p.id ? "page" : undefined}
          onClick={() => {
            setShown(p.id);
            setRenaming(null);
          }}
        >
          <span>{p.name}</span>
          <span className="count">{p.videos.length}</span>
        </button>
      ))}
      <form className="new-playlist" onSubmit={createPlaylist}>
        <input
          type="text"
          aria-label="New playlist name"
          placeholder="New playlist"
          value={newName}
          maxLength={200}
          onChange={(e) => setNewName(e.target.value)}
        />
        <button type="submit" className="icon-button" aria-label="Create playlist" disabled={!newName.trim()}>
          <Icon name="plus" size={14} />
        </button>
      </form>
    </nav>
  );

  if (shown === "scripts") {
    return (
      <div className="library">
        <div className="library-main">
          <div className="library-head">
            <h1>Scripts</h1>
          </div>
          {nav}
          <KeptScripts videos={videos ?? []} />
        </div>
      </div>
    );
  }

  return (
    <div className="library">
      <div className="library-main">
        <div className="library-head">
          {playlist && renaming !== null ? (
            <form className="row" onSubmit={renamePlaylist}>
              <input
                type="text"
                aria-label="Playlist name"
                value={renaming}
                maxLength={200}
                autoFocus
                onChange={(e) => setRenaming(e.target.value)}
              />
              <button type="submit" className="small">
                Save
              </button>
              <button type="button" className="ghost small" onClick={() => setRenaming(null)}>
                Cancel
              </button>
            </form>
          ) : (
            <h1>{playlist ? playlist.name : "Library"}</h1>
          )}
          <div className="library-tools">
            {playlist && renaming === null && (
              <>
                <button type="button" className="primary small" disabled={listed.length === 0} onClick={() => onPlay(listed.map((v) => v.id), 0)}>
                  Play all
                </button>
                <button type="button" className="ghost small" onClick={() => setRenaming(playlist.name)}>
                  Rename
                </button>
                <button
                  type="button"
                  className="ghost small danger"
                  onClick={() =>
                    void run(
                      () => libraryApi.deletePlaylist(playlist.id),
                      (all) => {
                        setPlaylists(all);
                        setShown("all");
                      },
                    )
                  }
                >
                  Delete playlist
                </button>
              </>
            )}
            <button
              type="button"
              className={onlyScripted ? "filter-toggle on" : "filter-toggle"}
              aria-pressed={onlyScripted}
              title="Show only videos a device can follow"
              onClick={() => setOnlyScripted((on) => !on)}
            >
              <Icon name="pulse" size={14} />
              With scripts
            </button>
            <select className="sort-select" aria-label="Sort videos" value={sort} onChange={(e) => setSort(e.target.value as Sort)}>
              <option value="default">{playlist ? "Playlist order" : "Newest first"}</option>
              <option value="oldest">Oldest first</option>
              <option value="title">Title</option>
              <option value="longest">Longest</option>
              <option value="largest">Largest</option>
            </select>
            <div className="search-wrap">
              <Icon name="search" size={14} />
              <input
                type="search"
                aria-label="Search videos"
                placeholder="Search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
              />
            </div>
          </div>
        </div>
        {nav}
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
        {videos !== null && listed.length === 0 && (
          <div className="library-empty">
            <Icon name="film" size={28} />
            <p>
              {onlyScripted && !needle
                ? "No video here has a script yet. Add or make one from the player."
                : needle || onlyScripted
                ? "No video matches."
                : playlist
                  ? "This playlist is empty. Add videos from All videos."
                  : "Saved videos appear here. Open a page with a video and use the save button in the toolbar."}
            </p>
          </div>
        )}
        <ul className="video-grid" aria-label="Videos">
          {listed.map((video, index) => (
            <li key={video.id} className="video-card">
              <button
                type="button"
                className="video-open"
                aria-label={`Play ${video.title}`}
                onClick={() => onPlay(listed.map((v) => v.id), index)}
              >
                <span className="video-poster">
                  {video.has_thumb ? <img src={posterUrl(video.id)} alt="" loading="lazy" /> : <Icon name="film" size={24} />}
                  <span className="video-duration">{formatDuration(video.duration_ms)}</span>
                  {scripted.has(video.id) && (
                    <span className="video-script" title="A device can follow this video">
                      <Icon name="pulse" size={12} />
                      Script
                    </span>
                  )}
                </span>
                <span className="video-title">{video.title}</span>
                <span className="video-meta">
                  {video.site} · {video.height > 0 ? `${video.height}p · ` : ""}
                  {formatBytes(video.bytes)}
                </span>
              </button>
              <div className="video-actions">
                {playlist ? (
                  <>
                    <button
                      type="button"
                      className="icon-button"
                      aria-label={`Move ${video.title} up`}
                      disabled={index === 0 || needle !== ""}
                      onClick={() => void run(() => libraryApi.moveInPlaylist(playlist.id, video.id, index - 1), setPlaylists)}
                    >
                      <Icon name="up" size={14} />
                    </button>
                    <button
                      type="button"
                      className="icon-button"
                      aria-label={`Move ${video.title} down`}
                      disabled={index === listed.length - 1 || needle !== ""}
                      onClick={() => void run(() => libraryApi.moveInPlaylist(playlist.id, video.id, index + 1), setPlaylists)}
                    >
                      <Icon name="down" size={14} />
                    </button>
                    <button
                      type="button"
                      className="ghost small"
                      onClick={() => void run(() => libraryApi.removeFromPlaylist(playlist.id, video.id), setPlaylists)}
                    >
                      Remove
                    </button>
                  </>
                ) : (
                  <>
                    {playlists.length > 0 && (
                      <select
                        aria-label={`Add ${video.title} to a playlist`}
                        value=""
                        onChange={(e) => {
                          const id = Number(e.target.value);
                          if (id) void run(() => libraryApi.addToPlaylist(id, video.id), setPlaylists);
                        }}
                      >
                        <option value="">Add to playlist…</option>
                        {playlists.map((p) => (
                          <option key={p.id} value={p.id} disabled={p.videos.includes(video.id)}>
                            {p.name}
                          </option>
                        ))}
                      </select>
                    )}
                    {confirming === video.id ? (
                      <>
                        <button
                          type="button"
                          className="small danger"
                          onClick={() =>
                            void run(
                              () => libraryApi.remove(video.id),
                              (all) => {
                                setVideos(all);
                                setConfirming(null);
                                void libraryApi.playlists().then(setPlaylists);
                              },
                            )
                          }
                        >
                          Delete for good
                        </button>
                        <button type="button" className="ghost small" onClick={() => setConfirming(null)}>
                          Keep
                        </button>
                      </>
                    ) : (
                      <button type="button" className="ghost small" aria-label={`Delete ${video.title}`} onClick={() => setConfirming(video.id)}>
                        Delete
                      </button>
                    )}
                  </>
                )}
              </div>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}

/** How the videos are ordered. "default" keeps the list as it comes: newest first, or a
 * playlist's own order. */
type Sort = "default" | "oldest" | "title" | "longest" | "largest";

function sorted(videos: Video[], sort: Sort): Video[] {
  const list = [...videos];
  switch (sort) {
    case "default":
      return list;
    case "oldest":
      return list.sort((a, b) => a.added_at - b.added_at);
    case "title":
      return list.sort((a, b) => (a.title || a.site).localeCompare(b.title || b.site, undefined, { sensitivity: "base", numeric: true }));
    case "longest":
      return list.sort((a, b) => b.duration_ms - a.duration_ms);
    case "largest":
      return list.sort((a, b) => b.bytes - a.bytes);
  }
}
