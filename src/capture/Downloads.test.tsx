import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import type { TabInfo } from "../browser/api";
import Downloads from "./Downloads";
import { captureApi, type JobInfo } from "./api";
import { hapticsApi, type TabSync } from "../haptics/api";

vi.mock("./api", async () => {
  const actual = await vi.importActual<typeof import("./api")>("./api");
  return { ...actual, captureApi: { save: vi.fn(), cancel: vi.fn(), clearFinished: vi.fn() } };
});
vi.mock("../haptics/api", () => ({ hapticsApi: { tab: vi.fn(), exportScript: vi.fn(), keepScript: vi.fn() } }));

const mocked = vi.mocked(captureApi);
const found = { ffmpeg: true, ytdlp: false, folder: "C:\\Slate\\tools" };

const tab: TabInfo = {
  id: 3,
  url: "https://videos.example/watch/1",
  title: "A clip",
  loading: false,
  can_go_back: false,
  can_go_forward: false,
  audible: false,
  site: "videos.example",
  blocked: 0,
  http_warning: null,
  media: [
    { url: "https://cdn.example/v/clip.mp4", kind: "file" },
    { url: "https://cdn.example/hls/master.m3u8", kind: "hls" },
  ],
};

function job(id: number, extra: Partial<JobInfo>): JobInfo {
  return { id, title: `Video ${id}`, site: "videos.example", state: "running", progress: null, bytes: 0, error: null, ...extra };
}

const haptics = vi.mocked(hapticsApi);
const noScript = { script: null } as TabSync;

beforeEach(() => {
  vi.clearAllMocks();
  haptics.tab.mockResolvedValue(noScript);
});

test("lists what the page loaded, newest first, and saves the one chosen", async () => {
  mocked.save.mockResolvedValue(1);
  render(<Downloads tab={tab} jobs={[]} tools={found} />);
  const rows = within(screen.getByRole("region", { name: "On this page" })).getAllByRole("listitem");
  expect(rows[0]).toHaveTextContent("Streamed video, best quality");
  expect(rows[0]).toHaveTextContent("cdn.example · master.m3u8");
  expect(rows[1]).toHaveTextContent("Video file");
  expect(rows[1]).toHaveTextContent("cdn.example · clip.mp4");
  await userEvent.click(screen.getByRole("button", { name: "Save clip.mp4" }));
  expect(mocked.save).toHaveBeenCalledWith(3, "https://cdn.example/v/clip.mp4", false);
  expect(screen.queryByRole("button", { name: /yt-dlp/ })).not.toBeInTheDocument();
});

test("without ffmpeg nothing can be saved and the user is told where to put it", () => {
  render(<Downloads tab={tab} jobs={[]} tools={{ ...found, ffmpeg: false }} />);
  expect(screen.getByText(/Saving needs ffmpeg/)).toHaveTextContent("C:\\Slate\\tools");
  expect(screen.getByRole("button", { name: "Save clip.mp4" })).toBeDisabled();
});

test("with yt-dlp the page itself can be searched for a video", async () => {
  mocked.save.mockResolvedValue(1);
  render(<Downloads tab={{ ...tab, media: [] }} jobs={[]} tools={{ ...found, ytdlp: true }} />);
  expect(screen.getByText(/has not loaded a video/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Find the video with yt-dlp" }));
  expect(mocked.save).toHaveBeenCalledWith(3, undefined, false);
});

test("a save the backend refuses is reported", async () => {
  mocked.save.mockRejectedValue("invalid_address");
  render(<Downloads tab={tab} jobs={[]} tools={found} />);
  await userEvent.click(screen.getByRole("button", { name: "Save clip.mp4" }));
  expect(await screen.findByRole("alert")).toBeInTheDocument();
});

test("a start page offers nothing to save", () => {
  render(<Downloads tab={{ ...tab, url: "", media: [] }} jobs={[]} tools={{ ...found, ytdlp: true }} />);
  expect(screen.getByText("Open a page with a video to save it.")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /yt-dlp/ })).not.toBeInTheDocument();
});

test("downloads show their progress, can be cancelled, and finished ones cleared", async () => {
  const jobs = [
    job(1, { state: "done", bytes: 5 * 1024 * 1024, progress: 1 }),
    job(2, { state: "failed", error: "refused" }),
    job(3, { progress: 0.42, bytes: 2 * 1024 * 1024 }),
  ];
  render(<Downloads tab={tab} jobs={jobs} tools={found} />);
  const list = within(screen.getByRole("region", { name: "Downloads" })).getAllByRole("listitem");
  expect(list[0]).toHaveTextContent("Video 3videos.example · Saving, 42%, 2.0 MB");
  expect(list[1]).toHaveTextContent("The site refused the download.");
  expect(list[2]).toHaveTextContent("Saved, 5.0 MB");
  expect(screen.getByRole("progressbar", { name: "Progress of Video 3" })).toHaveAttribute("aria-valuenow", "42");
  await userEvent.click(screen.getByRole("button", { name: "Cancel Video 3" }));
  expect(mocked.cancel).toHaveBeenCalledWith(3);
  expect(screen.queryByRole("button", { name: "Cancel Video 1" })).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Clear finished" }));
  expect(mocked.clearFinished).toHaveBeenCalled();
});

test("with nothing downloaded there is nothing to clear", () => {
  render(<Downloads tab={tab} jobs={[job(1, {})]} tools={found} />);
  expect(screen.queryByRole("button", { name: "Clear finished" })).not.toBeInTheDocument();
  expect(screen.getByRole("progressbar")).not.toHaveAttribute("aria-valuenow");
});

test("a page with a script saves it with the video, unless told not to, or on its own as a file", async () => {
  haptics.tab.mockResolvedValue({ ...noScript, script: { page: tab.url, name: "scene.funscript", actions: 640, duration_ms: 60_000 } });
  haptics.exportScript.mockResolvedValue(String.raw`C:\Users\you\Downloads\scene.funscript`);
  mocked.save.mockResolvedValue(1);
  render(<Downloads tab={tab} jobs={[]} tools={found} />);
  const keep = await screen.findByRole("checkbox", { name: "Save with the video" });
  expect(keep).toBeChecked();
  await userEvent.click(screen.getByRole("button", { name: "Save clip.mp4" }));
  expect(mocked.save).toHaveBeenLastCalledWith(3, "https://cdn.example/v/clip.mp4", true);
  await userEvent.click(keep);
  await userEvent.click(screen.getByRole("button", { name: "Save clip.mp4" }));
  expect(mocked.save).toHaveBeenLastCalledWith(3, "https://cdn.example/v/clip.mp4", false);
  await userEvent.click(screen.getByRole("button", { name: "Export file" }));
  expect(haptics.exportScript).toHaveBeenCalledWith(3);
  expect(await screen.findByText(/outside Slate's vault/)).toBeInTheDocument();
});

test("a page's script can be kept in the vault", async () => {
  haptics.tab.mockResolvedValue({ ...noScript, script: { page: tab.url, name: "scene.funscript", actions: 640, duration_ms: 60_000 } });
  haptics.keepScript.mockResolvedValue({ id: 1, name: "scene.funscript", page: tab.url, actions: 640, duration_ms: 60_000, added_at: 1 });
  render(<Downloads tab={tab} jobs={[]} tools={found} />);
  await userEvent.click(await screen.findByRole("button", { name: "Keep in vault" }));
  expect(haptics.keepScript).toHaveBeenCalledWith(3);
  expect(await screen.findByText(/under Scripts in the Library/)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Kept in vault" })).toBeDisabled();
});
