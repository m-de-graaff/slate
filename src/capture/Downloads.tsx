import { useEffect, useState } from "react";
import { errorMessage } from "../api";
import Icon from "../Icon";
import type { TabInfo } from "../browser/api";
import { hapticsApi, type PageScript } from "../haptics/api";
import { captureApi, failureText, formatBytes, type JobInfo, type ToolsStatus } from "./api";

type Props = {
  tab: TabInfo | null;
  jobs: JobInfo[];
  tools: ToolsStatus | null;
};

/** The last part of an address's path, or its host. */
function fileName(url: string): string {
  try {
    const parsed = new URL(url);
    const last = parsed.pathname.split("/").filter(Boolean).pop();
    return last ? decodeURIComponent(last) : parsed.host;
  } catch {
    return url;
  }
}

function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return "";
  }
}

/** What a candidate is, in words: a stream is saved at its best quality. */
function kindText(kind: string): string {
  return kind === "hls" ? "Streamed video, best quality" : "Video file";
}

/** The badge at the start of a download: what state it is in, at a glance. */
function JobBadge({ state }: { state: JobInfo["state"] }) {
  const icon = state === "done" ? "check" : state === "failed" ? "alert" : state === "queued" ? "clock" : state === "cancelled" ? "close" : null;
  return (
    <span className={`job-badge ${state}`} aria-hidden="true">
      {icon ? <Icon name={icon} size={14} /> : <span className="job-spinner" />}
    </span>
  );
}

function stateText(job: JobInfo): string {
  switch (job.state) {
    case "queued":
      return "Waiting";
    case "running":
      return job.progress === null
        ? `Saving, ${formatBytes(job.bytes)}`
        : `Saving, ${Math.round(job.progress * 100)}%, ${formatBytes(job.bytes)}`;
    case "done":
      return `Saved, ${formatBytes(job.bytes)}`;
    case "cancelled":
      return "Cancelled";
    case "failed":
      return failureText(job.error);
  }
}

export default function Downloads({ tab, jobs, tools }: Props) {
  const [error, setError] = useState("");
  const pageUrl = tab?.url ?? "";
  const onPage = tab !== null && /^https?:\/\//.test(pageUrl);
  const media = onPage ? tab.media : [];
  const finished = jobs.some((job) => job.state !== "queued" && job.state !== "running");
  // The script remembered for the page: saved with the video unless the user says not to, or
  // saved on its own as a file.
  const [script, setScript] = useState<PageScript | null>(null);
  const [withScript, setWithScript] = useState(true);
  const [exported, setExported] = useState("");
  const [kept, setKept] = useState(false);
  const tabId = tab?.id;

  useEffect(() => {
    setScript(null);
    setExported("");
    setKept(false);
    if (tabId === undefined || !onPage) return;
    let cancelled = false;
    void hapticsApi
      .tab(tabId)
      .then((sync) => !cancelled && setScript(sync.script))
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [tabId, pageUrl, onPage]);

  async function keepScript() {
    if (!tab) return;
    setError("");
    try {
      setKept((await hapticsApi.keepScript(tab.id)) !== null);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function exportScript() {
    if (!tab) return;
    setError("");
    setExported("");
    try {
      const path = await hapticsApi.exportScript(tab.id);
      if (path) setExported(path);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function save(url?: string) {
    if (!tab) return;
    setError("");
    try {
      await captureApi.save(tab.id, url, Boolean(script) && withScript);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  return (
    <div className="downloads-view">
      <section aria-labelledby="on-page">
        <h2 id="on-page">On this page</h2>
        {tools && !tools.ffmpeg && (
          <p className="note warn">
            Saving needs ffmpeg. Put <code>ffmpeg.exe</code> and <code>ffprobe.exe</code> in {tools.folder} or on
            the PATH.
          </p>
        )}
        {!onPage && <p className="note">Open a page with a video to save it.</p>}
        {script && (
          <div className="script-row">
            <span className="media-icon" aria-hidden="true">
              <Icon name="pulse" size={16} />
            </span>
            <span className="media-name" title={script.name}>
              Script
              <span className="media-host">
                {script.name} · {script.actions} moves
              </span>
            </span>
            <label className="check">
              <input type="checkbox" checked={withScript} onChange={(e) => setWithScript(e.target.checked)} />
              Save with the video
            </label>
            <button type="button" className="small" onClick={() => void keepScript()} disabled={kept}>
              {kept ? "Kept in vault" : "Keep in vault"}
            </button>
            <button type="button" className="ghost small" onClick={() => void exportScript()}>
              Export file
            </button>
          </div>
        )}
        {kept && (
          <p className="note" role="status">
            Kept in the vault. It is under Scripts in the Library.
          </p>
        )}
        {exported && (
          <p className="note" role="status">
            Saved to {exported}. That file is outside Slate's vault.
          </p>
        )}
        {onPage && media.length === 0 && (
          <p className="note">This page has not loaded a video that can be saved. Start playing it first.</p>
        )}
        {media.length > 0 && (
          <ul className="media-list">
            {[...media].reverse().map((candidate) => (
              <li key={candidate.url} className="media-row">
                <span className={`media-icon ${candidate.kind}`} aria-hidden="true">
                  <Icon name="film" size={16} />
                </span>
                <span className="media-name" title={candidate.url}>
                  {kindText(candidate.kind)}
                  <span className="media-host">
                    {hostOf(candidate.url)} · {fileName(candidate.url)}
                  </span>
                </span>
                <button
                  type="button"
                  className="primary small"
                  aria-label={`Save ${fileName(candidate.url)}`}
                  disabled={tools !== null && !tools.ffmpeg}
                  onClick={() => void save(candidate.url)}
                >
                  Save
                </button>
              </li>
            ))}
          </ul>
        )}
        {onPage && tools?.ytdlp && (
          <button type="button" className="ghost find" disabled={!tools.ffmpeg} onClick={() => void save()}>
            <Icon name="search" size={14} />
            Find the video with yt-dlp
          </button>
        )}
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
      </section>
      <section aria-labelledby="downloads">
        <div className="section-head">
          <h2 id="downloads">Downloads</h2>
          {finished && (
            <button type="button" className="ghost small" onClick={() => void captureApi.clearFinished()}>
              Clear finished
            </button>
          )}
        </div>
        {jobs.length === 0 && <p className="note">Nothing saved in this session yet.</p>}
        {jobs.length > 0 && (
          <ul className="job-list">
            {[...jobs].reverse().map((job) => (
              <li key={job.id} className={`job ${job.state}`}>
                <JobBadge state={job.state} />
                <div className="job-text">
                  <span className="job-title">{job.title || job.site}</span>
                  <span className="job-state">
                    {job.site && `${job.site} · `}
                    {stateText(job)}
                  </span>
                  {(job.state === "running" || job.state === "queued") && (
                    <div
                      className={job.progress === null ? "progress unknown" : "progress"}
                      role="progressbar"
                      aria-label={`Progress of ${job.title}`}
                      aria-valuemin={0}
                      aria-valuemax={100}
                      aria-valuenow={job.progress === null ? undefined : Math.round(job.progress * 100)}
                    >
                      <div style={{ width: `${Math.round((job.progress ?? 0.3) * 100)}%` }} />
                    </div>
                  )}
                </div>
                {(job.state === "running" || job.state === "queued") && (
                  <button
                    type="button"
                    className="icon-button"
                    aria-label={`Cancel ${job.title}`}
                    onClick={() => void captureApi.cancel(job.id)}
                  >
                    <Icon name="close" size={14} />
                  </button>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
