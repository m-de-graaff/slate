import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import PhoneApp from "./PhoneApp";
import { phoneApi, type PhoneStatus } from "./api";

vi.mock("./api", () => ({
  phoneApi: {
    status: vi.fn(),
    create: vi.fn(),
    unlock: vi.fn(),
    lock: vi.fn(),
    scan: vi.fn(),
    pair: vi.fn(),
    forget: vi.fn(),
    videos: vi.fn(),
    playlists: vi.fn(),
    keep: vi.fn(),
    drop: vi.fn(),
    deleteCopies: vi.fn(),
    settings: vi.fn(),
    setSettings: vi.fn(),
    changePasscode: vi.fn(),
    onCopy: vi.fn(),
  },
  phoneVideoUrl: (id: number) => `media://video/${id}`,
  phonePosterUrl: (id: number) => `media://poster/${id}`,
}));

const api = vi.mocked(phoneApi);
const desktop = { profile: "Quiet Harbor", address: "192.168.1.20:51234" };
const open: PhoneStatus = { vault: "open", desktop };
const video = (id: number, title: string, on_phone = false) => ({ id, title, duration_ms: 60_000, width: 1280, height: 720, bytes: 50e6, has_poster: false, on_phone });

beforeEach(() => {
  vi.clearAllMocks();
  api.status.mockResolvedValue(open);
  api.onCopy.mockResolvedValue(() => {});
  api.videos.mockResolvedValue({ reachable: true, videos: [video(1, "First", true), video(2, "Second"), video(3, "Third")] });
  api.playlists.mockResolvedValue([{ id: 7, name: "Evenings", videos: [3] }]);
  api.settings.mockResolvedValue({ lock_after_secs: 300 });
  api.lock.mockResolvedValue();
});

test("a new passcode must be entered twice, the same both times", async () => {
  api.status.mockResolvedValueOnce({ vault: "none", desktop: null });
  render(<PhoneApp />);
  await userEvent.type(await screen.findByLabelText("Passcode"), "123456");
  await userEvent.type(screen.getByLabelText("Passcode again"), "654321");
  await userEvent.click(screen.getByRole("button", { name: "Create" }));
  expect(screen.getByRole("alert")).toHaveTextContent("The two passcodes differ.");
  expect(api.create).not.toHaveBeenCalled();
  await userEvent.clear(screen.getByLabelText("Passcode again"));
  await userEvent.type(screen.getByLabelText("Passcode again"), "123456");
  await userEvent.click(screen.getByRole("button", { name: "Create" }));
  expect(api.create).toHaveBeenCalledWith("123456");
});

test("a wrong passcode says so and clears", async () => {
  api.status.mockResolvedValueOnce({ vault: "locked", desktop });
  api.unlock.mockResolvedValue(false);
  render(<PhoneApp />);
  const field = await screen.findByLabelText("Passcode");
  await userEvent.type(field, "nope");
  await userEvent.click(screen.getByRole("button", { name: "Unlock" }));
  expect(await screen.findByText("Wrong passcode.")).toBeInTheDocument();
  expect(field).toHaveValue("");
});

test("without a desktop, a pasted code pairs", async () => {
  api.status.mockResolvedValueOnce({ vault: "open", desktop: null });
  api.pair.mockResolvedValue(desktop);
  render(<PhoneApp />);
  await userEvent.type(await screen.findByLabelText("Pairing code"), "  slate:abc  ");
  await userEvent.click(screen.getByRole("button", { name: "Pair" }));
  expect(api.pair).toHaveBeenCalledWith("slate:abc");
  expect(await screen.findByRole("heading", { name: "Library" })).toBeInTheDocument();
});

test("a pairing that fails says why", async () => {
  api.status.mockResolvedValueOnce({ vault: "open", desktop: null });
  api.pair.mockRejectedValue("Could not pair with the desktop: connection timed out");
  render(<PhoneApp />);
  await userEvent.type(await screen.findByLabelText("Pairing code"), "slate:abc");
  await userEvent.click(screen.getByRole("button", { name: "Pair" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Could not pair with the desktop: connection timed out");
});

test("a camera that is not allowed says so", async () => {
  api.status.mockResolvedValueOnce({ vault: "open", desktop: null });
  api.scan.mockRejectedValue(new Error("The camera is not allowed."));
  render(<PhoneApp />);
  await userEvent.click(await screen.findByRole("button", { name: "Scan the code" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The camera is not allowed.");
});

test("an error that is only a code, not a sentence, is not shown as it is", async () => {
  api.status.mockResolvedValueOnce({ vault: "open", desktop: null });
  api.scan.mockRejectedValue("cancelled_internally");
  render(<PhoneApp />);
  await userEvent.click(await screen.findByRole("button", { name: "Scan the code" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Something went wrong.");
});

test("the library marks copies on the phone, keeps others, and filters by playlist", async () => {
  api.keep.mockResolvedValue();
  render(<PhoneApp />);
  expect(await screen.findByText("First")).toBeInTheDocument();
  expect(screen.getByTitle("Kept on this phone")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Keep Second on phone" }));
  expect(api.keep).toHaveBeenCalledWith(2);
  expect(screen.getByRole("status", { name: "Keeping Second" })).toHaveTextContent("0%");
  await userEvent.click(screen.getByRole("button", { name: "Evenings" }));
  expect(screen.queryByText("First")).not.toBeInTheDocument();
  expect(screen.getByText("Third")).toBeInTheDocument();
});

test("away from the desktop, only the copies show, with a line saying so", async () => {
  api.videos.mockResolvedValue({ reachable: false, videos: [video(1, "First", true)] });
  render(<PhoneApp />);
  expect(await screen.findByText(/Only the videos kept on this phone are shown/)).toBeInTheDocument();
  expect(api.playlists).not.toHaveBeenCalled();
});

test("a video plays full screen, and Back closes it", async () => {
  render(<PhoneApp />);
  await userEvent.click(await screen.findByRole("button", { name: "Play Second" }));
  const player = screen.getByRole("dialog", { name: "Second" });
  expect(player.querySelector("video")).toHaveAttribute("src", "media://video/2");
  await userEvent.click(within(player).getByRole("button", { name: "Back" }));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

test("deleting the copies asks first", async () => {
  api.deleteCopies.mockResolvedValue(3);
  render(<PhoneApp />);
  await userEvent.click(await screen.findByRole("button", { name: "Settings" }));
  await userEvent.click(await screen.findByRole("button", { name: "Delete all copies" }));
  expect(api.deleteCopies).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: "Delete" }));
  expect(api.deleteCopies).toHaveBeenCalled();
  expect(await screen.findByText("3 copies deleted.")).toBeInTheDocument();
});

test("Lock locks and shows the lock screen", async () => {
  render(<PhoneApp />);
  await screen.findByText("First");
  api.status.mockResolvedValue({ vault: "locked", desktop });
  await userEvent.click(screen.getByRole("button", { name: "Lock" }));
  expect(api.lock).toHaveBeenCalled();
  expect(await screen.findByText("Slate is locked")).toBeInTheDocument();
});

test("going to the background locks", async () => {
  render(<PhoneApp />);
  await screen.findByText("First");
  api.status.mockResolvedValue({ vault: "locked", desktop });
  const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  document.dispatchEvent(new Event("visibilitychange"));
  expect(await screen.findByText("Slate is locked")).toBeInTheDocument();
  expect(api.lock).toHaveBeenCalled();
  visibility.mockRestore();
});

test("the idle time from settings locks when nothing is touched", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  api.settings.mockResolvedValue({ lock_after_secs: 60 });
  render(<PhoneApp />);
  await screen.findByText("First");
  await vi.advanceTimersByTimeAsync(59_000);
  expect(api.lock).not.toHaveBeenCalled();
  api.status.mockResolvedValue({ vault: "locked", desktop });
  await vi.advanceTimersByTimeAsync(2_000);
  expect(api.lock).toHaveBeenCalled();
  vi.useRealTimers();
});
