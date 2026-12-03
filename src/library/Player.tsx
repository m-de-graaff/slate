import { useEffect, useState, type FormEvent } from "react";
import { errorMessage } from "../api";
import { formatBytes } from "../capture/api";
import Icon from "../Icon";
import { formatDuration, libraryApi, posterUrl, videoUrl, type Video } from "./api";

type Props = {
  /** Ids of the videos to play, in order. */
  queue: number[];
  index: number;
  onIndex: (index: number) => void;
  onClose: () => void;
  /** Opens the page the video was saved from. */
  onOpenPage: (url: string) => void;
};

export default function Player({ queue, index, onIndex, onClose, onOpenPage }: Props) {
  const [videos, setVideos] = useState<Video[]>([]);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let cancelled = false;
    void libraryApi.videos().then((all) => !cancelled && setVideos(all ?? []));
    return () => {
      cancelled = true;
    };
  }, []);

  // Whatever happens, leaving the player is not watching any more.
  useEffect(() => () => void libraryApi.setPlaying(false), []);

  useEffect(() => {
    setFailed(false);
    setRenaming(null);
  }, [index]);

  const byId = new Map(videos.map((video) => [video.id, video]));
  const current = byId.get(queue[index]) ?? null;
  const hasNext = index + 1 < queue.length;

  async function rename(event: FormEvent) {
    event.preventDefault();
    if (!current || renaming === null) return;
    setError("");
    try {
      setVideos(await libraryApi.rename(current.id, renaming));
      setRenaming(null);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  return (
    <div className="player">
      <div className="player-bar">
        <button type="button" className="ghost back-link" onClick={onClose}>
          <Icon name="back" size={14} />
          Library
        </button>
        {queue.length > 1 && (
          <span className="player-position">
            {index + 1} of {queue.length}
          </span>
        )}
      </div>
      <div className="player-stage">
        {queue[index] !== undefined && (
          <video
            key={queue[index]}
            className="player-video"
            src={videoUrl(queue[index])}
            poster={current?.has_thumb ? posterUrl(current.id) : undefined}
            controls
            autoPlay
            aria-label={current?.title ?? "Video"}
            onPlay={() => void libraryApi.setPlaying(true)}
            onPause={() => void libraryApi.setPlaying(false)}
            onEnded={() => {
              void libraryApi.setPlaying(false);
              if (hasNext) onIndex(index + 1);
            }}
            onError={() => setFailed(true)}
          />
        )}
      </div>
      {failed && (
        <p className="error" role="alert">
          This video could not be played.
        </p>
      )}
      {current && (
        <div className="player-info">
          {renaming !== null ? (
            <form className="row" onSubmit={rename}>
              <input type="text" aria-label="Title" value={renaming} maxLength={200} autoFocus onChange={(e) => setRenaming(e.target.value)} />
              <button type="submit" className="small">
                Save
              </button>
              <button type="button" className="ghost small" onClick={() => setRenaming(null)}>
                Cancel
              </button>
            </form>
          ) : (
            <div className="player-title-row">
              <h1>{current.title}</h1>
              <button type="button" className="ghost small" onClick={() => setRenaming(current.title)}>
                Rename
              </button>
            </div>
          )}
          <p className="video-meta">
            {current.site} · {formatDuration(current.duration_ms)}
            {current.height > 0 && ` · ${current.width}×${current.height}`} · {formatBytes(current.bytes)}
          </p>
          <div className="row">
            <button type="button" className="ghost small" disabled={index === 0} onClick={() => onIndex(index - 1)}>
              Previous
            </button>
            <button type="button" className="ghost small" disabled={!hasNext} onClick={() => onIndex(index + 1)}>
              Next
            </button>
            {current.page_url && (
              <button type="button" className="ghost small" onClick={() => onOpenPage(current.page_url)}>
                <Icon name="globe" size={14} />
                Open the page it came from
              </button>
            )}
          </div>
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
        </div>
      )}
      {queue.length > 1 && (
        <ol className="queue" aria-label="Up next">
          {queue.map((id, position) => {
            const video = byId.get(id);
            return (
              <li key={`${id}-${position}`}>
                <button
                  type="button"
                  className={position === index ? "queue-item current" : "queue-item"}
                  aria-current={position === index ? "true" : undefined}
                  onClick={() => onIndex(position)}
                >
                  <span className="queue-number">{position + 1}</span>
                  <span className="queue-title">{video?.title ?? "…"}</span>
                  <span className="queue-duration">{video ? formatDuration(video.duration_ms) : ""}</span>
                </button>
              </li>
            );
          })}
        </ol>
      )}
    </div>
  );
}
