import { useEffect, useRef, useState, type ChangeEvent } from "react";
import { errorMessage } from "../api";
import { browserApi } from "../browser/api";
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

const EROSCRIPTS = "https://discuss.eroscripts.com/";
/** With this many video links seen, a page is a list of videos rather than one video. */
const LIST_LINKS = 6;

/** True on a script site itself: its own videos are not looked up there. */
function onScriptSite(page: string): boolean {
  try {
    const host = new URL(page).hostname;
    return host === "faptap.net" || host.endsWith(".faptap.net") || host === "discuss.eroscripts.com";
  } catch {
    return false;
  }
}

/** True if the address looks like one video's page: its related videos do not make it a list. */
export function looksLikeVideoPage(page: string): boolean {
  try {
    const url = new URL(page);
    if (["viewkey", "v", "video_id"].some((key) => url.searchParams.has(key))) return true;
    if (/(^|\/)search(\/|$)/i.test(url.pathname)) return false;
    return /(^|\/)(view_video\.php|watch|embed)(\/|$)/i.test(url.pathname) || /\/(video|videos|v)\/[^/]*\d[^/]*\/?$/i.test(url.pathname);
  } catch {
    return false;
  }
}

/** True if the address looks like a search, which lists videos rather than shows one. */
function looksLikeSearch(page: string): boolean {
  try {
    const url = new URL(page);
    return ["search", "q", "query", "k"].some((key) => url.searchParams.has(key)) || /(^|\/)(search|results)(\/|$)/i.test(url.pathname);
  } catch {
    return false;
  }
}

type Why = { text: string; action?: "settings" | "eroscripts" };

/** True if the page lists videos (a search, or many video links) rather than shows one. */
export function isList(sync: TabSync | null, page: string): boolean {
  if (looksLikeSearch(page)) return true;
  if (looksLikeVideoPage(page)) return false;
  return Boolean(sync?.marking) && (sync?.links ?? 0) >= LIST_LINKS;
}

/** Why nothing was found for the page, and what would help. `eroscripts`: signed in there.
 * `finder`: an extension that finds scripts is running. */
export function whyNoScript(sync: TabSync | null, page: string, eroscripts: boolean | null, finder = true): Why {
  if (onScriptSite(page)) return { text: "No script for this page. Download one here and Slate attaches it." };
  const marking = sync?.marking ?? false;
  const online = sync?.online ?? false;
  const list = isList(sync, page);
  if (list) {
    if (!marking)
      return {
        text: online
          ? "This page lists videos. Turn on marks in Settings to see which of them have a script."
          : "This page lists videos. Turn on marks and looking online in Settings to see which of them have a script.",
        action: "settings",
      };
    const marked = sync?.marked ?? 0;
    const checked = sync?.checked ?? 0;
    const pending = online ? (sync?.pending ?? 0) : 0;
    const progress = pending > 0 ? ` Looking up the rest… ${checked} of ${checked + pending}` : "";
    if (marked > 0)
      return { text: `This page lists videos: ${marked === 1 ? "1 has a script and is marked" : `${marked} have a script and are marked`}.${progress}` };
    if (!online) return { text: "None of the videos here fits a script in your folder. Turn on looking online in Settings to search script sites.", action: "settings" };
    if (checked === 0 && pending === 0) return { text: "This page lists videos. Looking them up…" };
    if (pending > 0) return { text: `This page lists videos. Looking them up… ${checked} of ${checked + pending}` };
    if (eroscripts === false)
      return { text: `None of the ${checked} videos looked up here is on FapTap. Sign in to EroScripts to search there too.`, action: "eroscripts" };
    return { text: `None of the ${checked} videos looked up here has a script online yet.` };
  }
  if (!finder) return { text: "No script for this video. Install the Script Finder extension in Settings to search FapTap and EroScripts.", action: "settings" };
  if (eroscripts === false) return { text: "Nothing on FapTap for this video. Sign in to EroScripts in a tab to search it too.", action: "eroscripts" };
  return { text: "Nothing on FapTap or EroScripts for this video. Add a script you have, or try another title." };
}

/** Under the toolbar: the script a device plays with the video in the tab. */
export default function SyncBar({ tab, page, sync, onChange, onSettings, onClose }: Props) {
  const fileRef = useRef<HTMLInputElement>(null);
  const [error, setError] = useState("");
  // Without a script, one from the user's folder whose name fits the page's title; failing
  // that, one online (only if the user turned looking online on).
  const [found, setFound] = useState<Suggestion | null>(null);
  const [online, setOnline] = useState<Found | null>(null);
  // Signed in to EroScripts, once asked (only when nothing was found).
  const [eroscripts, setEroscripts] = useState<boolean | null>(null);
  const [finder, setFinder] = useState(true);
  const hasScript = Boolean(sync?.script);
  useEffect(() => {
    setFound(null);
    setOnline(null);
    setEroscripts(null);
    if (hasScript) return;
    let cancelled = false;
    void hapticsApi
      .suggest({ tab })
      .then(async (s) => {
        if (cancelled) return;
        setFound(s);
        if (s || onScriptSite(page)) return;
        const list = await hapticsApi.lookup({ tab });
        if (cancelled) return;
        // One Slate can play here comes first; failing that, say where one plays.
        setOnline(list?.find((f) => f.downloadable) ?? list?.[0] ?? null);
        if (!list?.length) {
          const status = await hapticsApi.finderStatus().catch(() => null);
          if (cancelled || !status) return;
          setFinder(status.on);
          if (status.on) setEroscripts(status.eroscripts);
        }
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
      // EroScripts with the user's sign-in: fetched and attached here, no tab needed.
      if (online.site === "EroScripts" && (await hapticsApi.applyFound(online.url, { tab }))) {
        onChange(await hapticsApi.tab(tab));
        return;
      }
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
  const why = whyNoScript(sync, page, eroscripts, finder);
  const nothing = !sync?.script && !found && !online;
  // Narrowing to marked videos belongs to lists; on one video's page its related videos are
  // not what the bar is about.
  const listPage = isList(sync, page);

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
          <span className="muted">
            {online.actions > 0 && ` · ${online.actions} moves`}
            {online.site === "EroScripts"
              ? " · applies with your EroScripts sign-in"
              : online.downloadable
                ? " · download it there and it is used here"
                : ` · its maker allows it only on ${online.site}, so it cannot play here`}
          </span>
        </span>
      ) : (
        <span className="sync-text muted">{why.text}</span>
      )}
      {sync && sync.marked > 0 && (listPage || sync.only_marked) && (
        <button
          type="button"
          className={sync.only_marked ? "filter-toggle small on" : "filter-toggle small"}
          aria-pressed={sync.only_marked}
          onClick={() => void only(!sync.only_marked)}
        >
          Only the {sync.marked} with scripts
        </button>
      )}
      {/* Without a device, "Connect a device" below opens the same settings. */}
      {nothing && why.action === "settings" && sync?.connected !== false && (
        <button type="button" className="small" onClick={onSettings}>
          Settings
        </button>
      )}
      {nothing && why.action === "eroscripts" && (
        <button type="button" className="small" onClick={() => void browserApi.open(EROSCRIPTS)}>
          Sign in to EroScripts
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
              {online.site === "EroScripts" ? "Apply script" : online.downloadable ? `Open ${online.site}` : `Watch on ${online.site}`}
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
