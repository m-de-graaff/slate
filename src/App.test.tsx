import { act, render, screen } from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api } from "./api";
import { browserApi } from "./browser/api";

let lockedHandler: (() => void) | undefined;

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (event: string, handler: () => void) => {
    // The browser screen listens too, for what the app tells extensions.
    if (event === "session-locked") lockedHandler = handler;
    return () => {};
  }),
}));

vi.mock("./api", async () => {
  const actual = await vi.importActual<typeof import("./api")>("./api");
  return { ...actual, api: { sessionStatus: vi.fn(), getSettings: vi.fn(), listProfiles: vi.fn().mockResolvedValue([]) } };
});

vi.mock("./browser/api", () => ({
  browserApi: {
    tabs: vi.fn(),
    restore: vi.fn(),
    bookmarks: vi.fn(),
    open: vi.fn(),
    setBounds: vi.fn(),
    setPageVisible: vi.fn(),
    onTabsChanged: vi.fn(async () => () => {}),
    onFocusAddress: vi.fn(async () => () => {}),
  },
}));

vi.mock("./capture/api", () => ({
  captureApi: {
    jobs: vi.fn(async () => []),
    tools: vi.fn(async () => null),
    onJobsChanged: vi.fn(async () => () => {}),
  },
}));

const mocked = vi.mocked(api);
const mockedBrowser = vi.mocked(browserApi);
const profile = { id: "a".repeat(32), name: "Notes", ephemeral: false };

beforeEach(() => {
  vi.clearAllMocks();
  lockedHandler = undefined;
  mockedBrowser.tabs.mockResolvedValue({ tabs: [], active: null, sites_off: [], held: [] });
  mockedBrowser.restore.mockResolvedValue({ tabs: [], active: null, sites_off: [], held: [] });
  mockedBrowser.bookmarks.mockResolvedValue([]);
  mockedBrowser.open.mockResolvedValue(1);
  mockedBrowser.setBounds.mockResolvedValue();
  mockedBrowser.setPageVisible.mockResolvedValue();
});

test("shows the launch screen when no session is open", async () => {
  mocked.sessionStatus.mockResolvedValue(null);
  render(<App />);
  expect(await screen.findByRole("button", { name: "New profile" })).toBeInTheDocument();
  expect(screen.queryByRole("navigation", { name: "Tabs" })).not.toBeInTheDocument();
});

test("an open session shows the browser, and a backend lock returns to launch", async () => {
  mocked.sessionStatus.mockResolvedValue(profile);
  render(<App />);
  expect(await screen.findByRole("navigation", { name: "Tabs" })).toBeInTheDocument();
  expect(screen.getByLabelText("Address or search")).toBeInTheDocument();
  act(() => lockedHandler?.());
  expect(await screen.findByRole("button", { name: "New profile" })).toBeInTheDocument();
  expect(screen.queryByRole("navigation", { name: "Tabs" })).not.toBeInTheDocument();
});
