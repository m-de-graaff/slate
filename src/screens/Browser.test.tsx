import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Browser from "./Browser";
import { api } from "../api";
import { browserApi, type TabsSnapshot } from "../browser/api";
import { extensionsApi, type Installed } from "../extensions/api";
import { extensionHost } from "../extensions/host";
import { scriptsApi, type PageMarks } from "../scripts/api";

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

vi.mock("../extensions/api", async () => {
  const actual = await vi.importActual<typeof import("../extensions/api")>("../extensions/api");
  return { ...actual, extensionsApi: { list: vi.fn(), call: vi.fn(), playerClock: vi.fn() } };
});

// The library and its player have their own tests; here only that Settings can take their place.
vi.mock("../library/Library", () => ({
  default: ({ onPlay }: { onPlay: (queue: number[], index: number) => void }) => (
    <button type="button" onClick={() => onPlay([1], 0)}>
      Play the first video
    </button>
  ),
}));
vi.mock("../library/Player", () => ({ default: () => <div role="region" aria-label="Player" /> }));

// The marks bar has its own tests; here only its place matters, and when its button shows.
vi.mock("../scripts/MarksBar", () => ({ default: () => <div role="region" aria-label="Marks bar" /> }));
vi.mock("../scripts/api", () => ({ scriptsApi: { pageMarks: vi.fn() } }));

vi.mock("../api", async () => {
  const actual = await vi.importActual<typeof import("../api")>("../api");
  return { ...actual, api: { lock: vi.fn(), getSettings: vi.fn(), setSearchEngine: vi.fn() } };
});

const mockedBrowser = vi.mocked(browserApi);
const mockedApi = vi.mocked(api);
const mockedExtensions = vi.mocked(extensionsApi);

// The window the host knows an extension's background page by. Asked of the host, not of the
// frame on screen: jsdom may give a frame another window once it has "loaded" its page.
const attach = vi.spyOn(extensionHost, "attach");
function backgroundOf(id: string) {
  const call = [...attach.mock.calls].reverse().find(([, manifest, background]) => manifest.id === id && background);
  if (!call) throw new Error(`${id} has no background page`);
  return call[0];
}

function withBar(id: string, name: string): Installed {
  return {
    manifest: {
      manifest: 1,
      id,
      name,
      version: "1",
      description: "",
      permissions: [],
      needs: [],
      provides: [],
      entries: {
        background: { file: "background.html", on: "desktop" },
        bar: { file: "bar.html", on: "desktop" },
        settings: { file: "settings.html", on: "desktop" },
      },
    },
    enabled: true,
    source: "file",
    sha256: id.padEnd(64, "0"),
    installed_at: 1,
  };
}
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

const marksOff: PageMarks = { marked: 0, only_marked: false, links: 0, checked: 0, pending: 0, marking: false, online: false };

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
  mockedExtensions.list.mockResolvedValue([]);
  vi.mocked(scriptsApi.pageMarks).mockResolvedValue(marksOff);
  extensionHost.setBar(null);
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

test("an extension's toolbar button opens its bar under the toolbar, and closes it again", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  mockedExtensions.list.mockResolvedValue([withBar("sync", "Sync"), { ...withBar("off", "Off"), enabled: false }]);
  renderBrowser();
  const button = await screen.findByRole("button", { name: "Sync" });
  expect(screen.queryByRole("button", { name: "Off" })).toBeNull();
  expect(screen.queryByTitle("Sync bar")).toBeNull();

  await userEvent.click(button);
  const bar = screen.getByTitle("Sync bar");
  expect(bar).toHaveAttribute("src", "http://ext.localhost/sync/bar.html");
  expect(bar).toHaveAttribute("sandbox", "allow-scripts");
  expect(button).toHaveAttribute("aria-expanded", "true");
  // Above the page area, so the native tab laid over that area moves down with it.
  const page = document.querySelector(".page-area")!;
  expect(bar.compareDocumentPosition(page) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(page.contains(bar)).toBe(false);

  await userEvent.click(button);
  expect(screen.queryByTitle("Sync bar")).toBeNull();
  expect(button).toHaveAttribute("aria-expanded", "false");
});

test("the marks button is there only while marks are on, and says how many videos on the page have a script", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Bookmark this page" });
  await waitFor(() => expect(scriptsApi.pageMarks).toHaveBeenCalledWith(1));
  expect(screen.queryByRole("button", { name: /^Videos with scripts/ })).toBeNull();
  cleanup();

  vi.mocked(scriptsApi.pageMarks).mockResolvedValue({ ...marksOff, marking: true, links: 24, marked: 3 });
  renderBrowser();
  const button = await screen.findByRole("button", { name: "Videos with scripts, 3 on this page" });
  expect(button).toHaveTextContent("3");
  expect(screen.queryByRole("region", { name: "Marks bar" })).toBeNull();
  await userEvent.click(button);
  expect(screen.getByRole("region", { name: "Marks bar" })).toBeInTheDocument();
  expect(button).toHaveAttribute("aria-expanded", "true");
  await userEvent.click(button);
  expect(screen.queryByRole("region", { name: "Marks bar" })).toBeNull();
});

test("one bar shows at a time: another extension's, or the marks bar, takes its place", async () => {
  vi.mocked(scriptsApi.pageMarks).mockResolvedValue({ ...marksOff, marking: true });
  mockedBrowser.restore.mockResolvedValue(oneTab);
  mockedExtensions.list.mockResolvedValue([withBar("sync", "Sync"), withBar("notes", "Notes")]);
  renderBrowser();
  await userEvent.click(await screen.findByRole("button", { name: "Sync" }));
  expect(screen.getByTitle("Sync bar")).toBeInTheDocument();

  await userEvent.click(screen.getByRole("button", { name: "Notes" }));
  expect(screen.queryByTitle("Sync bar")).toBeNull();
  expect(screen.getByTitle("Notes bar")).toBeInTheDocument();

  await userEvent.click(await screen.findByRole("button", { name: "Videos with scripts" }));
  expect(screen.getByRole("region", { name: "Marks bar" })).toBeInTheDocument();
  expect(screen.queryByTitle("Notes bar")).toBeNull();

  await userEvent.click(screen.getByRole("button", { name: "Sync" }));
  expect(screen.getByTitle("Sync bar")).toBeInTheDocument();
  expect(screen.queryByRole("region", { name: "Marks bar" })).toBeNull();
});

test("an extension's page lights its button, marks it with a dot and opens its own bar", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  mockedExtensions.list.mockResolvedValue([withBar("sync", "Sync")]);
  renderBrowser();
  const button = await screen.findByRole("button", { name: "Sync" });
  const background = backgroundOf("sync");
  const say = (call: number, method: string, args: unknown) =>
    act(async () => extensionHost.handle({ source: background, data: { slate: 1, call, method, args } }));

  await say(1, "ui.button", { active: true, dot: true, title: "Following" });
  expect(button).toHaveClass("on");
  expect(button).toHaveAttribute("title", "Following");
  expect(button.querySelector(".dot")).not.toBeNull();

  await say(2, "ui.bar", { open: true });
  expect(screen.getByTitle("Sync bar")).toBeInTheDocument();
  await say(3, "ui.bar", { open: false });
  expect(screen.queryByTitle("Sync bar")).toBeNull();
});

test("a bar is gone with its extension, and only shows over the page", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  mockedExtensions.list.mockResolvedValue([withBar("sync", "Sync")]);
  renderBrowser();
  await userEvent.click(await screen.findByRole("button", { name: "Sync" }));
  expect(screen.getByTitle("Sync bar")).toBeInTheDocument();

  await userEvent.click(screen.getByRole("button", { name: "Settings" }));
  expect(screen.queryByTitle("Sync bar")).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Example" }));
  expect(screen.getByTitle("Sync bar")).toBeInTheDocument();
});

test("an extension's page opens Settings at its own settings, from the page and from the player", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  mockedExtensions.list.mockResolvedValue([withBar("notes", "Notes"), withBar("sync", "Sync")]);
  renderBrowser();
  await screen.findByRole("button", { name: "Sync" });
  const background = backgroundOf("sync");
  const openSettings = (call: number) =>
    act(async () => extensionHost.handle({ source: background, data: { slate: 1, call, method: "ui.settings", args: {} } }));

  await openSettings(1);
  expect(screen.getByRole("heading", { name: "Extensions", level: 2 })).toBeInTheDocument();
  expect(await screen.findByTitle("Sync")).toHaveAttribute("src", "http://ext.localhost/sync/settings.html");
  expect(screen.queryByTitle("Notes")).toBeNull();
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(false);

  // Somewhere else in Settings by now: asked again, it is the extension's settings again.
  await userEvent.click(screen.getByRole("button", { name: "About" }));
  expect(screen.queryByTitle("Sync")).toBeNull();
  await openSettings(2);
  expect(await screen.findByTitle("Sync")).toBeInTheDocument();

  await userEvent.click(screen.getByRole("button", { name: "Library" }));
  await userEvent.click(screen.getByRole("button", { name: "Play the first video" }));
  expect(screen.getByRole("region", { name: "Player" })).toBeInTheDocument();
  await openSettings(3);
  expect(screen.queryByRole("region", { name: "Player" })).toBeNull();
  expect(await screen.findByTitle("Sync")).toBeInTheDocument();
});

test("opening Extensions from the sidebar afterwards does not open the settings an extension asked for earlier", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  mockedExtensions.list.mockResolvedValue([withBar("sync", "Sync")]);
  renderBrowser();
  await screen.findByRole("button", { name: "Sync" });
  const background = backgroundOf("sync");
  await act(async () => extensionHost.handle({ source: background, data: { slate: 1, call: 1, method: "ui.settings", args: {} } }));
  expect(await screen.findByTitle("Sync")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Example" }));
  await userEvent.click(screen.getByRole("button", { name: "Extensions" }));
  expect(await screen.findByRole("heading", { name: "Extensions", level: 2 })).toBeInTheDocument();
  expect(screen.queryByTitle("Sync")).toBeNull();
});
