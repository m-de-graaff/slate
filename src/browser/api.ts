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
};

export type TabsSnapshot = { tabs: TabInfo[]; active: number | null };

export type Bounds = { x: number; y: number; width: number; height: number };

export const browserApi = {
  tabs: () => invoke<TabsSnapshot>("browser_tabs"),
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
  onTabsChanged: (handler: (snapshot: TabsSnapshot) => void): Promise<UnlistenFn> =>
    listen<TabsSnapshot>("tabs-changed", (event) => handler(event.payload)),
  onFocusAddress: (handler: () => void): Promise<UnlistenFn> =>
    listen("focus-address", () => handler()),
};
