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
  site: url ? new URL(url).hostname.replace(/^www\./, "") : "", blocked: 12, http_warning: null, ...extra,
});
const blank = params.get("screen") === "start";
const snapshot = {
  tabs: [
    blank ? tab(1, "", "", { blocked: 0, can_go_back: false }) : tab(1, "Example Domain", "https://example.com/"),
    tab(2, "A video that is playing right now, with a long title", "https://videos.example.org/watch/42", { audible: true }),
    tab(3, "Wikipedia", "https://www.wikipedia.org/", { loading: true }),
  ],
  active: 1,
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
