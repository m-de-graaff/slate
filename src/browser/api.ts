import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type TabInfo = {
  id: number;
  url: string;
  title: string;
  loading: boolean;
  can_go_back: boolean;
  can_go_forward: boolean;
  audible: boolean;
  /** Registrable domain of `url`, or "" when there is none. */
  site: string;
  /** Requests blocked since the tab last started loading a page. */
  blocked: number;
  /** The plain-HTTP address waiting for the user's decision, or null. */
  http_warning: string | null;
  /** Videos the page loaded that could be saved, oldest first. */
  media: MediaCandidate[];
};

export type MediaCandidate = { url: string; kind: "hls" | "file" };

export type TabsSnapshot = {
  tabs: TabInfo[];
  active: number | null;
  /** Sites where blocking is switched off. */
  sites_off: string[];
  /** Addresses of windows pages tried to open. */
  held: string[];
};

export type BlockingStatus = { ready: boolean; fetched_at: number | null };

export type NetworkStatus = { dns: string; refused_service: number; refused_filter: number };

export type HistoryStatus = { enabled: boolean; count: number };

export type Bookmark = { url: string; title: string };

export type Visit = { url: string; title: string; last_visit: number; count: number };

export type Suggestion = { url: string; title: string; bookmark: boolean };

export type Bounds ={ x: number; y: number; width: number; height: number };

export const browserApi = {
  tabs: () => invoke<TabsSnapshot>("browser_tabs"),
  /** Puts back the profile's tabs (first call in a session), or opens a first blank tab. */
  restore: () => invoke<TabsSnapshot>("browser_restore"),
  open: (input?: string) => invoke<number>("browser_open", { input: input ?? null }),
  navigate: (id: number, input: string) => invoke<void>("browser_navigate", { id, input }),
  close: (id: number) => invoke<void>("browser_close", { id }),
  activate: (id: number) => invoke<void>("browser_activate", { id }),
  cycle: (forward: boolean) => invoke<void>("browser_cycle", { forward }),
  back: (id: number) => invoke<void>("browser_back", { id }),
  forward: (id: number) => invoke<void>("browser_forward", { id }),
  reload: (id: number) => invoke<void>("browser_reload", { id }),
  stop: (id: number) => invoke<void>("browser_stop", { id }),
  setBounds: (bounds: Bounds) => invoke<void>("browser_set_bounds", bounds),
  setPageVisible: (visible: boolean) => invoke<void>("browser_set_page_visible", { visible }),
  setSiteBlocking: (id: number, enabled: boolean) =>
    invoke<void>("browser_set_site_blocking", { id, enabled }),
  openHeld: (url: string) => invoke<number>("browser_open_held", { url }),
  clearHeld: () => invoke<void>("browser_clear_held"),
  allowHttp: (id: number) => invoke<void>("browser_allow_http", { id }),
  dismissHttpWarning: (id: number) => invoke<void>("browser_dismiss_http_warning", { id }),
  blockingStatus: () => invoke<BlockingStatus>("blocking_status"),
  updateLists: () => invoke<BlockingStatus>("blocking_update"),
  networkStatus: () => invoke<NetworkStatus>("network_status"),
  setDns: (dns: string) => invoke<NetworkStatus>("network_set_dns", { dns }),
  historyStatus: () => invoke<HistoryStatus>("history_status"),
  setHistoryEnabled: (enabled: boolean) => invoke<HistoryStatus>("history_set_enabled", { enabled }),
  clearHistory: () => invoke<HistoryStatus>("history_clear"),
  history: (text: string) => invoke<Visit[]>("history_list", { text }),
  removeVisit: (url: string) => invoke<void>("history_remove", { url }),
  clearCookies: () => invoke<void>("cookies_clear"),
  bookmarks: () => invoke<Bookmark[]>("bookmarks_list"),
  addBookmark: (url: string, title: string) => invoke<Bookmark[]>("bookmark_add", { url, title }),
  removeBookmark: (url: string) => invoke<Bookmark[]>("bookmark_remove", { url }),
  suggest: (text: string) => invoke<Suggestion[]>("browser_suggest", { text }),
  onTabsChanged: (handler: (snapshot: TabsSnapshot) => void): Promise<UnlistenFn> =>
    listen<TabsSnapshot>("tabs-changed", (event) => handler(event.payload)),
  onFocusAddress: (handler: () => void): Promise<UnlistenFn> =>
    listen("focus-address", () => handler()),
};
