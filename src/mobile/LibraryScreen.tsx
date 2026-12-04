import { useEffect, useMemo, useRef, useState } from "react";
import { phoneErrorMessage } from "./errors";
import Icon from "../Icon";
import { formatDuration } from "../library/api";
import { phoneApi, phonePosterUrl, phoneVideoUrl, type Desktop, type PhoneLibrary, type PhonePlaylist, type PhoneVideo } from "./api";

/** The desktop's videos with the phone's copies; a tap plays one full screen. */
export default function LibraryScreen({ desktop }: { desktop: Desktop }) {
  const [library, setLibrary] = useState<PhoneLibrary | null>(null);
  const [playlists, setPlaylists] = useState<PhonePlaylist[]>([]);
  const [list, setList] = useState<number | null>(null);
  const [copying, setCopying] = useState<Record<number, number>>({});
  const [playing, setPlaying] = useState<number | null>(null);
  const [error, setError] = useState("");

  async function load() {
    try {
      const next = await phoneApi.videos();
      setLibrary(next);
      setPlaylists(next.reachable ? await phoneApi.playlists() : []);
      setError("");
    } catch (e) {
      setError(phoneErrorMessage(e));
    }
  }

  useEffect(() => {
    void load();
    const off = phoneApi.onCopy(({ id, progress }) => {
      setCopying((all) => {
        const next = { ...all };
        if (progress >= 1) delete next[id];
        else next[id] = progress;
        return next;
      });
      if (progress >= 1) void load();
    });
    return () => void off.then((unlisten) => unlisten()).catch(() => {});
  }, []);

  const shown = useMemo(() => {
    const videos = library?.videos ?? [];
    const chosen = playlists.find((p) => p.id === list);
    if (!chosen) return videos;
    const byId = new Map(videos.map((v) => [v.id, v]));
    return chosen.videos.map((id) => byId.get(id)).filter((v): v is PhoneVideo => Boolean(v));
  }, [library, playlists, list]);

  async function keep(id: number) {
    setCopying((all) => ({ ...all, [id]: 0 }));
    try {
      await phoneApi.keep(id);
    } catch (e) {
      setCopying(({ [id]: _, ...rest }) => rest);
      setError(phoneErrorMessage(e));
    }
  }

  const current = shown.findIndex((v) => v.id === playing);

  return (
    <section className="phone-library" aria-label="Library">
      <header className="phone-head">
        <h1>Library</h1>
        <span className="muted" title={desktop.address}>
          {library?.reachable === false ? "Desktop not reachable" : desktop.profile}
        </span>
      </header>
      {library?.reachable === false && (
        <p className="phone-note">Only the videos kept on this phone are shown. Open Slate on the desktop, on the same Wi-Fi, to see the rest.</p>
      )}
      {playlists.length > 0 && (
        <div className="phone-chips" role="group" aria-label="Playlists">
          <button type="button" aria-pressed={list === null} onClick={() => setList(null)}>
            All
          </button>
          {playlists.map((p) => (
            <button key={p.id} type="button" aria-pressed={list === p.id} onClick={() => setList(p.id)}>
              {p.name}
            </button>
          ))}
        </div>
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      {library && shown.length === 0 && (
        <p className="phone-empty">{library.reachable ? "No videos here yet. Save some on the desktop." : "No videos are kept on this phone yet."}</p>
      )}
      <ul className="phone-list">
        {shown.map((video) => (
          <li key={video.id}>
            <button type="button" className="phone-row" aria-label={`Play ${video.title}`} onClick={() => setPlaying(video.id)}>
              <span className="phone-poster" aria-hidden="true">
                {video.has_poster ? <img src={phonePosterUrl(video.id)} alt="" /> : <Icon name="film" size={18} />}
                <span className="phone-length">{formatDuration(video.duration_ms)}</span>
              </span>
              <span className="phone-row-text">
                <span className="phone-title">{video.title}</span>
                <span className="muted">
                  {video.height > 0 ? `${video.height}p · ` : ""}
                  {formatSize(video.bytes)}
                </span>
              </span>
            </button>
            {video.on_phone ? (
              <span className="phone-kept" title="Kept on this phone">
                <Icon name="check" size={14} />
                On phone
              </span>
            ) : video.id in copying ? (
              <span className="phone-kept" role="status" aria-label={`Keeping ${video.title}`}>
                {Math.round((copying[video.id] ?? 0) * 100)}%
              </span>
            ) : (
              <button type="button" className="ghost phone-keep" aria-label={`Keep ${video.title} on phone`} onClick={() => void keep(video.id)}>
                <Icon name="download" size={16} />
              </button>
            )}
          </li>
        ))}
      </ul>
      {playing !== null && current >= 0 && (
        <PhonePlayer
          video={shown[current]}
          onEnded={() => setPlaying(shown[current + 1]?.id ?? null)}
          onClose={() => setPlaying(null)}
        />
      )}
    </section>
  );
}

function formatSize(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  return `${Math.max(1, Math.round(bytes / 1e6))} MB`;
}

/** Full screen over everything; the next video in the list follows when one ends. */
function PhonePlayer({ video, onEnded, onClose }: { video: PhoneVideo; onEnded: () => void; onClose: () => void }) {
  const ref = useRef<HTMLVideoElement>(null);
  return (
    <div className="phone-player" role="dialog" aria-label={video.title}>
      <header>
        <button type="button" className="ghost" aria-label="Back" onClick={onClose}>
          <Icon name="back" size={20} />
        </button>
        <span className="phone-title">{video.title}</span>
      </header>
      <video ref={ref} key={video.id} src={phoneVideoUrl(video.id)} controls autoPlay playsInline onEnded={onEnded} />
    </div>
  );
}
