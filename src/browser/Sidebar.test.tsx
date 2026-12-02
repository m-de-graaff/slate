import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Sidebar from "./Sidebar";
import { browserApi, type TabInfo } from "./api";

vi.mock("./api", () => ({
  browserApi: { open: vi.fn(), close: vi.fn(), activate: vi.fn() },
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
