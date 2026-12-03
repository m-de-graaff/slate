import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Player from "./Player";
import { libraryApi, type Video } from "./api";

vi.mock("./api", async () => {
  const actual = await vi.importActual<typeof import("./api")>("./api");
  return { ...actual, libraryApi: { videos: vi.fn(), rename: vi.fn(), setPlaying: vi.fn() } };
});

const mocked = vi.mocked(libraryApi);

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
