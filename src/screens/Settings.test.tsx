import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, test, vi } from "vitest";
import Settings from "./Settings";

vi.mock("../api", async () => {
  const actual = await vi.importActual<typeof import("../api")>("../api");
  const settings = { panic_hotkey: "Ctrl+Shift+F12", idle_lock_secs: 300, lock_on_minimize: true, lock_on_os_lock: true, dns: "cloudflare", search: "brave" };
  return { ...actual, api: { getSettings: vi.fn().mockResolvedValue(settings), setSearchEngine: vi.fn() } };
});

vi.mock("../browser/api", () => ({
  browserApi: {
    historyStatus: vi.fn().mockResolvedValue({ enabled: true, count: 3 }),
    blockingStatus: vi.fn().mockResolvedValue({ ready: true, fetched_at: null }),
    networkStatus: vi.fn().mockResolvedValue({ dns: "cloudflare", refused_service: 0, refused_filter: 0 }),
  },
}));

vi.mock("../sync/api", async () => {
  const actual = await vi.importActual<typeof import("../sync/api")>("../sync/api");
  return {
    ...actual,
    syncApi: {
      status: vi.fn().mockResolvedValue({ on: false, address: null, qr: null, pairing_left: null, devices: [] }),
      onDevicesChanged: vi.fn().mockResolvedValue(() => {}),
    },
  };
});

const profile = { id: "a".repeat(32), name: "Quiet Harbor", ephemeral: false };

function renderSettings(onBack = vi.fn()) {
  render(<Settings profile={profile} onProfileChange={() => {}} onLocked={() => {}} tools={null} onBack={onBack} />);
  return onBack;
}

test("opens on the profile page, titled with the profile's name", () => {
  renderSettings();
  expect(screen.getByRole("heading", { level: 1, name: "Quiet Harbor" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Profile" })).toHaveAttribute("aria-current", "page");
  expect(screen.getByRole("heading", { name: "Passcode" })).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Search" })).not.toBeInTheDocument();
});

test("the menu shows one page at a time", async () => {
  const user = userEvent.setup();
  renderSettings();
  await user.click(screen.getByRole("button", { name: "Browsing" }));
  expect(screen.getByRole("heading", { level: 1, name: "Browsing" })).toBeInTheDocument();
  expect(await screen.findByRole("heading", { name: "Search" })).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Network" })).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Passcode" })).not.toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Devices" }));
  expect(await screen.findByRole("heading", { name: "Phone" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Devices" })).toHaveAttribute("aria-current", "page");
});

test("back returns to browsing", async () => {
  const user = userEvent.setup();
  const onBack = renderSettings();
  await user.click(screen.getByRole("button", { name: "Back to browsing" }));
  expect(onBack).toHaveBeenCalled();
});
