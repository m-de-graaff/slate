// Development only (preview.html, never part of the built app): the interface with a fake
// backend, so that it can be looked at in an ordinary browser. `?screen=launch` shows the
// launch screen; anything else an open session.
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./styles.css";

const params = new URLSearchParams(location.search);
const locked = params.get("screen") === "launch";
const tab = (id: number, title: string, url: string, extra: object = {}) => ({
  id, url, title, loading: false, can_go_back: true, can_go_forward: false, audible: false,
  site: url ? new URL(url).hostname.replace(/^www\./, "") : "", blocked: 12, http_warning: null, media: [], ...extra,
});
const blank = params.get("screen") === "start";
const media = [
  { url: "https://cdn.example.org/v/1080/clip.mp4", kind: "file" },
  { url: "https://cdn.example.org/hls/master.m3u8", kind: "hls" },
];
const snapshot = {
  tabs: [
    blank ? tab(1, "", "", { blocked: 0, can_go_back: false }) : tab(1, "Example Domain", "https://example.com/"),
    tab(2, "A video that is playing right now, with a long title", "https://videos.example.org/watch/42", { audible: true, media }),
    tab(3, "Wikipedia", "https://www.wikipedia.org/", { loading: true }),
  ],
  active: params.get("screen") === "downloads" ? 2 : 1,
  sites_off: [],
  held: ["https://ads.example.net/landing?campaign=1"],
};
const answers: Record<string, unknown> = {
  session_status: locked ? null : { id: "a".repeat(32), name: "Quiet Harbor", ephemeral: false },
  browser_restore: snapshot,
  browser_tabs: snapshot,
  bookmarks_list: [
    { url: "https://example.com/", title: "Example" },
    { url: "https://www.wikipedia.org/", title: "Wikipedia" },
    { url: "https://videos.example.org/", title: "Videos" },
  ],
  browser_suggest: [
    { url: "https://example.com/", title: "Example Domain", bookmark: true },
    { url: "https://example.org/docs/getting-started", title: "Getting started", bookmark: false },
  ],
  get_settings: { panic_hotkey: "Ctrl+Shift+F12", idle_lock_secs: 300, lock_on_minimize: true, lock_on_os_lock: true, dns: "cloudflare" },
  blocking_status: { ready: true, fetched_at: null },
  history_status: { enabled: true, count: 128 },
  capture_jobs: [
    { id: 1, title: "Evening walk by the river", site: "videos.example.org", state: "done", progress: 1, bytes: 48_234_112, error: null },
    { id: 2, title: "Another clip", site: "example.net", state: "failed", progress: null, bytes: 0, error: "refused" },
    { id: 3, title: "A video that is playing right now, with a long title", site: "videos.example.org", state: "running", progress: 0.42, bytes: 12_582_912, error: null },
    { id: 4, title: "Live stream recording", site: "videos.example.org", state: "running", progress: null, bytes: 3_145_728, error: null },
  ],
  capture_tools: { ffmpeg: true, ytdlp: true, folder: String.raw`C:\Users\you\AppData\Local\app.slate.desktop\tools` },
  network_status: { dns: "cloudflare", refused_service: 3, refused_filter: 12 },
};
(window as unknown as { __TAURI_INTERNALS__: object }).__TAURI_INTERNALS__ = {
  transformCallback: () => 0,
  invoke: async (command: string) => (command in answers ? answers[command] : null),
};

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
