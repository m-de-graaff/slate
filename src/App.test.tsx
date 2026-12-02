import { act, render, screen } from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api } from "./api";

let lockedHandler: (() => void) | undefined;

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (_event: string, handler: () => void) => {
    lockedHandler = handler;
    return () => {};
  }),
}));

vi.mock("./api", async () => {
  const actual = await vi.importActual<typeof import("./api")>("./api");
  return {
    ...actual,
    api: {
      sessionStatus: vi.fn(),
      getSettings: vi.fn(),
    },
  };
});

const mocked = vi.mocked(api);
const profile = { id: "a".repeat(32), name: "Notes", ephemeral: false };

beforeEach(() => {
  vi.clearAllMocks();
  lockedHandler = undefined;
  mocked.getSettings.mockResolvedValue({
    panic_hotkey: "Ctrl+Shift+F12",
    idle_lock_secs: 300,
    lock_on_minimize: true,
    lock_on_os_lock: true,
  });
});

test("shows the launch screen when no session is open", async () => {
  mocked.sessionStatus.mockResolvedValue(null);
  render(<App />);
  expect(await screen.findByLabelText("Passcode")).toBeInTheDocument();
});

test("resumes an open session, then returns to launch when the backend locks", async () => {
  mocked.sessionStatus.mockResolvedValue(profile);
  render(<App />);
  expect(await screen.findByRole("heading", { name: "Notes" })).toBeInTheDocument();
  act(() => lockedHandler?.());
  expect(await screen.findByLabelText("Passcode")).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Notes" })).not.toBeInTheDocument();
});
