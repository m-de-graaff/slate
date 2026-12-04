import { useEffect, useRef, useState, type ChangeEvent } from "react";
import { errorMessage } from "../api";
import Icon from "../Icon";
import { formatDuration } from "../library/api";
import { hapticsApi, type Suggestion, type TabSync } from "./api";

type Props = {
  tab: number;
  /** The tab's address: a new page may fit another script. */
  page: string;
  sync: TabSync | null;
  onChange: (sync: TabSync) => void;
  onSettings: () => void;
  onClose: () => void;
};

function videoText(sync: TabSync): string {
  if (!sync.following) return "";
  if (!sync.video) return "Looking for the video…";
  return sync.video.playing ? `Following at ${formatDuration(sync.video.time_ms)}` : `Paused at ${formatDuration(sync.video.time_ms)}`;
}

/** Under the toolbar: the script a device plays with the video in the tab. */
export default function SyncBar({ tab, page, sync, onChange, onSettings, onClose }: Props) {
  const fileRef = useRef<HTMLInputElement>(null);
  const [error, setError] = useState("");
  // Without a script, one from the user's folder whose name fits the page's title.
  const [found, setFound] = useState<Suggestion | null>(null);
  const hasScript = Boolean(sync?.script);
  useEffect(() => {
    setFound(null);
    if (hasScript) return;
    let cancelled = false;
    void hapticsApi
      .suggest({ tab })
      .then((s) => !cancelled && setFound(s))
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [tab, hasScript, page]);

  async function useFound() {
    if (!found) return;
    setError("");
    try {
      onChange(await hapticsApi.tabAttachFound(tab, found.path));
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function add(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    setError("");
    try {
      const next = await hapticsApi.tabAttach(tab, file.name, await file.text());
      if (!next.script) setError("That file is not a funscript.");
      onChange(next);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function only(on: boolean) {
    setError("");
    try {
      onChange(await hapticsApi.tabOnly(tab, on));
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function remove() {
    setError("");
    try {
      onChange(await hapticsApi.tabDetach(tab));
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  const status = sync ? videoText(sync) : "";

  return (
    <div className="sync-bar" role="region" aria-label="Device sync">
      <Icon name="pulse" size={14} />
      {sync?.script ? (
        <span className="sync-text">
          Synced to <strong>{sync.script.name}</strong>
          <span className="muted"> · {sync.script.actions} moves</span>
          {status && <span className="muted"> · {status}</span>}
        </span>
      ) : found ? (
        <span className="sync-text">
          Found in your folder: <strong>{found.name}</strong>
        </span>
      ) : (
        <span className="sync-text muted">No script for this page. The device follows the biggest video on it.</span>
      )}
      {sync && sync.marked > 0 && (
        <button
          type="button"
          className={sync.only_marked ? "filter-toggle small on" : "filter-toggle small"}
          aria-pressed={sync.only_marked}
          onClick={() => void only(!sync.only_marked)}
        >
          Only the {sync.marked} with scripts
        </button>
      )}
      {sync && !sync.connected && (
        <button type="button" className="ghost small" onClick={onSettings}>
          Connect a device
        </button>
      )}
      {sync?.script ? (
        <>
          <button type="button" className="ghost small" onClick={() => fileRef.current?.click()}>
            Replace
          </button>
          <button type="button" className="ghost small" onClick={() => void remove()}>
            Remove
          </button>
        </>
      ) : (
        <>
          {found && (
            <button type="button" className="small" onClick={() => void useFound()}>
              Use it
            </button>
          )}
          <button type="button" className={found ? "ghost small" : "small"} onClick={() => fileRef.current?.click()}>
            Add a script…
          </button>
        </>
      )}
      {error && (
        <span className="error" role="alert">
          {error}
        </span>
      )}
      <input ref={fileRef} type="file" accept=".funscript,.json" hidden aria-label="Script file" onChange={(e) => void add(e)} />
      <button type="button" className="ghost small icon-only" aria-label="Close sync" onClick={onClose}>
        <Icon name="close" size={14} />
      </button>
    </div>
  );
}
