import { useEffect, useRef, useState, type ChangeEvent, type FormEvent } from "react";
import { errorMessage } from "../api";
import { formatBytes } from "../capture/api";
import { extensionsApi, type Installed } from "../extensions/api";
import ExtensionFrame from "../extensions/ExtensionFrame";
import { runsHere } from "../extensions/ExtensionRuntime";
import Icon from "../Icon";
import { scriptsApi, type Area, type Attached, type MakeStatus } from "../scripts/api";
import { formatDuration, libraryApi, posterUrl, videoUrl, type Video } from "./api";
import MakeStrip from "./MakeStrip";

type Props = {
  /** Ids of the videos to play, in order. */
  queue: number[];
  index: number;
  onIndex: (index: number) => void;
  onClose: () => void;
  /** Opens the page the video was saved from. */
  onOpenPage: (url: string) => void;
  /** The profile's extensions: those with a strip for the player show it under the video. */
  extensions?: Installed[];
};

export default function Player({ queue, index, onIndex, onClose, onOpenPage, extensions = [] }: Props) {
  const [videos, setVideos] = useState<Video[]>([]);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [failed, setFailed] = useState(false);
  const [script, setScript] = useState<Attached | null>(null);
  const videoRef = useRef<HTMLVideoElement>(null);
  const fileRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    let cancelled = false;
    void libraryApi.videos().then((all) => !cancelled && setVideos(all ?? []));
    return () => {
      cancelled = true;
    };
  }, []);

  // Whatever happens, leaving the player is not watching any more, and extensions hear it.
  useEffect(
    () => () => {
      void libraryApi.setPlaying(false);
      void extensionsApi.playerClock({ video: null, title: "", timeMs: 0, playing: false, rate: 1 }).catch(() => {});
    },
    [],
  );

  // The script attached to the video, if it has one.
  const currentId = queue[index];
  useEffect(() => {
    if (currentId === undefined) return;
    let cancelled = false;
    setScript(null);
    void scriptsApi
      .scripts()
      .then((all) => !cancelled && setScript(all.find((s) => s.video === currentId) ?? null))
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [currentId]);

  // A script being made for this video: asked about every second until it is finished.
  const [making, setMaking] = useState<MakeStatus | null>(null);
  const makingVideo = making?.state === "running" ? making.video : null;
  useEffect(() => {
    void scriptsApi
      .makeStatus()
      .then((status) => status?.state === "running" && setMaking(status))
      .catch(() => {});
  }, []);
  useEffect(() => {
    if (makingVideo === null) return;
    const timer = window.setInterval(() => {
      void scriptsApi.makeStatus().then(async (status) => {
        setMaking(status);
        if (status?.state === "done" && status.video === queue[index]) {
          setScript((await scriptsApi.scripts()).find((s) => s.video === status.video) ?? null);
        }
      });
    }, 1000);
    return () => window.clearInterval(timer);
  }, [makingVideo, queue, index]);

  // The strip for making a script: open from "Make one" until closed or the video changes.
  const [makeOpen, setMakeOpen] = useState(false);
  useEffect(() => setMakeOpen(false), [currentId]);

  async function makeScript(area: Area) {
    const id = queue[index];
    if (id === undefined) return;
    setError("");
    try {
      setMaking(await scriptsApi.make(id, area));
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function madeKept() {
    if (currentId === undefined) return;
    setScript((await scriptsApi.scripts()).find((s) => s.video === currentId) ?? null);
    setMakeOpen(false);
  }

  /** Tells the app where the video is, for extensions that follow videos. */
  function tellExtensions(video: HTMLVideoElement, playing: boolean) {
    if (currentId === undefined) return;
    void extensionsApi
      .playerClock({ video: currentId, title: current?.title ?? "", timeMs: video.currentTime * 1000, playing, rate: video.playbackRate })
      .catch(() => {});
  }

  function report() {
    const video = videoRef.current;
    if (video) tellExtensions(video, !video.paused && !video.ended);
  }

  async function addScript(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    event.target.value = "";
    const id = queue[index];
    if (!file || id === undefined) return;
    setError("");
    try {
      const attached = await scriptsApi.attach(id, file.name, await file.text());
      if (!attached) {
        setError("That file is not a funscript.");
        return;
      }
      setScript(attached);
      const video = videoRef.current;
      if (video) tellExtensions(video, !video.paused);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function removeScript() {
    if (!script) return;
    await scriptsApi.detach(script.video);
    setScript(null);
  }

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
            ref={videoRef}
            className="player-video"
            src={videoUrl(queue[index])}
            poster={current?.has_thumb ? posterUrl(current.id) : undefined}
            controls
            autoPlay
            aria-label={current?.title ?? "Video"}
            onPlay={() => {
              void libraryApi.setPlaying(true);
              report();
            }}
            onPause={() => {
              void libraryApi.setPlaying(false);
              report();
            }}
            onSeeked={report}
            onRateChange={report}
            onTimeUpdate={report}
            onWaiting={report}
            onPlaying={report}
            onEnded={() => {
              void libraryApi.setPlaying(false);
              report();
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
          <div className="player-script">
            <Icon name="pulse" size={14} />
            {script ? (
              <>
                <span className="bar-text">
                  Script: <strong>{script.name}</strong>
                  <span className="muted"> · {script.actions} moves</span>
                </span>
                <button type="button" className="ghost small" onClick={() => fileRef.current?.click()}>
                  Replace
                </button>
                <button type="button" className="ghost small" onClick={() => void removeScript()}>
                  Remove
                </button>
              </>
            ) : (
              making?.state === "running" && making.video === current.id && !makeOpen ? (
                <>
                  <span className="bar-text">
                    Making a script from the video's motion…
                    <span className="muted"> {Math.round(making.progress * 100)}%</span>
                  </span>
                  <button type="button" className="ghost small" onClick={() => void scriptsApi.makeCancel()}>
                    Stop
                  </button>
                </>
              ) : (
                <>
                  <span className="bar-text muted">No script for this video.</span>
                  {!makeOpen && (
                    <button type="button" className="ghost small" onClick={() => setMakeOpen(true)}>
                      Make one
                    </button>
                  )}
                  <button type="button" className="ghost small" onClick={() => fileRef.current?.click()}>
                    Add a script…
                  </button>
                </>
              )
            )}
            <input ref={fileRef} type="file" accept=".funscript,.json" hidden aria-label="Script file" onChange={(e) => void addScript(e)} />
          </div>
          {makeOpen && (
            <MakeStrip
              video={current.id}
              hasThumb={current.has_thumb}
              videoRef={videoRef}
              making={making?.video === current.id ? making : null}
              onMake={(area) => void makeScript(area)}
              onCancel={() => void scriptsApi.makeCancel()}
              onKept={() => void madeKept()}
              onClose={() => setMakeOpen(false)}
            />
          )}
          {extensions
            .filter((extension) => runsHere(extension, "player"))
            .map((extension) => (
              <ExtensionFrame key={extension.manifest.id} extension={extension} entry="player" fit />
            ))}
          {making?.state === "failed" && making.video === current.id && !makeOpen && (
            <p className="error" role="alert">
              {making.error}
            </p>
          )}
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
