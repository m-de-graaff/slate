import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import SyncBar from "./SyncBar";
import { hapticsApi, type TabSync } from "./api";

vi.mock("./api", () => ({
  hapticsApi: { tabAttach: vi.fn(), tabDetach: vi.fn(), suggest: vi.fn(), tabAttachFound: vi.fn(), tabOnly: vi.fn(), lookup: vi.fn(), openFound: vi.fn() },
}));

const api = vi.mocked(hapticsApi);
const none: TabSync = { script: null, following: false, video: null, connected: true, marked: 0, only_marked: false };
const synced: TabSync = {
  script: { page: "https://v.example/1", name: "scene.funscript", actions: 320, duration_ms: 600_000 },
  following: true,
  video: { time_ms: 83_000, playing: true, rate: 1 },
  connected: true,
  marked: 0,
  only_marked: false,
};

beforeEach(() => {
  vi.clearAllMocks();
  api.suggest.mockResolvedValue(null);
  api.lookup.mockResolvedValue([]);
});

const bar = (sync: TabSync, onChange = vi.fn(), onSettings = vi.fn()) =>
  render(<SyncBar tab={5} page="https://v.example/1" sync={sync} onChange={onChange} onSettings={onSettings} onClose={() => {}} />);

test("a followed page says which script plays and where the video is", () => {
  bar(synced);
  expect(screen.getByText("scene.funscript")).toBeInTheDocument();
  expect(screen.getByText(/Following at 1:23/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Connect a device" })).not.toBeInTheDocument();
});

test("a script is added for the page, and a file that is not one is refused", async () => {
  const onChange = vi.fn();
  api.tabAttach.mockResolvedValueOnce(none).mockResolvedValueOnce(synced);
  bar(none, onChange);
  const input = screen.getByLabelText("Script file");
  await userEvent.upload(input, new File(["nope"], "bad.json"));
  expect(await screen.findByRole("alert")).toHaveTextContent("That file is not a funscript.");
  await userEvent.upload(input, new File(['{"actions":[{"at":0,"pos":0}]}'], "scene.funscript"));
  expect(api.tabAttach).toHaveBeenLastCalledWith(5, "scene.funscript", '{"actions":[{"at":0,"pos":0}]}');
  expect(onChange).toHaveBeenLastCalledWith(synced);
});

test("removing forgets the page's script, and with no device it offers to connect one", async () => {
  const onChange = vi.fn();
  const onSettings = vi.fn();
  api.tabDetach.mockResolvedValue(none);
  bar({ ...synced, connected: false }, onChange, onSettings);
  await userEvent.click(screen.getByRole("button", { name: "Remove" }));
  expect(api.tabDetach).toHaveBeenCalledWith(5);
  expect(onChange).toHaveBeenCalledWith(none);
  await userEvent.click(screen.getByRole("button", { name: "Connect a device" }));
  expect(onSettings).toHaveBeenCalled();
});

test("a script in the user's folder that fits the page is offered and used", async () => {
  const onChange = vi.fn();
  api.suggest.mockResolvedValue({ path: "D:\\Scripts\\scene.funscript", name: "scene.funscript", score: 0.8 });
  api.tabAttachFound.mockResolvedValue(synced);
  bar(none, onChange);
  expect(await screen.findByText("scene.funscript")).toBeInTheDocument();
  expect(api.suggest).toHaveBeenCalledWith({ tab: 5 });
  await userEvent.click(screen.getByRole("button", { name: "Use it" }));
  expect(api.tabAttachFound).toHaveBeenCalledWith(5, "D:\\Scripts\\scene.funscript");
  expect(onChange).toHaveBeenCalledWith(synced);
});

test("a page with marked videos can be narrowed to only those", async () => {
  const onChange = vi.fn();
  const narrowed = { ...none, marked: 3, only_marked: true };
  api.tabOnly.mockResolvedValue(narrowed);
  bar({ ...none, marked: 3 }, onChange);
  const toggle = screen.getByRole("button", { name: "Only the 3 with scripts" });
  expect(toggle).toHaveAttribute("aria-pressed", "false");
  await userEvent.click(toggle);
  expect(api.tabOnly).toHaveBeenCalledWith(5, true);
  expect(onChange).toHaveBeenCalledWith(narrowed);
});

test("a script found online for the page is offered, and opened for download", async () => {
  api.lookup.mockResolvedValue([
    { site: "FapTap", title: "The scene", url: "https://faptap.net/v/9", actions: 300, duration_ms: 60_000, score: 0.7 },
  ]);
  api.openFound.mockResolvedValue(8);
  bar(none);
  expect(await screen.findByText("The scene")).toBeInTheDocument();
  expect(api.lookup).toHaveBeenCalledWith({ tab: 5 });
  await userEvent.click(screen.getByRole("button", { name: "Open" }));
  expect(api.openFound).toHaveBeenCalledWith("https://faptap.net/v/9", { tab: 5 });
});

test("pages on the script site itself are not looked up", async () => {
  render(<SyncBar tab={5} page="https://faptap.net/v/9" sync={none} onChange={vi.fn()} onSettings={vi.fn()} onClose={() => {}} />);
  await screen.findByText("No script for this page", { exact: false });
  await Promise.resolve();
  expect(api.suggest).toHaveBeenCalled();
  expect(api.lookup).not.toHaveBeenCalled();
});
