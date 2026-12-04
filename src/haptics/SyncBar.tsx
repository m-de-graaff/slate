import { useRef, useState, type ChangeEvent } from "react";
import { errorMessage } from "../api";
import Icon from "../Icon";
import { formatDuration } from "../library/api";
import { hapticsApi, type TabSync } from "./api";

type Props = {
  tab: number;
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
export default function SyncBar({ tab, sync, onChange, onSettings, onClose }: Props) {
  const fileRef = useRef<HTMLInputElement>(null);
  const [error, setError] = useState("");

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
      ) : (
        <span className="sync-text muted">No script for this page. The device follows the biggest video on it.</span>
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
        <button type="button" className="small" onClick={() => fileRef.current?.click()}>
          Add a script…
        </button>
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
