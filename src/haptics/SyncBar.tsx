import { useEffect, useRef, useState, type ChangeEvent } from "react";
import { errorMessage } from "../api";
import Icon from "../Icon";
import { formatDuration } from "../library/api";
import { hapticsApi, type Found, type Suggestion, type TabSync } from "./api";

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

/** True on a script site itself: its own videos are not looked up there. */
function onScriptSite(page: string): boolean {
  try {
    const host = new URL(page).hostname;
    return host === "faptap.net" || host.endsWith(".faptap.net");
  } catch {
    return false;
  }
}

/** Under the toolbar: the script a device plays with the video in the tab. */
export default function SyncBar({ tab, page, sync, onChange, onSettings, onClose }: Props) {
  const fileRef = useRef<HTMLInputElement>(null);
  const [error, setError] = useState("");
  // Without a script, one from the user's folder whose name fits the page's title; failing
  // that, one online (only if the user turned looking online on).
  const [found, setFound] = useState<Suggestion | null>(null);
  const [online, setOnline] = useState<Found | null>(null);
  const hasScript = Boolean(sync?.script);
  useEffect(() => {
    setFound(null);
    setOnline(null);
    if (hasScript) return;
    let cancelled = false;
    void hapticsApi
      .suggest({ tab })
      .then(async (s) => {
        if (cancelled) return;
        setFound(s);
        if (s || onScriptSite(page)) return;
        const list = await hapticsApi.lookup({ tab });
        if (!cancelled) setOnline(list?.[0] ?? null);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [tab, hasScript, page]);

  async function openOnline() {
    if (!online) return;
    setError("");
    try {
      await hapticsApi.openFound(online.url, { tab });
    } catch (e) {
      setError(errorMessage(e));
    }
  }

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
      ) : online ? (
        <span className="sync-text" title={online.title}>
          Found on {online.site}: <strong>{online.title}</strong>
          <span className="muted"> · {online.actions} moves · download it there and it is used here</span>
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
          {!found && online && (
            <button type="button" className="small" onClick={() => void openOnline()}>
              Open
            </button>
          )}
          <button type="button" className={found || online ? "ghost small" : "small"} onClick={() => fileRef.current?.click()}>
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
