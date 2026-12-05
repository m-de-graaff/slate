import { useEffect, useRef, useState } from "react";
import { api, type ProfileInfo } from "../api";
import { browserApi, type Bookmark, type TabsSnapshot } from "../browser/api";
import Sidebar from "../browser/Sidebar";
import StartPage from "../browser/StartPage";
import Toolbar from "../browser/Toolbar";
import ViewHeader from "../browser/ViewHeader";
import { captureApi, type JobInfo, type ToolsStatus } from "../capture/api";
import Downloads from "../capture/Downloads";
import Library from "../library/Library";
import History from "../browser/History";
import Player from "../library/Player";
import Settings, { type SettingsPage } from "./Settings";
import { extensionsApi, type Installed } from "../extensions/api";
import ExtensionFrame from "../extensions/ExtensionFrame";
import ExtensionRuntime, { runsHere, useExtensionUi } from "../extensions/ExtensionRuntime";
import { extensionHost, onExtensionSettings, onExtensionTab } from "../extensions/host";
import { scriptsApi, type PageMarks } from "../scripts/api";
import MarksBar from "../scripts/MarksBar";

type Props = {
  profile: ProfileInfo;
  onProfileChange: (info: ProfileInfo) => void;
  onLocked: () => void;
};

type View = "page" | "settings" | "downloads" | "library" | "player" | "history" | `ext:${string}`;

const VIEW_TITLES: Record<string, string> = {
  settings: "Settings",
  downloads: "Downloads",
  library: "Library",
  player: "Library",
  history: "History",
};

export default function Browser({ profile, onProfileChange, onLocked }: Props) {
  const [snapshot, setSnapshot] = useState<TabsSnapshot>({ tabs: [], active: null, sites_off: [], held: [] });
  const [view, setView] = useState<View>("page");
  const [collapsed, setCollapsed] = useState(false);
  const [extensions, setExtensions] = useState<Installed[]>([]);
  const [settingsPage, setSettingsPage] = useState<SettingsPage>("profile");
  // An extension whose page asked for its settings; `n` tells one asking from the next.
  const [settingsExtension, setSettingsExtension] = useState<{ id: string; n: number } | null>(null);
  const [bookmarks, setBookmarks] = useState<Bookmark[]>([]);
  const [jobs, setJobs] = useState<JobInfo[]>([]);
  const [tools, setTools] = useState<ToolsStatus | null>(null);
  const [playing, setPlaying] = useState<{ queue: number[]; index: number }>({ queue: [], index: 0 });
  // A wish to put the cursor in the address bar: of tab `tab`, or of whichever tab is active.
  const [focusRequest, setFocusRequest] = useState<{ tab: number | null } | null>(null);
  const pageRef = useRef<HTMLDivElement>(null);
  const addressRef = useRef<HTMLInputElement>(null);
  const activeRef = useRef<number | null>(null);
  activeRef.current = snapshot.active;
  const viewRef = useRef<View>(view);
  viewRef.current = view;

  const activeTab = snapshot.tabs.find((tab) => tab.id === snapshot.active) ?? null;
  // The marks on a page, with the page they were read for: those of the page before are kept
  // until the new ones arrive, so the toolbar's button does not come and go between pages,
  // but its count and the bar only ever speak of the page in front.
  const [marksRead, setMarksRead] = useState<{ tab: number; url: string; marks: PageMarks } | null>(null);
  const [marksOpen, setMarksOpen] = useState(false);
  const activeId = activeTab?.id ?? null;
  const activeUrl = activeTab?.url ?? "";
  const marks = marksRead && marksRead.tab === activeId && marksRead.url === activeUrl ? marksRead.marks : null;
  // With marks off there is nothing to show, and no button for it.
  const marksOn = marksRead?.marks.marking ?? false;

  // The page in front is asked about every second: its links are marked as they are looked up.
  useEffect(() => {
    if (activeId === null || view !== "page") return;
    let cancelled = false;
    const check = () =>
      void scriptsApi
        .pageMarks(activeId)
        .then((next) => !cancelled && setMarksRead({ tab: activeId, url: activeUrl, marks: next }))
        .catch(() => {});
    check();
    const timer = window.setInterval(check, 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [activeId, activeUrl, view]);
  const bookmarked = activeTab !== null && bookmarks.some((bookmark) => bookmark.url === activeTab.url);

  async function toggleBookmark() {
    if (!activeTab || activeTab.url === "") return;
    setBookmarks(
      bookmarked
        ? await browserApi.removeBookmark(activeTab.url)
        : await browserApi.addBookmark(activeTab.url, activeTab.title),
    );
  }

  const httpWarning = view === "page" ? (activeTab?.http_warning ?? null) : null;
  const warningHost = (() => {
    try {
      return httpWarning ? new URL(httpWarning).host : "";
    } catch {
      return httpWarning ?? "";
    }
  })();

  /** Opens an app section, or goes back to the page if it is already open. */
  function toggle(section: "settings" | "downloads" | "library" | "history" | `ext:${string}`) {
    if (section === "settings") setSettingsPage("profile");
    setSettingsExtension(null);
    setView((current) => (current === section || (section === "library" && current === "player") ? "page" : section));
  }

  /** Opens Settings where extensions are managed, or goes back to the page from there. */
  function toggleExtensions() {
    setView((current) => (current === "settings" && settingsPage === "extensions" ? "page" : "settings"));
    setSettingsPage("extensions");
    setSettingsExtension(null);
  }

  // The profile's extensions: their background pages run for as long as this screen is up.
  useEffect(() => {
    let cancelled = false;
    void extensionsApi
      .list()
      .then((all) => !cancelled && setExtensions(all))
      .catch(() => {});
    const stop = onExtensionTab(() => setView("page"));
    // From its bar or its strip in the player: Settings takes the place of whatever is showing,
    // the player too, since Settings cannot be shown over it.
    const stopSettings = onExtensionSettings((id) => {
      setSettingsPage("extensions");
      setSettingsExtension((asked) => ({ id, n: (asked?.n ?? 0) + 1 }));
      setView("settings");
    });
    return () => {
      cancelled = true;
      stop();
      stopSettings();
    };
  }, []);

  const shownExtension = view.startsWith("ext:") ? (extensions.find((e) => `ext:${e.manifest.id}` === view && runsHere(e, "view")) ?? null) : null;
  // An extension that was removed or switched off while its view was open.
  useEffect(() => {
    if (view.startsWith("ext:") && shownExtension === null) setView("page");
  }, [view, shownExtension]);

  // Extensions with a bar: a toolbar button each, and under the toolbar the bar of the one
  // that is open. The bar sits where the marks bar does, above the page area, so the
  // page area shrinks and the native tab laid over it moves down by the bar's height.
  const extensionUi = useExtensionUi();
  const withBar = extensions.filter((e) => runsHere(e, "bar"));
  const barExtension = withBar.find((e) => e.manifest.id === extensionUi.bar) ?? null;
  // One bar at a time: an extension's takes the place of the marks bar. The other way
  // round is where the marks bar is opened.
  useEffect(() => {
    if (extensionUi.bar !== null) setMarksOpen(false);
  }, [extensionUi.bar]);
  // An extension that was removed or switched off while its bar was open, or a bar left open
  // by the session before this one.
  const barGone = extensionUi.bar !== null && barExtension === null;
  useEffect(() => {
    if (barGone) extensionHost.setBar(null);
  }, [barGone]);

  function focusAddress(tab: number | null = null) {
    setView("page");
    setFocusRequest({ tab });
  }

  // The toolbar is rebuilt whenever the active tab changes, so focusing has to wait until the
  // toolbar of the wanted tab is the one on screen. Running after render guarantees that,
  // whichever of the request and the new tab list arrives first.
  useEffect(() => {
    if (!focusRequest) return;
    const { tab } = focusRequest;
    if (tab !== null && tab !== snapshot.active) {
      // Not showing yet. If it is already in the list, something else was activated instead.
      if (snapshot.tabs.some((candidate) => candidate.id === tab)) setFocusRequest(null);
      return;
    }
    addressRef.current?.focus();
    addressRef.current?.select();
    setFocusRequest(null);
  }, [focusRequest, snapshot]);

  // Put back the profile's tabs (or get a first blank one), and follow backend events.
  useEffect(() => {
    let cancelled = false;
    void browserApi.restore().then((current) => {
      if (!cancelled) setSnapshot(current);
    });
    const stopTabs = browserApi.onTabsChanged((next) => {
      if (!cancelled) setSnapshot(next);
    });
    const stopFocus = browserApi.onFocusAddress(() => {
      if (!cancelled) focusAddress();
    });
    return () => {
      cancelled = true;
      void stopTabs.then((stop) => stop());
      void stopFocus.then((stop) => stop());
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    void browserApi.bookmarks().then((all) => {
      if (!cancelled) setBookmarks(all);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  // Downloads, and the tools they need: looked for again whenever a view that shows them opens.
  useEffect(() => {
    let cancelled = false;
    void captureApi.jobs().then((all) => {
      if (!cancelled && all) setJobs(all);
    });
    const stop = captureApi.onJobsChanged((all) => {
      if (!cancelled) setJobs(all);
    });
    return () => {
      cancelled = true;
      void stop.then((unlisten) => unlisten());
    };
  }, []);

  useEffect(() => {
    if (view === "page") return;
    let cancelled = false;
    void captureApi.tools().then((found) => {
      if (!cancelled && found) setTools(found);
    });
    return () => {
      cancelled = true;
    };
  }, [view]);

  const downloading = jobs.filter((job) => job.state === "queued" || job.state === "running").length;

  // Tell the backend where the page area is; the native tab is laid exactly over it.
  useEffect(() => {
    const element = pageRef.current;
    if (!element) return;
    const report = () => {
      const rect = element.getBoundingClientRect();
      void browserApi.setBounds({ x: rect.left, y: rect.top, width: rect.width, height: rect.height });
    };
    report();
    const observer = new ResizeObserver(report);
    observer.observe(element);
    window.addEventListener("resize", report);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", report);
    };
  }, []);

  // The native tab covers the page area, so it must be hidden while the app's UI needs it.
  const pageVisible = view === "page" && httpWarning === null;
  useEffect(() => {
    void browserApi.setPageVisible(pageVisible);
  }, [pageVisible]);

  // The same shortcuts a page handles (see policy::shortcut), for when focus is in the app UI.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      // Esc leaves a section of the app: the player for the library, anything else for the page.
      if (event.key === "Escape" && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.defaultPrevented) {
        const current = viewRef.current;
        const target = event.target as HTMLElement | null;
        const typing = target?.closest("input, textarea, select, [contenteditable='true']") ?? null;
        if (current !== "page" && !typing && !document.fullscreenElement) {
          event.preventDefault();
          setView(current === "player" ? "library" : "page");
        }
        return;
      }
      if (!event.ctrlKey || event.altKey) return;
      const key = event.key.toLowerCase();
      if (key === "t" && !event.shiftKey) {
        event.preventDefault();
        void browserApi.open().then((id) => focusAddress(id));
      } else if (key === "w" && !event.shiftKey) {
        event.preventDefault();
        if (activeRef.current !== null) void browserApi.close(activeRef.current);
      } else if (key === "l" && !event.shiftKey) {
        event.preventDefault();
        focusAddress();
      } else if (key === "tab") {
        event.preventDefault();
        void browserApi.cycle(!event.shiftKey);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  async function lock() {
    await api.lock();
    onLocked();
  }

  return (
    <div className={collapsed ? "browser collapsed" : "browser"}>
      <Sidebar
        tabs={snapshot.tabs}
        active={snapshot.active}
        collapsed={collapsed}
        held={snapshot.held}
        profileName={profile.name}
        ephemeral={profile.ephemeral}
        onToggleCollapsed={() => setCollapsed((value) => !value)}
        onSettings={() => toggle("settings")}
        onLock={() => void lock()}
        downloading={downloading}
        onDownloads={() => toggle("downloads")}
        onLibrary={() => toggle("library")}
        onHistory={() => toggle("history")}
        onBrowse={() => setView("page")}
        section={view === "page" ? null : view === "player" ? "library" : view === "settings" && settingsPage === "extensions" ? "extensions" : view}
        extensions={extensions.filter((e) => runsHere(e, "view")).map((e) => e.manifest)}
        onExtension={(id) => toggle(`ext:${id}`)}
        onExtensions={toggleExtensions}
      />
      <ExtensionRuntime extensions={extensions} />
      <div className="browser-main">
        {view !== "page" ? (
          <ViewHeader
            title={shownExtension?.manifest.name ?? VIEW_TITLES[view] ?? ""}
            tabTitle={activeTab?.title || activeTab?.site || ""}
            onBack={() => setView("page")}
          />
        ) : (
        <Toolbar
          key={activeTab?.id ?? "none"}
          tab={activeTab}
          addressRef={addressRef}
          sitesOff={snapshot.sites_off}
          bookmarked={bookmarked}
          onToggleBookmark={() => void toggleBookmark()}
          onSave={() => toggle("downloads")}
          onBrowse={() => setView("page")}
          onMarks={
            marksOn
              ? () => {
                  setView("page");
                  setMarksOpen((open) => view !== "page" || !open);
                  extensionHost.setBar(null);
                }
              : undefined
          }
          marksOpen={marksOpen && marksOn && view === "page"}
          marked={marks?.marked ?? 0}
          extensions={withBar.map(({ manifest }) => ({
            manifest,
            active: extensionUi.buttons[manifest.id]?.active ?? false,
            dot: extensionUi.buttons[manifest.id]?.dot ?? false,
            title: extensionUi.buttons[manifest.id]?.title ?? "",
            open: barExtension?.manifest.id === manifest.id,
          }))}
          onExtension={(id) => extensionHost.setBar(extensionUi.bar === id ? null : id)}
        />
        )}
        {barExtension && view === "page" && <ExtensionFrame key={barExtension.manifest.id} extension={barExtension} entry="bar" fit />}
        {marksOpen && marksOn && view === "page" && activeId !== null && (
          <MarksBar
            tab={activeId}
            page={activeUrl}
            marks={marks}
            onChange={(next) => setMarksRead({ tab: activeId, url: activeUrl, marks: next })}
            onSettings={() => {
              setSettingsPage("scripts");
              setSettingsExtension(null);
              setView("settings");
            }}
            onClose={() => setMarksOpen(false)}
          />
        )}
        <div className="page-area" ref={pageRef}>
          {view === "settings" && (
            <Settings
              // Asked for by an extension, Settings starts over at that extension, wherever in
              // Settings the user had gone.
              key={`${settingsPage}:${settingsExtension?.n ?? 0}`}
              profile={profile}
              onProfileChange={onProfileChange}
              onLocked={onLocked}
              tools={tools}
              initial={settingsPage}
              onExtensionsChange={setExtensions}
              showExtension={settingsExtension}
            />
          )}
          {shownExtension && <ExtensionFrame extension={shownExtension} entry="view" />}
          {view === "history" && (
            <History
              onOpen={(url) => {
                setView("page");
                void browserApi.open(url);
              }}
            />
          )}
          {view === "library" && (
            <Library
              onPlay={(queue, index) => {
                setPlaying({ queue, index });
                setView("player");
              }}
            />
          )}
          {view === "player" && (
            <Player
              queue={playing.queue}
              index={playing.index}
              onIndex={(index) => setPlaying((current) => ({ ...current, index }))}
              extensions={extensions}
              onClose={() => setView("library")}
              onOpenPage={(url) => {
                setView("page");
                void browserApi.open(url);
              }}
            />
          )}
          {view === "downloads" && (
            <div className="settings-view">
              <Downloads tab={activeTab} jobs={jobs} tools={tools} />
            </div>
          )}
          {httpWarning !== null && activeTab && (
            <section className="http-warning" role="alert">
              <h2>No secure connection</h2>
              <p>
                {warningHost} could not be loaded over HTTPS. Over plain HTTP, anyone on the network
                between you and the site can see and change what is sent.
              </p>
              <div className="row">
                <button type="button" onClick={() => void browserApi.dismissHttpWarning(activeTab.id)}>
                  Cancel
                </button>
                <button type="button" className="danger" onClick={() => void browserApi.allowHttp(activeTab.id)}>
                  Continue with HTTP
                </button>
              </div>
            </section>
          )}
          {view === "page" && activeTab && activeTab.url === "" && (
            <StartPage
              bookmarks={bookmarks}
              onOpen={(url) => void browserApi.navigate(activeTab.id, url)}
              onRemove={(url) => void browserApi.removeBookmark(url).then(setBookmarks)}
            />
          )}
        </div>
      </div>
    </div>
  );
}
