import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Browser from "./Browser";
import { api } from "../api";
import { browserApi, type TabsSnapshot } from "../browser/api";

let tabsHandler: ((snapshot: TabsSnapshot) => void) | undefined;
let focusHandler: (() => void) | undefined;

vi.mock("../browser/api", () => ({
  browserApi: {
    tabs: vi.fn(),
    restore: vi.fn(),
    open: vi.fn(),
    navigate: vi.fn(),
    close: vi.fn(),
    activate: vi.fn(),
    cycle: vi.fn(),
    back: vi.fn(),
    forward: vi.fn(),
    reload: vi.fn(),
    stop: vi.fn(),
    setBounds: vi.fn(),
    setPageVisible: vi.fn(),
    allowHttp: vi.fn(),
    dismissHttpWarning: vi.fn(),
    blockingStatus: vi.fn().mockResolvedValue({ ready: true, fetched_at: null }),
    updateLists: vi.fn(),
    networkStatus: vi.fn().mockResolvedValue({ dns: "cloudflare", refused_service: 0, refused_filter: 0 }),
    setDns: vi.fn(),
    historyStatus: vi.fn().mockResolvedValue({ enabled: true, count: 0 }),
    setHistoryEnabled: vi.fn(),
    clearHistory: vi.fn(),
    clearCookies: vi.fn(),
    bookmarks: vi.fn().mockResolvedValue([]),
    addBookmark: vi.fn(),
    removeBookmark: vi.fn(),
    suggest: vi.fn().mockResolvedValue([]),
    onTabsChanged: vi.fn(async (handler: (snapshot: TabsSnapshot) => void) => {
      tabsHandler = handler;
      return () => {};
    }),
    onFocusAddress: vi.fn(async (handler: () => void) => {
      focusHandler = handler;
      return () => {};
    }),
  },
}));

vi.mock("../capture/api", async () => {
  const actual = await vi.importActual<typeof import("../capture/api")>("../capture/api");
  return {
    ...actual,
    captureApi: {
      jobs: vi.fn().mockResolvedValue([]),
      tools: vi.fn().mockResolvedValue({ ffmpeg: true, ytdlp: false, folder: "C:\tools" }),
      onJobsChanged: vi.fn().mockResolvedValue(() => {}),
      save: vi.fn(),
      cancel: vi.fn(),
      clearFinished: vi.fn(),
    },
  };
});

vi.mock("../sync/api", async () => {
  const actual = await vi.importActual<typeof import("../sync/api")>("../sync/api");
  const off = { on: false, address: null, qr: null, pairing_left: null, devices: [] };
  return {
    ...actual,
    syncApi: {
      status: vi.fn().mockResolvedValue(off),
      start: vi.fn(),
      stop: vi.fn(),
      pair: vi.fn(),
      removeDevice: vi.fn(),
      onDevicesChanged: vi.fn().mockResolvedValue(() => {}),
    },
  };
});

vi.mock("../api", async () => {
  const actual = await vi.importActual<typeof import("../api")>("../api");
  return { ...actual, api: { lock: vi.fn(), getSettings: vi.fn(), setSearchEngine: vi.fn() } };
});

const mockedBrowser = vi.mocked(browserApi);
const mockedApi = vi.mocked(api);
const profile = { id: "a".repeat(32), name: "Notes", ephemeral: false };

const oneTab: TabsSnapshot = {
  tabs: [
    {
      id: 1,
      url: "https://example.com/",
      title: "Example",
      loading: false,
      can_go_back: false,
      can_go_forward: false,
      audible: false,
      site: "example.com",
      blocked: 0,
      http_warning: null,
      media: [],
    },
  ],
  active: 1,
  sites_off: [],
  held: [],
};

const blankTab: TabsSnapshot = {
  tabs: [{ ...oneTab.tabs[0], url: "", site: "", title: "New tab" }],
  active: 1,
  sites_off: [],
  held: [],
};

function renderBrowser() {
  const onLocked = vi.fn();
  render(<Browser profile={profile} onProfileChange={() => {}} onLocked={onLocked} />);
  return { onLocked };
}

beforeEach(() => {
  vi.clearAllMocks();
  tabsHandler = undefined;
  focusHandler = undefined;
  mockedBrowser.open.mockResolvedValue(1);
  mockedBrowser.setBounds.mockResolvedValue();
  mockedBrowser.setPageVisible.mockResolvedValue();
  mockedBrowser.blockingStatus.mockResolvedValue({ ready: true, fetched_at: null });
  mockedBrowser.networkStatus.mockResolvedValue({ dns: "cloudflare", refused_service: 0, refused_filter: 0 });
  mockedApi.lock.mockResolvedValue();
  mockedApi.getSettings.mockResolvedValue({
    panic_hotkey: "Ctrl+Shift+F12",
    idle_lock_secs: 300,
    lock_on_minimize: true,
    lock_on_os_lock: true,
    dns: "cloudflare",
    search: "duckduckgo",
  });
});

test("asks the backend to restore the session and shows what comes back", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  render(<Browser profile={profile} onProfileChange={() => {}} onLocked={() => {}} />);
  expect(await screen.findByRole("button", { name: "Example" })).toBeInTheDocument();
  expect(mockedBrowser.restore).toHaveBeenCalledTimes(1);
  expect(mockedBrowser.open).not.toHaveBeenCalled();
});

test("reports the page area and shows it", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  expect(mockedBrowser.setBounds).toHaveBeenCalledWith(
    expect.objectContaining({ x: expect.any(Number), y: expect.any(Number), width: expect.any(Number), height: expect.any(Number) }),
  );
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(true);
});

test("follows tab changes from the backend", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  act(() => tabsHandler?.({ tabs: [{ ...oneTab.tabs[0], title: "Renamed" }], active: 1, sites_off: [], held: [] }));
  expect(screen.getByRole("button", { name: "Renamed" })).toBeInTheDocument();
});

test("a blank tab shows the start page hint", async () => {
  mockedBrowser.restore.mockResolvedValue(blankTab);
  renderBrowser();
  expect(await screen.findByRole("search")).toBeInTheDocument();
});

test("settings hides the page and shows profile management; back restores it", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  await userEvent.click(screen.getByRole("button", { name: "Settings" }));
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(false);
  expect(screen.getByRole("heading", { name: "Notes" })).toBeInTheDocument();
  expect(screen.queryByLabelText("Address or search")).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Back to Example" }));
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(true);
  expect(screen.queryByRole("heading", { name: "Notes" })).not.toBeInTheDocument();
  expect(screen.getByLabelText("Address or search")).toBeInTheDocument();
});

test("Esc leaves a section for the page", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  await userEvent.click(screen.getByRole("button", { name: "Settings" }));
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(false);
  await userEvent.keyboard("{Escape}");
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(true);
});

test("choosing a tab, or the open section again, brings the page back", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  const user = userEvent.setup();
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  await user.click(screen.getByRole("button", { name: "Settings" }));
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(false);
  await user.click(screen.getByRole("button", { name: "Example" }));
  expect(mockedBrowser.activate).toHaveBeenCalledWith(1);
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(true);
  await user.click(screen.getByRole("button", { name: "Settings" }));
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(false);
  await user.click(screen.getByRole("button", { name: "Settings" }));
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(true);
});

test("lock asks the backend, then reports locked", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  const { onLocked } = renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  await userEvent.click(screen.getByRole("button", { name: "Lock" }));
  expect(mockedApi.lock).toHaveBeenCalledTimes(1);
  expect(onLocked).toHaveBeenCalledTimes(1);
});

test("keyboard shortcuts in the app's own UI", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  await userEvent.keyboard("{Control>}t{/Control}");
  expect(mockedBrowser.open).toHaveBeenCalledTimes(1);
  await userEvent.keyboard("{Control>}w{/Control}");
  expect(mockedBrowser.close).toHaveBeenCalledWith(1);
  await userEvent.keyboard("{Control>}{Tab}{/Control}");
  expect(mockedBrowser.cycle).toHaveBeenCalledWith(true);
  await userEvent.keyboard("{Control>}l{/Control}");
  expect(screen.getByLabelText("Address or search")).toHaveFocus();
});

test("a focus-address event from a page focuses the address bar", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  act(() => focusHandler?.());
  expect(screen.getByLabelText("Address or search")).toHaveFocus();
});

test("the sidebar collapses and expands", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  await userEvent.click(screen.getByRole("button", { name: "Collapse sidebar" }));
  expect(screen.getByRole("button", { name: "Expand sidebar" })).toBeInTheDocument();
});

const twoTabs: TabsSnapshot = {
  tabs: [oneTab.tabs[0], { ...oneTab.tabs[0], id: 2, url: "", site: "", title: "New tab" }],
  active: 2,
  sites_off: [],
  held: [],
};

test("Ctrl+T focuses the new tab's address bar even when the tab list arrives later", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  mockedBrowser.open.mockResolvedValue(2);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  await userEvent.keyboard("{Control>}t{/Control}");
  act(() => tabsHandler?.(twoTabs));
  const address = screen.getByLabelText("Address or search");
  expect(address).toHaveValue("");
  expect(address).toHaveFocus();
});

test("a new tab opened from a page gets the address bar focus", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  // The backend emits the new tab list and then the focus request, back to back.
  act(() => {
    tabsHandler?.(twoTabs);
    focusHandler?.();
  });
  const address = screen.getByLabelText("Address or search");
  expect(address).toHaveValue("");
  expect(address).toHaveFocus();
});

test("a focus request for a tab that is no longer active is dropped", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  mockedBrowser.open.mockResolvedValue(2);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  await userEvent.keyboard("{Control>}t{/Control}");
  act(() => tabsHandler?.({ ...twoTabs, active: 1 }));
  expect(screen.getByLabelText("Address or search")).not.toHaveFocus();
  act(() => tabsHandler?.(twoTabs));
  expect(screen.getByLabelText("Address or search")).not.toHaveFocus();
});

test("an HTTP warning covers the page and offers to continue or cancel", async () => {
  const warned: TabsSnapshot = {
    ...oneTab,
    tabs: [{ ...oneTab.tabs[0], http_warning: "http://old.example/page" }],
  };
  mockedBrowser.restore.mockResolvedValue(warned);
  render(<Browser profile={profile} onProfileChange={() => {}} onLocked={() => {}} />);
  const warning = await screen.findByRole("alert");
  expect(warning).toHaveTextContent("old.example");
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(false);
  await userEvent.click(screen.getByRole("button", { name: "Continue with HTTP" }));
  expect(mockedBrowser.allowHttp).toHaveBeenCalledWith(1);
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(mockedBrowser.dismissHttpWarning).toHaveBeenCalledWith(1);
});

test("the page comes back when the warning is gone", async () => {
  const warned: TabsSnapshot = {
    ...oneTab,
    tabs: [{ ...oneTab.tabs[0], http_warning: "http://old.example/page" }],
  };
  mockedBrowser.restore.mockResolvedValue(warned);
  render(<Browser profile={profile} onProfileChange={() => {}} onLocked={() => {}} />);
  await screen.findByRole("alert");
  act(() => tabsHandler?.(oneTab));
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(true);
});

test("the bookmark button adds the page, and the start page lists and opens bookmarks", async () => {
  const saved = [{ url: "https://example.com/", title: "Example" }];
  mockedBrowser.restore.mockResolvedValue(oneTab);
  mockedBrowser.bookmarks.mockResolvedValue([]);
  mockedBrowser.addBookmark.mockResolvedValue(saved);
  render(<Browser profile={profile} onProfileChange={() => {}} onLocked={() => {}} />);
  // Until the tab list arrives there is no tab, and the button is disabled.
  await screen.findByRole("button", { name: "Example" });
  await userEvent.click(await screen.findByRole("button", { name: "Bookmark this page" }));
  expect(mockedBrowser.addBookmark).toHaveBeenCalledWith("https://example.com/", "Example");
  expect(await screen.findByRole("button", { name: "Remove bookmark" })).toBeInTheDocument();
  // A blank tab shows the bookmark on the start page.
  act(() => tabsHandler?.(blankTab));
  await userEvent.click(await screen.findByRole("button", { name: "Example, example.com" }));
  expect(mockedBrowser.navigate).toHaveBeenCalledWith(blankTab.active, "https://example.com/");
});
