import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import HapticsSettings from "./HapticsSettings";
import { hapticsApi, type HapticStatus } from "./api";

vi.mock("./api", () => ({
  hapticsApi: {
    status: vi.fn(),
    connect: vi.fn(),
    disconnect: vi.fn(),
    scan: vi.fn(),
    setPrefs: vi.fn(),
    test: vi.fn(),
    folderCount: vi.fn(),
    onlineStatus: vi.fn(),
  },
}));
vi.mock("../browser/api", () => ({ browserApi: { open: vi.fn() } }));

const api = vi.mocked(hapticsApi);
const prefs = { address: "ws://127.0.0.1:12345", offset_ms: 0, low: 0, high: 100, folder: "", mark_pages: false, online: false };
const off: HapticStatus = { connected: false, server: "", devices: [], error: null };

beforeEach(() => {
  vi.clearAllMocks();
  api.status.mockResolvedValue({ status: off, prefs });
  api.test.mockResolvedValue();
  api.onlineStatus.mockResolvedValue({ on: false, eroscripts: false, note: null });
});

test("a failed connection says why", async () => {
  api.connect.mockResolvedValue({ ...off, error: "Intiface is not running at that address." });
  render(<HapticsSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Connect" }));
  expect(api.connect).toHaveBeenCalledWith("ws://127.0.0.1:12345");
  expect(await screen.findByRole("alert")).toHaveTextContent("Intiface is not running at that address.");
});

test("once connected, devices are listed with what they do and can be tested", async () => {
  api.connect.mockResolvedValue({
    connected: true,
    server: "Intiface Server",
    error: null,
    devices: [
      { index: 0, name: "The Handy", linear: 1, scalars: [] },
      { index: 1, name: "Sam Neo", linear: 0, scalars: ["Vibrate", "Constrict"] },
    ],
  });
  render(<HapticsSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Connect" }));
  expect(await screen.findByText("Connected to Intiface Server")).toBeInTheDocument();
  expect(screen.getByText("Strokes")).toBeInTheDocument();
  expect(screen.getByText("vibrate, constrict")).toBeInTheDocument();
  await userEvent.click(screen.getAllByRole("button", { name: "Test" })[1]);
  expect(api.test).toHaveBeenCalledWith(1);
});

test("a folder of scripts is saved and says how many it holds", async () => {
  api.setPrefs.mockImplementation(async (next) => next);
  api.folderCount.mockResolvedValue(12);
  render(<HapticsSettings />);
  await userEvent.type(await screen.findByLabelText("Folder"), "D:\Scripts");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(api.setPrefs).toHaveBeenCalledWith({ ...prefs, folder: "D:\Scripts" });
  expect(await screen.findByText("12 scripts found.")).toBeInTheDocument();
});

test("looking online is off until switched on, and then pages can be marked without a folder", async () => {
  api.setPrefs.mockImplementation(async (next) => next);
  render(<HapticsSettings />);
  const online = await screen.findByRole("checkbox", { name: "Look for scripts online" });
  const mark = screen.getByRole("checkbox", { name: "Mark videos on web pages that have a script" });
  expect(online).not.toBeChecked();
  expect(mark).toBeDisabled();
  await userEvent.click(online);
  expect(api.setPrefs).toHaveBeenCalledWith({ ...prefs, online: true });
  expect(online).toBeChecked();
  expect(mark).toBeEnabled();
});

test("settings say whether EroScripts is searched, and offer its sign-in", async () => {
  const { browserApi } = await import("../browser/api");
  render(<HapticsSettings />);
  expect(await screen.findByText("EroScripts: not signed in", { exact: false })).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Sign in in a tab" }));
  expect(browserApi.open).toHaveBeenCalledWith("https://discuss.eroscripts.com/login");
});
