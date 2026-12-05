import { useEffect, useState } from "react";
import { errorMessage } from "../api";
import { browserApi } from "../browser/api";
import Icon from "../Icon";
import { scriptsApi, type PageMarks } from "./api";

type Props = {
  tab: number;
  /** The tab's address: a search or a list of videos is told from one video's page by it. */
  page: string;
  marks: PageMarks | null;
  onChange: (marks: PageMarks) => void;
  onSettings: () => void;
  onClose: () => void;
};

const EROSCRIPTS = "https://discuss.eroscripts.com/";
/** With this many video links seen, a page is a list of videos rather than one video. */
const LIST_LINKS = 6;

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
export function isList(marks: PageMarks | null, page: string): boolean {
  if (looksLikeSearch(page)) return true;
  if (looksLikeVideoPage(page)) return false;
  return (marks?.links ?? 0) >= LIST_LINKS;
}

/**
 * What the marks on the page come to, and what would help. `marks` is null until the page has
 * been looked at; the bar is only shown while marks are on. `eroscripts`: signed in there.
 */
export function marksText(marks: PageMarks | null, page: string, eroscripts: boolean | null): Why {
  if (!marks) return { text: "Looking at the videos on this page…" };
  const { marked, checked, online } = marks;
  if (!isList(marks, page)) {
    if (marked > 0) return { text: marked === 1 ? "1 video linked from this page has a script and is marked." : `${marked} videos linked from this page have a script and are marked.` };
    return { text: "No video linked from this page is marked. Marks are for pages that list videos." };
  }
  const pending = online ? marks.pending : 0;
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

/** Under the toolbar: which videos on the page have a script, and showing only those. */
export default function MarksBar({ tab, page, marks, onChange, onSettings, onClose }: Props) {
  const [error, setError] = useState("");
  // Signed in to EroScripts, asked once looking online has found nothing here.
  const [eroscripts, setEroscripts] = useState<boolean | null>(null);
  const nothingOnline = Boolean(marks?.online && marks.marked === 0 && marks.checked > 0 && marks.pending === 0);
  useEffect(() => {
    setEroscripts(null);
    if (!nothingOnline) return;
    let cancelled = false;
    void scriptsApi
      .onlineStatus()
      .then((status) => !cancelled && setEroscripts(status.eroscripts))
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [tab, page, nothingOnline]);

  async function only(on: boolean) {
    setError("");
    try {
      onChange(await scriptsApi.pageMarksOnly(tab, on));
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  const why = marksText(marks, page, eroscripts);
  // Narrowing to marked videos belongs to lists; on one video's page its related videos are
  // not what the bar is about.
  const listPage = isList(marks, page);

  return (
    <div className="marks-bar" role="region" aria-label="Videos with scripts">
      <Icon name="pulse" size={14} />
      <span className="bar-text muted">{why.text}</span>
      {marks && marks.marked > 0 && (listPage || marks.only_marked) && (
        <button
          type="button"
          className={marks.only_marked ? "filter-toggle small on" : "filter-toggle small"}
          aria-pressed={marks.only_marked}
          onClick={() => void only(!marks.only_marked)}
        >
          Only the {marks.marked} with scripts
        </button>
      )}
      {why.action === "settings" && (
        <button type="button" className="small" onClick={onSettings}>
          Settings
        </button>
      )}
      {why.action === "eroscripts" && (
        <button type="button" className="small" onClick={() => void browserApi.open(EROSCRIPTS)}>
          Sign in to EroScripts
        </button>
      )}
      {error && (
        <span className="error" role="alert">
          {error}
        </span>
      )}
      <button type="button" className="ghost small icon-only" aria-label="Close marks" onClick={onClose}>
        <Icon name="close" size={14} />
      </button>
    </div>
  );
}
