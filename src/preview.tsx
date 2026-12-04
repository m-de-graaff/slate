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
  list_profiles: ["a".repeat(32), "b".repeat(32)],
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
  get_settings: { panic_hotkey: "Ctrl+Shift+F12", idle_lock_secs: 300, lock_on_minimize: true, lock_on_os_lock: true, dns: "cloudflare", search: "duckduckgo" },
  blocking_status: { ready: true, fetched_at: null },
  history_status: { enabled: true, count: 128 },
  capture_jobs: [
    { id: 1, title: "Evening walk by the river", site: "videos.example.org", state: "done", progress: 1, bytes: 48_234_112, error: null },
    { id: 2, title: "Another clip", site: "example.net", state: "failed", progress: null, bytes: 0, error: "refused" },
    { id: 3, title: "A video that is playing right now, with a long title", site: "videos.example.org", state: "running", progress: 0.42, bytes: 12_582_912, error: null },
    { id: 4, title: "Live stream recording", site: "videos.example.org", state: "running", progress: null, bytes: 3_145_728, error: null },
  ],
  capture_tools: { ffmpeg: true, ytdlp: true, folder: String.raw`C:\Users\you\AppData\Local\app.slate.desktop\tools` },
  library_videos: [
    { id: 1, title: "Evening walk by the river", page_url: "https://videos.example.org/watch/1", site: "videos.example.org", duration_ms: 754_000, width: 1920, height: 1080, bytes: 248_234_112, added_at: 1, has_thumb: false },
    { id: 2, title: "Short clip", page_url: "https://example.net/v/2", site: "example.net", duration_ms: 42_000, width: 1280, height: 720, bytes: 12_234_112, added_at: 2, has_thumb: false },
    { id: 3, title: "A much longer recording with a title that does not fit on one line", page_url: "https://videos.example.org/watch/3", site: "videos.example.org", duration_ms: 3_725_000, width: 854, height: 480, bytes: 734_003_200, added_at: 3, has_thumb: false },
    { id: 4, title: "Rain on the window", page_url: "", site: "example.com", duration_ms: 185_000, width: 1920, height: 1080, bytes: 98_000_000, added_at: 4, has_thumb: false },
  ],
  playlists_list: [
    { id: 1, name: "Evenings", videos: [1, 4] },
    { id: 2, name: "Long ones", videos: [3] },
  ],
  network_status: { dns: "cloudflare", refused_service: 3, refused_filter: 12 },
  history_list: [
    { url: "https://videos.example.org/watch/1", title: "Evening walk by the river", last_visit: Math.floor(Date.now() / 1000) - 600, count: 4 },
    { url: "https://example.com/", title: "Example Domain", last_visit: Math.floor(Date.now() / 1000) - 3600, count: 12 },
    { url: "https://www.wikipedia.org/", title: "Wikipedia", last_visit: Math.floor(Date.now() / 1000) - 26 * 3600, count: 2 },
    { url: "https://example.net/v/2", title: "", last_visit: Math.floor(Date.now() / 1000) - 4 * 86400, count: 1 },
  ],
  haptics_status: {
    status: {
      connected: true,
      server: "Intiface Server",
      error: null,
      devices: [
        { index: 0, name: "Stroker", linear: 1, scalars: [] },
        { index: 1, name: "Vibrating device", linear: 0, scalars: ["Vibrate", "Constrict"] },
      ],
    },
    bluetooth: {
      on: true,
      searching: false,
      error: null,
      devices: [{ index: 1_000_000, name: "The Handy 2 Pro", linear: 1, scalars: [] }],
    },
    prefs: { address: "ws://127.0.0.1:12345", offset_ms: 60, low: 10, high: 90, folder: String.raw`D:\Scripts`, mark_pages: true, online: true, bluetooth: true },
  },
  haptics_bluetooth: { on: true, searching: true, error: null, devices: [] },
  haptics_load: true,
  // `?nosync`: a page of videos with nothing found, to see the sync bar say why.
  haptics_tab: {
    script: params.has("nosync") ? null : { page: "https://example.com/", name: "evening-walk.funscript", actions: 1240, duration_ms: 750_000 },
    following: !params.has("nosync"),
    video: params.has("nosync") ? null : { time_ms: 83_000, playing: true, rate: 1 },
    connected: true,
    marked: params.has("nosync") ? 0 : 3,
    only_marked: false,
    links: 24,
    checked: 9,
    pending: 0,
    marking: true,
    online: true,
  },
  script_online_status: { on: true, eroscripts: false },
  scripts_folder_count: 214,
  // "Make one" in the player goes straight to shaping: the job is done.
  script_make: { video: 2, state: "done", progress: 1, error: null, actions: 96 },
  script_shape: { video: 2, actions: 96, graph: Array.from({ length: 300 }, (_, i) => Math.round(50 + 45 * Math.sin(i / 4) * (0.6 + 0.4 * Math.sin(i / 37)))) },
  script_feel: true,
  script_keep: 96,
  script_lookup: params.has("nosync") ? [] : [{ site: "FapTap", title: "Short clip, the full scene", url: "https://faptap.net/v/1", actions: 640, duration_ms: 42_000, score: 0.8, downloadable: true }],
  script_suggest: null,
  scripts_list: [{ video: 1, name: "evening-walk.funscript", actions: 1240, duration_ms: 750_000 }],
  update_status: { version: "0.1.0", enabled: params.has("updates") },
  update_check: { version: "0.2.0", notes: "Faster script lookups." },
  scripts_kept: [
    { id: 1, name: "BrattySis Lana Rhoades - Pornhubcom.funscript", page: "https://www.pornhub.com/view_video.php?viewkey=ph5b6387e0249c7", actions: 1834, duration_ms: 1_920_000, added_at: 2 },
    { id: 2, name: "evening-walk.funscript", page: null, actions: 1240, duration_ms: 750_000, added_at: 1 },
  ],
  sharing_status: {
    on: true,
    address: "192.168.1.20:51234",
    qr: fakeQr(),
    pairing_left: 97,
    devices: [
      { id: "ab".repeat(16), name: "Pixel 8", added_at: 1, last_seen: Math.floor(Date.now() / 1000) - 3 * 3600 },
      { id: "cd".repeat(16), name: "Tablet", added_at: 2, last_seen: null },
    ],
  },
};

/** A stand-in for the app's QR code: a fixed pattern of squares. */
function fakeQr(): string {
  const n = 25;
  let cells = "";
  for (let y = 0; y < n; y++)
    for (let x = 0; x < n; x++) if ((x * 7 + y * 13 + x * y) % 5 < 2) cells += `M${x} ${y}h1v1h-1z`;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${n} ${n}"><path d="${cells}" fill="#000"/></svg>`;
}
(window as unknown as { __TAURI_INTERNALS__: object }).__TAURI_INTERNALS__ = {
  transformCallback: () => 0,
  invoke: async (command: string) => (command in answers ? answers[command] : null),
};

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
