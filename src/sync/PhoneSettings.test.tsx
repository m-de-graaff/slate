import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import PhoneSettings from "./PhoneSettings";
import { lastSeenText, syncApi, type SharingStatus } from "./api";

vi.mock("./api", async () => {
  const actual = await vi.importActual<typeof import("./api")>("./api");
  return {
    ...actual,
    syncApi: {
      status: vi.fn(),
      start: vi.fn(),
      stop: vi.fn(),
      pair: vi.fn(),
      removeDevice: vi.fn(),
      onDevicesChanged: vi.fn(async () => () => {}),
    },
  };
});

const mocked = vi.mocked(syncApi);

const off: SharingStatus = { on: false, address: null, qr: null, pairing_left: null, devices: [] };
const on: SharingStatus = { ...off, on: true, address: "192.168.1.20:51234" };
const pixel = { id: "ab".repeat(16), name: "Pixel 8", added_at: 1, last_seen: null };

beforeEach(() => {
  vi.clearAllMocks();
  mocked.onDevicesChanged.mockResolvedValue(() => {});
});

afterEach(() => {
  vi.useRealTimers();
});

test("switching phone access on shows the address and lets a phone pair", async () => {
  mocked.status.mockResolvedValue(off);
  mocked.start.mockResolvedValue(on);
  mocked.pair.mockResolvedValue({ ...on, qr: "<svg data-testid='qr'></svg>", pairing_left: 120 });
  const user = userEvent.setup();
  render(<PhoneSettings ephemeral={false} />);

  await user.click(await screen.findByRole("checkbox", { name: /paired phones on this network/ }));
  expect(mocked.start).toHaveBeenCalled();
  expect(await screen.findByText("192.168.1.20:51234")).toBeInTheDocument();

  await user.click(screen.getByRole("button", { name: "Pair a phone" }));
  expect(await screen.findByRole("img", { name: "Pairing code" })).toBeInTheDocument();
  expect(screen.getByText(/for 120 more seconds/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Pair a phone" })).not.toBeInTheDocument();
});

test("the pairing code counts down and is dropped when it runs out", async () => {
  vi.useFakeTimers();
  mocked.status.mockResolvedValueOnce({ ...on, qr: "<svg></svg>", pairing_left: 2 }).mockResolvedValue(on);
  render(<PhoneSettings ephemeral={false} />);
  await act(async () => {});
  expect(screen.getByText(/for 2 more seconds/)).toBeInTheDocument();
  await act(async () => vi.advanceTimersByTime(1000));
  expect(screen.getByText(/for 1 more second\./)).toBeInTheDocument();
  await act(async () => vi.advanceTimersByTime(1000));
  expect(screen.queryByRole("img", { name: "Pairing code" })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Pair a phone" })).toBeInTheDocument();
});

test("paired phones are listed and can be removed", async () => {
  mocked.status.mockResolvedValue({ ...off, devices: [pixel] });
  mocked.removeDevice.mockResolvedValue(off);
  const user = userEvent.setup();
  render(<PhoneSettings ephemeral={false} />);
  expect(await screen.findByText("Pixel 8")).toBeInTheDocument();
  expect(screen.getByText("Never connected")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Remove Pixel 8" }));
  expect(mocked.removeDevice).toHaveBeenCalledWith(pixel.id);
  expect(screen.queryByText("Pixel 8")).not.toBeInTheDocument();
});

test("an ephemeral session cannot share with a phone", () => {
  render(<PhoneSettings ephemeral />);
  expect(screen.getByText("Not available in an ephemeral session.")).toBeInTheDocument();
  expect(mocked.status).not.toHaveBeenCalled();
});

test("last seen reads as a short phrase", () => {
  expect(lastSeenText(null)).toBe("Never connected");
  expect(lastSeenText(1000, 1030)).toBe("Seen just now");
  expect(lastSeenText(1000, 1000 + 60)).toBe("Seen 1 minute ago");
  expect(lastSeenText(1000, 1000 + 3 * 3600)).toBe("Seen 3 hours ago");
  expect(lastSeenText(1000, 1000 + 2 * 86400)).toBe("Seen 2 days ago");
});
