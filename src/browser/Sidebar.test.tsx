import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Sidebar from "./Sidebar";
import { browserApi, type TabInfo } from "./api";

vi.mock("./api", () => ({
  browserApi: { open: vi.fn(), close: vi.fn(), activate: vi.fn(), openHeld: vi.fn(), clearHeld: vi.fn() },
}));

const mocked = vi.mocked(browserApi);

function tab(id: number, title: string, extra: Partial<TabInfo> = {}): TabInfo {
  return {
    id,
    url: `https://example.com/${id}`,
    title,
    loading: false,
    can_go_back: false,
    can_go_forward: false,
    audible: false,
    site: "example.com",
    blocked: 0,
    http_warning: null,
    media: [],
    ...extra,
  };
}

function renderSidebar(collapsed = false) {
  const handlers = { onToggleCollapsed: vi.fn(), onSettings: vi.fn(), onLock: vi.fn() };
  render(
    <Sidebar
      tabs={[tab(1, "First"), tab(2, "Second", { audible: true })]}
      active={2}
      collapsed={collapsed}
      held={[]}
      {...handlers}
    />,
  );
  return handlers;
}

beforeEach(() => {
  vi.clearAllMocks();
});

test("lists tabs and marks the active one", () => {
  renderSidebar();
  const tabs = within(screen.getByRole("navigation", { name: "Tabs" }));
  expect(tabs.getByRole("button", { name: "First" })).not.toHaveAttribute("aria-current");
  expect(tabs.getByRole("button", { name: "Second, playing audio" })).toHaveAttribute("aria-current", "page");
});

test("clicking a tab activates it", async () => {
  renderSidebar();
  await userEvent.click(screen.getByRole("button", { name: "First" }));
  expect(mocked.activate).toHaveBeenCalledWith(1);
});

test("each tab has its own close button", async () => {
  renderSidebar();
  await userEvent.click(screen.getByRole("button", { name: "Close First" }));
  expect(mocked.close).toHaveBeenCalledWith(1);
  expect(mocked.activate).not.toHaveBeenCalled();
});

test("new tab, settings and lock", async () => {
  const handlers = renderSidebar();
  await userEvent.click(screen.getByRole("button", { name: "New tab" }));
  expect(mocked.open).toHaveBeenCalledWith();
  await userEvent.click(screen.getByRole("button", { name: "Settings" }));
  expect(handlers.onSettings).toHaveBeenCalledTimes(1);
  await userEvent.click(screen.getByRole("button", { name: "Lock" }));
  expect(handlers.onLock).toHaveBeenCalledTimes(1);
});

test("the collapse button says what it will do", async () => {
  const handlers = renderSidebar(false);
  await userEvent.click(screen.getByRole("button", { name: "Collapse sidebar" }));
  expect(handlers.onToggleCollapsed).toHaveBeenCalledTimes(1);
});

test("a collapsed sidebar still names every control", () => {
  renderSidebar(true);
  expect(screen.getByRole("button", { name: "Expand sidebar" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "First" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Lock" })).toBeInTheDocument();
});

test("held popups are hidden until asked for, then can be opened or cleared", async () => {
  render(
    <Sidebar
      tabs={[]}
      active={null}
      collapsed={false}
      held={["https://a.example/", "https://b.example/x"]}
      onToggleCollapsed={() => {}}
      onSettings={() => {}}
      onLock={() => {}}
    />,
  );
  const toggle = screen.getByRole("button", { name: "2 popups held" });
  expect(toggle).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("button", { name: "Open https://a.example/" })).not.toBeInTheDocument();
  await userEvent.click(toggle);
  expect(toggle).toHaveAttribute("aria-expanded", "true");
  await userEvent.click(screen.getByRole("button", { name: "Open https://b.example/x" }));
  expect(browserApi.openHeld).toHaveBeenCalledWith("https://b.example/x");
  await userEvent.click(screen.getByRole("button", { name: "Clear held popups" }));
  expect(browserApi.clearHeld).toHaveBeenCalled();
});

test("no popup control when nothing is held; one popup is singular", () => {
  const props = {
    tabs: [],
    active: null,
    collapsed: false,
    onToggleCollapsed: () => {},
    onSettings: () => {},
    onLock: () => {},
  };
  const { rerender } = render(<Sidebar {...props} held={[]} />);
  expect(screen.queryByRole("button", { name: /popups? held/ })).not.toBeInTheDocument();
  rerender(<Sidebar {...props} held={["https://a.example/"]} />);
  expect(screen.getByRole("button", { name: "1 popup held" })).toBeInTheDocument();
});

test("a collapsed sidebar expands to show held popups", async () => {
  const onToggleCollapsed = vi.fn();
  render(
    <Sidebar
      tabs={[]}
      active={null}
      collapsed={true}
      held={["https://a.example/"]}
      onToggleCollapsed={onToggleCollapsed}
      onSettings={() => {}}
      onLock={() => {}}
    />,
  );
  await userEvent.click(screen.getByRole("button", { name: "1 popup held" }));
  expect(onToggleCollapsed).toHaveBeenCalled();
});

test("the open section is marked as current", () => {
  const props = { tabs: [], active: null, collapsed: false, held: [], onToggleCollapsed: () => {}, onSettings: () => {}, onLock: () => {} };
  const { rerender } = render(<Sidebar {...props} onLibrary={() => {}} onHistory={() => {}} section="history" />);
  expect(screen.getByRole("button", { name: "History" })).toHaveAttribute("aria-current", "page");
  expect(screen.getByRole("button", { name: "Library" })).not.toHaveAttribute("aria-current");
  rerender(<Sidebar {...props} onLibrary={() => {}} onHistory={() => {}} section={null} />);
  expect(screen.getByRole("button", { name: "History" })).not.toHaveAttribute("aria-current");
  expect(screen.getByRole("button", { name: "Settings" })).not.toHaveAttribute("aria-current");
});

test("extensions with a view of their own sit at the bottom, above where they are managed", async () => {
  const user = userEvent.setup();
  const onExtension = vi.fn();
  const onExtensions = vi.fn();
  render(
    <Sidebar
      tabs={[]}
      active={null}
      collapsed={false}
      held={[]}
      onToggleCollapsed={() => {}}
      onSettings={() => {}}
      onLock={() => {}}
      section="ext:notes"
      extensions={[{ manifest: 1, id: "notes", name: "Notes", version: "1", description: "", permissions: [], needs: [], provides: [], entries: {} }]}
      onExtension={onExtension}
      onExtensions={onExtensions}
    />,
  );
  const area = screen.getByRole("navigation", { name: "Extensions" });
  const notes = within(area).getByRole("button", { name: "Notes" });
  expect(notes).toHaveAttribute("aria-current", "page");
  await user.click(notes);
  expect(onExtension).toHaveBeenCalledWith("notes");
  await user.click(within(area).getByRole("button", { name: "Extensions" }));
  expect(onExtensions).toHaveBeenCalled();
});
