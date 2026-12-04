import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type JobState = "queued" | "running" | "done" | "failed" | "cancelled";

export type JobInfo = {
  id: number;
  title: string;
  site: string;
  state: JobState;
  /** 0 to 1, or null while the length is not known. */
  progress: number | null;
  bytes: number;
  error: string | null;
};

export type ToolsStatus = { ffmpeg: boolean; ytdlp: boolean; folder: string };

export const captureApi = {
  /** Saves `url`, an address the tab's page loaded; with no `url`, asks yt-dlp for the page's video. */
  /** `withScript`: the page's script, if it has one, goes into the library with the video. */
  save: (tab: number, url?: string, withScript = true) => invoke<number>("capture_save", { tab, url: url ?? null, withScript }),
  jobs: () => invoke<JobInfo[]>("capture_jobs"),
  cancel: (id: number) => invoke<void>("capture_cancel", { id }),
  clearFinished: () => invoke<void>("capture_clear"),
  tools: () => invoke<ToolsStatus>("capture_tools"),
  onJobsChanged: (handler: (jobs: JobInfo[]) => void): Promise<UnlistenFn> =>
    listen<JobInfo[]>("downloads-changed", (event) => handler(event.payload)),
};

const FAILURES: Record<string, string> = {
  no_ffmpeg: "ffmpeg was not found.",
  no_ytdlp: "yt-dlp was not found.",
  not_found: "No video was found on the page.",
  refused: "The site refused the download.",
  unsupported: "This video cannot be saved as it is.",
  network: "The connection failed.",
  failed: "The download failed.",
};

export function failureText(code: string | null): string {
  return (code && FAILURES[code]) || FAILURES.failed;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${(bytes / 1024 / 1024 / 1024).toFixed(2)} GB`;
}
