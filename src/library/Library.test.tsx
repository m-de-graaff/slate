import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Library from "./Library";
import { libraryApi, type Playlist, type Video } from "./api";
import { hapticsApi } from "../haptics/api";

vi.mock("../haptics/api", () => ({ hapticsApi: { scripts: vi.fn(), kept: vi.fn(), attachKept: vi.fn(), exportKept: vi.fn(), deleteKept: vi.fn() } }));

vi.mock("./api", async () => {
  const actual = await vi.importActual<typeof import("./api")>("./api");
  return {
    ...actual,
    libraryApi: {
      videos: vi.fn(),
      playlists: vi.fn(),
      remove: vi.fn(),
      createPlaylist: vi.fn(),
      renamePlaylist: vi.fn(),
      deletePlaylist: vi.fn(),
      addToPlaylist: vi.fn(),
      removeFromPlaylist: vi.fn(),
      moveInPlaylist: vi.fn(),
      onChanged: vi.fn(async () => () => {}),
    },
  };
});

const mocked = vi.mocked(libraryApi);

function video(id: number, title: string, extra: Partial<Video> = {}): Video {
  return {
    id,
    title,
    page_url: "https://site.example/watch",
    site: "site.example",
    duration_ms: 65_000,
    width: 1280,
    height: 720,
    bytes: 3 * 1024 * 1024,
    added_at: id,
    has_thumb: false,
    ...extra,
  };
}

const videos = [video(3, "Rain"), video(2, "River walk", { site: "other.example" }), video(1, "Old clip")];
const evenings: Playlist = { id: 9, name: "Evenings", videos: [1, 3] };

beforeEach(() => {
  vi.clearAllMocks();
  mocked.videos.mockResolvedValue(videos);
  vi.mocked(hapticsApi.scripts).mockResolvedValue([]);
  mocked.playlists.mockResolvedValue([evenings]);
});

test("lists every saved video with its length and size, and plays the one clicked", async () => {
  const onPlay = vi.fn();
  render(<Library onPlay={onPlay} />);
  const cards = await screen.findAllByRole("button", { name: /^Play / });
  expect(cards).toHaveLength(3);
  expect(cards[0]).toHaveTextContent("1:05");
  expect(cards[0]).toHaveTextContent("site.example · 720p · 3.0 MB");
  await userEvent.click(screen.getByRole("button", { name: "Play River walk" }));
  expect(onPlay).toHaveBeenCalledWith([3, 2, 1], 1);
});

test("the search narrows the list by title or site", async () => {
  render(<Library onPlay={() => {}} />);
  await screen.findByRole("button", { name: "Play Rain" });
  await userEvent.type(screen.getByRole("searchbox", { name: "Search videos" }), "other");
  expect(screen.getAllByRole("button", { name: /^Play / })).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Play River walk" })).toBeInTheDocument();
  await userEvent.clear(screen.getByRole("searchbox", { name: "Search videos" }));
  await userEvent.type(screen.getByRole("searchbox", { name: "Search videos" }), "nothing like it");
  expect(screen.getByText("No video matches.")).toBeInTheDocument();
});

test("the list can be sorted, and playing follows the order shown", async () => {
  mocked.videos.mockResolvedValue([
    video(3, "Rain", { duration_ms: 10_000, bytes: 9 }),
    video(2, "river walk", { duration_ms: 90_000, bytes: 1 }),
    video(1, "Old clip", { duration_ms: 30_000, bytes: 50 }),
  ]);
  const onPlay = vi.fn();
  const user = userEvent.setup();
  render(<Library onPlay={onPlay} />);
  await screen.findByRole("button", { name: "Play Rain" });
  const order = () => screen.getAllByRole("button", { name: /^Play / }).map((card) => card.getAttribute("aria-label"));
  const sort = screen.getByRole("combobox", { name: "Sort videos" });
  await user.selectOptions(sort, "oldest");
  expect(order()).toEqual(["Play Old clip", "Play river walk", "Play Rain"]);
  await user.selectOptions(sort, "title");
  expect(order()).toEqual(["Play Old clip", "Play Rain", "Play river walk"]);
  await user.selectOptions(sort, "longest");
  expect(order()).toEqual(["Play river walk", "Play Old clip", "Play Rain"]);
  await user.selectOptions(sort, "largest");
  expect(order()).toEqual(["Play Old clip", "Play Rain", "Play river walk"]);
  await user.click(screen.getByRole("button", { name: "Play Rain" }));
  expect(onPlay).toHaveBeenCalledWith([1, 3, 2], 1);
});

test("a playlist shows its videos in its order and plays them all", async () => {
  const onPlay = vi.fn();
  render(<Library onPlay={onPlay} />);
  await userEvent.click(await screen.findByRole("button", { name: /^Evenings/ }));
  expect(screen.getByRole("heading", { name: "Evenings" })).toBeInTheDocument();
  const titles = within(screen.getByRole("list", { name: "Videos" })).getAllByRole("button", { name: /^Play / });
  expect(titles.map((b) => b.getAttribute("aria-label"))).toEqual(["Play Old clip", "Play Rain"]);
  await userEvent.click(screen.getByRole("button", { name: "Play all" }));
  expect(onPlay).toHaveBeenCalledWith([1, 3], 0);
  mocked.moveInPlaylist.mockResolvedValue([{ ...evenings, videos: [3, 1] }]);
  await userEvent.click(screen.getByRole("button", { name: "Move Rain up" }));
  expect(mocked.moveInPlaylist).toHaveBeenCalledWith(9, 3, 0);
  expect(screen.getByRole("button", { name: "Move Old clip up" })).toBeEnabled();
});

test("a video is added to a playlist from its card", async () => {
  mocked.addToPlaylist.mockResolvedValue([{ ...evenings, videos: [1, 3, 2] }]);
  render(<Library onPlay={() => {}} />);
  const select = await screen.findByRole("combobox", { name: "Add River walk to a playlist" });
  await userEvent.selectOptions(select, "9");
  expect(mocked.addToPlaylist).toHaveBeenCalledWith(9, 2);
  // Already in it: offered, but not choosable.
  const rain = screen.getByRole("combobox", { name: "Add Rain to a playlist" });
  expect(within(rain).getByRole("option", { name: "Evenings" })).toBeDisabled();
});

test("deleting asks once more before anything is removed", async () => {
  mocked.remove.mockResolvedValue(videos.slice(1));
  render(<Library onPlay={() => {}} />);
  await userEvent.click(await screen.findByRole("button", { name: "Delete Rain" }));
  expect(mocked.remove).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: "Delete for good" }));
  expect(mocked.remove).toHaveBeenCalledWith(3);
  expect(screen.queryByRole("button", { name: "Play Rain" })).not.toBeInTheDocument();
});

test("a new playlist is created and opened", async () => {
  mocked.createPlaylist.mockResolvedValue([evenings, { id: 10, name: "Mornings", videos: [] }]);
  render(<Library onPlay={() => {}} />);
  await userEvent.type(await screen.findByRole("textbox", { name: "New playlist name" }), "Mornings{Enter}");
  expect(mocked.createPlaylist).toHaveBeenCalledWith("Mornings");
  expect(await screen.findByRole("heading", { name: "Mornings" })).toBeInTheDocument();
  expect(screen.getByText(/This playlist is empty/)).toBeInTheDocument();
});

test("an empty library says how to save a video", async () => {
  mocked.videos.mockResolvedValue([]);
  mocked.playlists.mockResolvedValue([]);
  render(<Library onPlay={() => {}} />);
  expect(await screen.findByText(/Saved videos appear here/)).toBeInTheDocument();
});

test("videos with a script are marked, and can be the only ones shown", async () => {
  vi.mocked(hapticsApi.scripts).mockResolvedValue([{ video: 2, name: "walk.funscript", actions: 40, duration_ms: 60_000 }]);
  render(<Library onPlay={() => {}} />);
  const river = await screen.findByRole("button", { name: "Play River walk" });
  expect(await within(river).findByText("Script")).toBeInTheDocument();
  expect(within(screen.getByRole("button", { name: "Play Rain" })).queryByText("Script")).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "With scripts" }));
  expect(screen.getAllByRole("button", { name: /^Play / }).map((b) => b.getAttribute("aria-label"))).toEqual(["Play River walk"]);
});

test("scripts kept in the vault are listed, attached to a video, exported and deleted", async () => {
  const haptics = vi.mocked(hapticsApi);
  mocked.videos.mockResolvedValue([video(1, "Morning swim")]);
  mocked.playlists.mockResolvedValue([]);
  haptics.scripts.mockResolvedValue([]);
  haptics.kept.mockResolvedValue([
    { id: 7, name: "BrattySis Lana Rhoades.funscript", page: "https://www.pornhub.com/view_video.php?viewkey=x", actions: 900, duration_ms: 600_000, added_at: 1 },
  ]);
  haptics.attachKept.mockResolvedValue(true);
  haptics.exportKept.mockResolvedValue(String.raw`C:\Users\you\Downloads\BrattySis Lana Rhoades.funscript`);
  haptics.deleteKept.mockResolvedValue();
  render(<Library onPlay={() => {}} />);
  await userEvent.click(await screen.findByRole("button", { name: "Scripts" }));
  const list = await screen.findByRole("list", { name: "Kept scripts" });
  expect(within(list).getByText(/900 moves/)).toHaveTextContent("pornhub.com");
  await userEvent.selectOptions(screen.getByRole("combobox", { name: /Attach BrattySis/ }), "1");
  expect(haptics.attachKept).toHaveBeenCalledWith(7, 1);
  expect(await screen.findByText("Attached to Morning swim.")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Export file" }));
  expect(await screen.findByText(/outside Slate's vault/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: /Delete BrattySis/ }));
  await userEvent.click(screen.getByRole("button", { name: "Delete for good" }));
  expect(haptics.deleteKept).toHaveBeenCalledWith(7);
  expect(await screen.findByText(/Scripts you keep appear here/)).toBeInTheDocument();
});
