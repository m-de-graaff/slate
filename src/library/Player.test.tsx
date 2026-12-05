import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Player from "./Player";
import { libraryApi, type Video } from "./api";
import { scriptsApi } from "../scripts/api";
import { feel, stopFeeling, useSync } from "../scripts/feel";
import { extensionsApi, type Installed } from "../extensions/api";

vi.mock("./api", async () => {
  const actual = await vi.importActual<typeof import("./api")>("./api");
  return { ...actual, libraryApi: { videos: vi.fn(), rename: vi.fn(), setPlaying: vi.fn() } };
});

vi.mock("../scripts/api", () => ({
  DEFAULT_TUNING: { strength: 1, detail: 0.3, smoothness: 1 / 12 },
  scriptsApi: {
    scripts: vi.fn(),
    attach: vi.fn(),
    detach: vi.fn(),
    make: vi.fn(),
    makeStatus: vi.fn(),
    makeCancel: vi.fn(),
    shape: vi.fn(),
    keep: vi.fn(),
  },
}));

// The Sync extension, as the Make strip sees it: running or not, and what it is asked to play.
vi.mock("../scripts/feel", () => ({ useSync: vi.fn(), feel: vi.fn(), stopFeeling: vi.fn() }));

vi.mock("../extensions/api", async () => {
  const actual = await vi.importActual<typeof import("../extensions/api")>("../extensions/api");
  return { ...actual, extensionsApi: { call: vi.fn(), playerClock: vi.fn() } };
});

const mocked = vi.mocked(libraryApi);
const extensions = vi.mocked(extensionsApi);
const scripts = vi.mocked(scriptsApi);

const video = (id: number, title: string): Video => ({
  id,
  title,
  page_url: `https://site.example/${id}`,
  site: "site.example",
  duration_ms: 125_000,
  width: 1920,
  height: 1080,
  bytes: 1024 * 1024,
  added_at: 0,
  has_thumb: true,
});

beforeEach(() => {
  vi.clearAllMocks();
  mocked.videos.mockResolvedValue([video(1, "First"), video(2, "Second")]);
  scripts.scripts.mockResolvedValue([]);
  extensions.playerClock.mockResolvedValue();
  scripts.detach.mockResolvedValue();
  scripts.makeStatus.mockResolvedValue(null);
  scripts.shape.mockResolvedValue({ video: 1, actions: 80, graph: [0, 100, 0, 100] });
  vi.mocked(useSync).mockReturnValue(true);
  vi.mocked(feel).mockResolvedValue(true);
  vi.mocked(stopFeeling).mockResolvedValue();
});

test("plays the video from the app's media scheme and describes it", async () => {
  render(<Player queue={[1, 2]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  expect(await screen.findByRole("heading", { name: "First" })).toBeInTheDocument();
  const player = screen.getByLabelText("First");
  expect(player).toHaveAttribute("src", "http://media.localhost/video/1");
  expect(player).toHaveAttribute("poster", "http://media.localhost/poster/1");
  expect(screen.getByText("site.example · 2:05 · 1920×1080 · 1.0 MB")).toBeInTheDocument();
  expect(screen.getByText("1 of 2")).toBeInTheDocument();
});

test("the next video starts when one ends, and the idle lock is told about playing", async () => {
  const onIndex = vi.fn();
  render(<Player queue={[1, 2]} index={0} onIndex={onIndex} onClose={() => {}} onOpenPage={() => {}} />);
  const player = await screen.findByLabelText("First");
  fireEvent.play(player);
  expect(mocked.setPlaying).toHaveBeenLastCalledWith(true);
  fireEvent.ended(player);
  expect(mocked.setPlaying).toHaveBeenLastCalledWith(false);
  expect(onIndex).toHaveBeenCalledWith(1);
});

test("the last video ending stops there, and leaving the player stops playing", async () => {
  const onIndex = vi.fn();
  const { unmount } = render(<Player queue={[1, 2]} index={1} onIndex={onIndex} onClose={() => {}} onOpenPage={() => {}} />);
  fireEvent.ended(await screen.findByLabelText("Second"));
  expect(onIndex).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "Next" })).toBeDisabled();
  mocked.setPlaying.mockClear();
  unmount();
  expect(mocked.setPlaying).toHaveBeenCalledWith(false);
});

test("the queue jumps to the chosen video and the source page can be opened", async () => {
  const onIndex = vi.fn();
  const onOpenPage = vi.fn();
  render(<Player queue={[1, 2]} index={0} onIndex={onIndex} onClose={() => {}} onOpenPage={onOpenPage} />);
  await userEvent.click(await screen.findByRole("button", { name: /Second/ }));
  expect(onIndex).toHaveBeenCalledWith(1);
  await userEvent.click(screen.getByRole("button", { name: "Open the page it came from" }));
  expect(onOpenPage).toHaveBeenCalledWith("https://site.example/1");
});

test("a video is renamed in place", async () => {
  mocked.rename.mockResolvedValue([video(1, "Better name"), video(2, "Second")]);
  render(<Player queue={[1]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  await userEvent.click(await screen.findByRole("button", { name: "Rename" }));
  const field = screen.getByRole("textbox", { name: "Title" });
  await userEvent.clear(field);
  await userEvent.type(field, "Better name{Enter}");
  expect(mocked.rename).toHaveBeenCalledWith(1, "Better name");
  expect(await screen.findByRole("heading", { name: "Better name" })).toBeInTheDocument();
  expect(screen.queryByRole("list", { name: "Up next" })).not.toBeInTheDocument();
});

test("a video that cannot be played says so", async () => {
  render(<Player queue={[1]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  fireEvent.error(await screen.findByLabelText("First"));
  expect(screen.getByRole("alert")).toHaveTextContent("This video could not be played.");
});

test("a video with a script says so, and the script can be removed", async () => {
  scripts.scripts.mockResolvedValue([{ video: 1, name: "first.funscript", actions: 120, duration_ms: 60_000 }]);
  render(<Player queue={[1, 2]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  expect(await screen.findByText("first.funscript")).toBeInTheDocument();
  expect(screen.getByText("Script:", { exact: false })).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Remove" }));
  expect(scripts.detach).toHaveBeenCalledWith(1);
  expect(await screen.findByText("No script for this video.")).toBeInTheDocument();
});

test("a script file is attached to the video, and a file that is not one is refused", async () => {
  scripts.attach.mockResolvedValueOnce(null).mockResolvedValueOnce({ video: 1, name: "good.funscript", actions: 2, duration_ms: 500 });
  render(<Player queue={[1]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  expect(await screen.findByText("No script for this video.")).toBeInTheDocument();
  const input = screen.getByLabelText("Script file");
  await userEvent.upload(input, new File(["nope"], "bad.json", { type: "application/json" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("That file is not a funscript.");
  const script = JSON.stringify({ actions: [{ at: 0, pos: 0 }, { at: 500, pos: 100 }] });
  await userEvent.upload(input, new File([script], "good.funscript"));
  expect(await screen.findByText("good.funscript")).toBeInTheDocument();
  expect(scripts.attach).toHaveBeenLastCalledWith(1, "good.funscript", script);
});

test("a script is made from the video, with progress, and is then the video's script", async () => {
  const made = { video: 1, name: "Made by Slate", actions: 80, duration_ms: 120_000 };
  scripts.make.mockResolvedValue({ video: 1, state: "running", progress: 0.1, error: null, actions: 0 });
  render(<Player queue={[1]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  await userEvent.click(await screen.findByRole("button", { name: "Make one" }));
  await userEvent.click(screen.getByRole("button", { name: "Make" }));
  expect(scripts.make).toHaveBeenCalledWith(1, { x: 0, y: 0, width: 1, height: 1 });
  expect(await screen.findByText("10%")).toBeInTheDocument();
  scripts.makeStatus.mockResolvedValue({ video: 1, state: "done", progress: 1, error: null, actions: 80 });
  scripts.scripts.mockResolvedValue([made]);
  expect(await screen.findByText("Made by Slate", {}, { timeout: 3000 })).toBeInTheDocument();
});

test("a script that could not be made says why", async () => {
  scripts.make.mockResolvedValue({ video: 1, state: "running", progress: 0, error: null, actions: 0 });
  scripts.makeStatus.mockResolvedValueOnce(null).mockResolvedValue({
    video: 1,
    state: "failed",
    progress: 0,
    error: "No clear up-and-down movement was found in this video.",
    actions: 0,
  });
  render(<Player queue={[1]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  await userEvent.click(await screen.findByRole("button", { name: "Make one" }));
  await userEvent.click(screen.getByRole("button", { name: "Make" }));
  expect(await screen.findByText("No clear up-and-down movement was found in this video.", {}, { timeout: 3000 })).toBeInTheDocument();
});

test("a made script is shaped, felt through Sync and kept before the strip closes", async () => {
  scripts.make.mockResolvedValue({ video: 1, state: "done", progress: 1, error: null, actions: 80 });
  scripts.keep.mockResolvedValue(60);
  render(<Player queue={[1]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  await userEvent.click(await screen.findByRole("button", { name: "Make one" }));
  await userEvent.click(screen.getByRole("button", { name: "Make" }));
  expect(await screen.findByText("80 moves")).toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("Strength"), { target: { value: "50" } });
  expect(scripts.shape).toHaveBeenLastCalledWith({ strength: 0.5, detail: 0.3, smoothness: 1 / 12 });
  await userEvent.click(screen.getByRole("button", { name: "Feel it" }));
  expect(feel).toHaveBeenLastCalledWith({ strength: 0.5, detail: 0.3, smoothness: 1 / 12 });
  expect(screen.getByRole("button", { name: "Feel it" })).toHaveAttribute("aria-pressed", "true");
  // Each new shape is what Sync plays next.
  fireEvent.change(screen.getByLabelText("Detail"), { target: { value: "60" } });
  expect(feel).toHaveBeenLastCalledWith({ strength: 0.5, detail: 0.6, smoothness: 1 / 12 });
  expect(stopFeeling).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: "Use it" }));
  expect(scripts.keep).toHaveBeenCalledWith({ strength: 0.5, detail: 0.6, smoothness: 1 / 12 });
  // Kept: Sync goes back to the video's own script, which is this one now.
  expect(stopFeeling).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("region", { name: "Make a script" })).not.toBeInTheDocument();
});

test("feeling a made script ends when asked, and when the strip is left", async () => {
  scripts.make.mockResolvedValue({ video: 1, state: "done", progress: 1, error: null, actions: 80 });
  const { unmount } = render(<Player queue={[1]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  await userEvent.click(await screen.findByRole("button", { name: "Make one" }));
  await userEvent.click(screen.getByRole("button", { name: "Make" }));
  const toggle = await screen.findByRole("button", { name: "Feel it" });
  await userEvent.click(toggle);
  await userEvent.click(toggle);
  expect(toggle).toHaveAttribute("aria-pressed", "false");
  expect(stopFeeling).toHaveBeenCalledTimes(1);
  await userEvent.click(toggle);
  unmount();
  expect(stopFeeling).toHaveBeenCalledTimes(2);
});

test("without the Sync extension running there is no device to feel a made script on, and no control for it", async () => {
  vi.mocked(useSync).mockReturnValue(false);
  scripts.make.mockResolvedValue({ video: 1, state: "done", progress: 1, error: null, actions: 80 });
  scripts.keep.mockResolvedValue(80);
  render(<Player queue={[1]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  await userEvent.click(await screen.findByRole("button", { name: "Make one" }));
  await userEvent.click(screen.getByRole("button", { name: "Make" }));
  expect(await screen.findByText("80 moves")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Feel it" })).not.toBeInTheDocument();
  // Shaping and keeping do not need it.
  await userEvent.click(screen.getByRole("button", { name: "Use it" }));
  expect(scripts.keep).toHaveBeenCalled();
  expect(feel).not.toHaveBeenCalled();
  expect(stopFeeling).not.toHaveBeenCalled();
});

test("when Sync cannot play a made script, the control lets go and says so", async () => {
  vi.mocked(feel).mockResolvedValue(false);
  scripts.make.mockResolvedValue({ video: 1, state: "done", progress: 1, error: null, actions: 80 });
  render(<Player queue={[1]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  await userEvent.click(await screen.findByRole("button", { name: "Make one" }));
  await userEvent.click(screen.getByRole("button", { name: "Make" }));
  await userEvent.click(await screen.findByRole("button", { name: "Feel it" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Sync could not play this script.");
  expect(screen.getByRole("button", { name: "Feel it" })).toHaveAttribute("aria-pressed", "false");
});

test("trying another area goes back to marking, and cancel closes the strip", async () => {
  scripts.make.mockResolvedValue({ video: 1, state: "done", progress: 1, error: null, actions: 80 });
  render(<Player queue={[1]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  await userEvent.click(await screen.findByRole("button", { name: "Make one" }));
  await userEvent.click(screen.getByRole("button", { name: "Make" }));
  await userEvent.click(await screen.findByRole("button", { name: "Try another area" }));
  expect(screen.getByRole("button", { name: "Make" })).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("region", { name: "Make a script" })).not.toBeInTheDocument();
});

function withStrip(id: string, name: string, enabled = true): Installed {
  return {
    manifest: { manifest: 1, id, name, version: "1", description: "", permissions: [], needs: [], provides: [], entries: { player: { file: "player.html", on: "desktop" } } },
    enabled,
    source: "file",
    sha256: id.padEnd(64, "0"),
    installed_at: 1,
  };
}

test("extensions are told where the video is, script or not, and that the player closed", async () => {
  const { unmount } = render(<Player queue={[1, 2]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} />);
  await screen.findByRole("heading", { name: "First" });
  const player = screen.getByLabelText("First") as HTMLVideoElement;
  player.currentTime = 2.5;
  fireEvent.seeked(player);
  expect(extensions.playerClock).toHaveBeenLastCalledWith({ video: 1, title: "First", timeMs: 2500, playing: false, rate: 1 });
  unmount();
  expect(extensions.playerClock).toHaveBeenLastCalledWith({ video: null, title: "", timeMs: 0, playing: false, rate: 1 });
});

test("a running extension with a strip for the player has it under the video's own script row", async () => {
  const all = [withStrip("sync", "Sync"), withStrip("off", "Off", false)];
  render(<Player queue={[1]} index={0} onIndex={() => {}} onClose={() => {}} onOpenPage={() => {}} extensions={all} />);
  await screen.findByRole("heading", { name: "First" });
  const strip = screen.getByTitle("Sync");
  expect(strip).toHaveAttribute("src", "http://ext.localhost/sync/player.html");
  expect(strip).toHaveClass("extension-frame", "player");
  const row = document.querySelector(".player-script")!;
  expect(row.compareDocumentPosition(strip) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(screen.queryByTitle("Off")).toBeNull();
});
