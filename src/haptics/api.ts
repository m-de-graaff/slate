import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { scriptProviders } from "../extensions/scripts";

/** A device Slate can drive: over its own Bluetooth, or one Intiface has connected. */
export type HapticDevice = {
  index: number;
  name: string;
  /** Features that move to a place (strokers). */
  linear: number;
  /** Features set to an intensity, by kind: "Vibrate", "Constrict"... */
  scalars: string[];
};

export type HapticStatus = { connected: boolean; server: string; devices: HapticDevice[]; error: string | null };

/** Slate's own Bluetooth: The Handy and the Svakom Sam Neo 2, without Intiface. */
export type BluetoothStatus = { on: boolean; searching: boolean; devices: HapticDevice[]; error: string | null };

export type HapticPrefs = { address: string; offset_ms: number; low: number; high: number; folder: string; mark_pages: boolean; online: boolean; bluetooth: boolean };

/** A video on a script site whose title fits; its script is downloaded there, signed in.
 * `actions` is 0 where the site does not say (EroScripts). */
/** A script found online. `downloadable`: Slate can fetch it and play it here; if not, it
 * plays only on its own site, as its maker chose. */
export type Found = { site: string; title: string; url: string; actions: number; duration_ms: number; score: number; downloadable: boolean };

/** Whether looking online is on, and whether EroScripts is searched (the user is signed in to it). */
export type OnlineStatus = { on: boolean; eroscripts: boolean; note: string | null };

type Target = { video: number } | { tab: number };

function targetArgs(target: Target): { video: number | null; tab: number | null } {
  return { video: "video" in target ? target.video : null, tab: "tab" in target ? target.tab : null };
}

/** A script in the user's own folder whose name fits a video. */
export type Suggestion = { path: string; name: string; score: number };

export type Attached = { video: number; name: string; actions: number; duration_ms: number };

/** A script kept in the vault's own collection of scripts. */
export type KeptScript = { id: number; name: string; page: string | null; actions: number; duration_ms: number; added_at: number };

/** A script remembered for a web page. */
export type PageScript = { page: string; name: string; actions: number; duration_ms: number };

/** Part of a video frame, as shares of its width and height. */
export type Area = { x: number; y: number; width: number; height: number };

/** How a made script is shaped, each from 0 to 1. */
export type Tuning = { strength: number; detail: number; smoothness: number };

export const DEFAULT_TUNING: Tuning = { strength: 1, detail: 0.3, smoothness: 1 / 12 };

/** A made script shaped with some tuning: positions (0 to 100) at even steps, to draw. */
export type Shaped = { video: number; actions: number; graph: number[] };

/** A script being made from a library video's motion. */
export type MakeStatus = { video: number; state: "running" | "done" | "failed"; progress: number; error: string | null; actions: number };

export type VideoClock = { time_ms: number; playing: boolean; rate: number };

/** Sync for one tab: its page's script, and whether the device follows it now. */
export type TabSync = {
  script: PageScript | null;
  following: boolean;
  video: VideoClock | null;
  connected: boolean;
  /** Video links on the page that a script in the user's folder fits. */
  marked: number;
  /** True while the page shows only those. */
  only_marked: boolean;
  /** Video links seen on the page, and how many were looked up online. */
  links: number;
  checked: number;
  pending: number;
  /** Video links on pages are being marked. */
  marking: boolean;
  /** Looking online is on. */
  online: boolean;
};

export const hapticsApi = {
  status: () => invoke<{ status: HapticStatus; bluetooth: BluetoothStatus; prefs: HapticPrefs }>("haptics_status"),
  /** Turns Slate's own Bluetooth on or off; remembered for the next unlock. */
  bluetooth: (on: boolean) => invoke<BluetoothStatus>("haptics_bluetooth", { on }),
  connect: (address: string) => invoke<HapticStatus>("haptics_connect", { address }),
  disconnect: () => invoke<void>("haptics_disconnect"),
  scan: () => invoke<void>("haptics_scan"),
  setPrefs: (prefs: HapticPrefs) => invoke<HapticPrefs>("haptics_set_prefs", { prefs }),
  test: (device: number) => invoke<void>("haptics_test", { device }),
  scripts: () => invoke<Attached[]>("scripts_list"),
  attach: (video: number, name: string, text: string) => invoke<Attached | null>("script_attach", { video, name, text }),
  detach: (video: number) => invoke<void>("script_detach", { video }),
  /** The player opened `video` (or closed with null). True if it has a script. */
  load: (video: number | null) => invoke<boolean>("haptics_load", { video }),
  clock: (timeMs: number, playing: boolean, rate: number) => invoke<void>("haptics_clock", { timeMs, playing, rate }),
  folderCount: () => invoke<number>("scripts_folder_count"),
  /** The best script in the user's folder for a library video or a tab's page. */
  suggest: (target: { video: number } | { tab: number }) =>
    invoke<Suggestion | null>("script_suggest", { video: "video" in target ? target.video : null, tab: "tab" in target ? target.tab : null }),
  attachFound: (video: number, path: string) => invoke<Attached | null>("script_attach_found", { video, path }),
  tabAttachFound: (tab: number, path: string) => invoke<TabSync>("haptics_tab_attach_found", { tab, path }),
  /** Makes a script from the motion in `area` of the frame (shares from 0 to 1), or all of it. */
  make: (video: number, area?: Area) => invoke<MakeStatus>("script_make", { video, area: area ?? null }),
  /** The last made script shaped again; null once forgotten (on lock). */
  shape: (tuning: Tuning) => invoke<Shaped | null>("script_shape", { tuning }),
  /** The device plays the last made script as shaped, without attaching it; `load` undoes it. */
  feel: (tuning: Tuning) => invoke<boolean>("script_feel", { tuning }),
  /** Attaches the last made script as shaped. Its number of actions. */
  keep: (tuning: Tuning) => invoke<number>("script_keep", { tuning }),
  makeStatus: () => invoke<MakeStatus | null>("script_make_status"),
  makeCancel: () => invoke<void>("script_make_cancel"),
  /** Tab `tab` is in front: the device follows it if its page has a script. */
  tab: (tab: number) => invoke<TabSync>("haptics_tab", { tab }),
  tabAttach: (tab: number, name: string, text: string) => invoke<TabSync>("haptics_tab_attach", { tab, name, text }),
  tabOnly: (tab: number, only: boolean) => invoke<TabSync>("haptics_tab_only", { tab, only }),
  tabDetach: (tab: number) => invoke<TabSync>("haptics_tab_detach", { tab }),
  /**
   * Scripts online for a library video or a tab's page, from the extensions that find scripts
   * (Script Finder); empty if none is running.
   */
  lookup: async (target: Target): Promise<Found[]> => {
    if (!scriptProviders.available()) return [];
    const { title, page } = await invoke<{ title: string | null; page: string | null }>("script_target", targetArgs(target));
    if (!title) return [];
    return scriptProviders.find(title, page);
  },
  /** What the extensions that find scripts can reach: `on` if one is running. */
  finderStatus: async (): Promise<OnlineStatus> => {
    if (!scriptProviders.available()) return { on: false, eroscripts: false, note: null };
    const eroscripts = (await scriptProviders.sites()).find((site) => site.name === "EroScripts");
    return { on: true, eroscripts: eroscripts?.ready ?? false, note: eroscripts?.note ?? null };
  },
  /** Looking the videos on a page up online, for marks: on or off, and EroScripts' sign-in. */
  onlineStatus: () => invoke<OnlineStatus>("script_online_status"),
  /** Saves the page's script as a file in the Downloads folder; its path, or null if none. */
  exportScript: (tab: number) => invoke<string | null>("script_export", { tab }),
  keepScript: (tab: number) => invoke<KeptScript | null>("script_keep_page", { tab }),
  kept: () => invoke<KeptScript[]>("scripts_kept"),
  deleteKept: (id: number) => invoke<void>("script_kept_delete", { id }),
  attachKept: (id: number, video: number) => invoke<boolean>("script_kept_attach", { id, video }),
  exportKept: (id: number) => invoke<string | null>("script_kept_export", { id }),
  /** Has the extension that found `url` fetch its script, and attaches it. False if it could
   * not (then `openFound` shows the page instead). */
  applyFound: async (url: string, target: Target): Promise<boolean> => {
    const { title } = await invoke<{ title: string | null; page: string | null }>("script_target", targetArgs(target));
    const script = await scriptProviders.fetch(url, title ?? "");
    if (!script) return false;
    return invoke<boolean>("script_attach_fetched", { ...targetArgs(target), name: script.name, text: script.text });
  },
  /** Opens `url` in a tab; the next script downloaded there is attached to the target. */
  openFound: (url: string, target: { video: number } | { tab: number }) =>
    invoke<number>("script_open_found", { url, video: "video" in target ? target.video : null, tab: "tab" in target ? target.tab : null }),
  /** A script downloaded in a tab was attached: to library video `video`, or to a page (null). */
  onCaught: (handler: (video: number | null) => void): Promise<UnlistenFn> =>
    listen<number | null>("script-caught", (event) => handler(event.payload)),
};
