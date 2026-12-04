// Development only (mobile-preview.html): the phone screens with a fake backend. `?phone=none`
// starts with no passcode, `locked` locked, `unpaired` open but not paired, `away` with the
// desktop unreachable; anything else opens the library. The passcode is "123456".
import React from "react";
import ReactDOM from "react-dom/client";
import PhoneApp from "./PhoneApp";
import "../styles.css";
import "./phone.css";

const mode = new URLSearchParams(location.search).get("phone") ?? "open";
const desktop = { profile: "Quiet Harbor", address: "192.168.1.20:51234" };
const state = {
  vault: mode === "none" ? "none" : mode === "locked" ? "locked" : "open",
  desktop: mode === "unpaired" ? null : desktop,
  lock_after_secs: 300,
};
const videos = [
  { id: 1, title: "Evening walk by the river", duration_ms: 754_000, width: 1920, height: 1080, bytes: 248_234_112, has_poster: false, on_phone: true },
  { id: 2, title: "Short clip", duration_ms: 42_000, width: 1280, height: 720, bytes: 12_234_112, has_poster: false, on_phone: false },
  { id: 3, title: "A much longer recording with a title that does not fit on one line", duration_ms: 3_725_000, width: 854, height: 480, bytes: 734_003_200, has_poster: false, on_phone: false },
  { id: 4, title: "Rain on the window", duration_ms: 185_000, width: 1920, height: 1080, bytes: 98_000_000, has_poster: false, on_phone: true },
];
const away = mode === "away";

const answers: Record<string, (args: Record<string, unknown>) => unknown> = {
  phone_status: () => ({ vault: state.vault, desktop: state.desktop }),
  phone_create: () => void (state.vault = "open"),
  phone_unlock: (a) => (a.passcode === "123456" ? ((state.vault = "open"), true) : false),
  phone_lock: () => void (state.vault = "locked"),
  // The camera, as the barcode scanner plugin answers: allowed, then backed out of.
  "plugin:barcode-scanner|check_permissions": () => ({ camera: "granted" }),
  "plugin:barcode-scanner|scan": () => {
    throw new Error("cancelled");
  },
  phone_pair: () => (state.desktop = desktop),
  phone_forget: () => void (state.desktop = null),
  phone_videos: () => ({ reachable: !away, videos: away ? videos.filter((v) => v.on_phone) : videos }),
  phone_playlists: () => [
    { id: 1, name: "Evenings", videos: [1, 4] },
    { id: 2, name: "Long ones", videos: [3] },
  ],
  phone_keep: () => undefined,
  phone_copies_delete: () => 2,
  phone_settings: () => ({ lock_after_secs: state.lock_after_secs }),
  phone_set_settings: (a) => ((state.lock_after_secs = (a.settings as { lock_after_secs: number }).lock_after_secs), { lock_after_secs: state.lock_after_secs }),
  phone_change_passcode: (a) => a.old === "123456",
};

(window as unknown as { __TAURI_INTERNALS__: object }).__TAURI_INTERNALS__ = {
  transformCallback: () => 0,
  invoke: async (command: string, args: Record<string, unknown> = {}) => {
    if (command.startsWith("plugin:event")) return 0;
    return answers[command]?.(args) ?? null;
  },
};

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <PhoneApp />
  </React.StrictMode>,
);
