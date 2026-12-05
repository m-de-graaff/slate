import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import MarksBar, { isList, marksText } from "./MarksBar";
import { scriptsApi, type PageMarks } from "./api";

vi.mock("./api", () => ({ scriptsApi: { pageMarksOnly: vi.fn(), onlineStatus: vi.fn() } }));
vi.mock("../browser/api", () => ({ browserApi: { open: vi.fn() } }));

const api = vi.mocked(scriptsApi);
// Marks on, from the user's folder only, on a page nothing was seen on yet.
const folder: PageMarks = { marked: 0, only_marked: false, links: 0, checked: 0, pending: 0, marking: true, online: false };
const online: PageMarks = { ...folder, online: true, links: 40 };
const LIST = "https://videos.example/";

beforeEach(() => {
  vi.clearAllMocks();
  api.onlineStatus.mockResolvedValue({ on: true, eroscripts: false, note: null });
});

const bar = (marks: PageMarks | null, page = LIST, onChange = vi.fn(), onSettings = vi.fn()) =>
  render(<MarksBar tab={5} page={page} marks={marks} onChange={onChange} onSettings={onSettings} onClose={() => {}} />);

test("the bar is about the videos on the page, and says nothing of a device or of one video's script", () => {
  bar({ ...online, marked: 3 });
  expect(screen.getByRole("region", { name: "Videos with scripts" })).toHaveTextContent("This page lists videos: 3 have a script and are marked.");
  for (const gone of ["Add a script…", "Connect a device", "Replace", "Remove", "Use it"]) {
    expect(screen.queryByRole("button", { name: gone })).not.toBeInTheDocument();
  }
  expect(screen.queryByLabelText("Script file")).not.toBeInTheDocument();
});

test("a page with marked videos can be narrowed to only those, and widened again", async () => {
  const onChange = vi.fn();
  const list = { ...folder, links: 24, marked: 3 };
  const narrowed = { ...list, only_marked: true };
  api.pageMarksOnly.mockResolvedValueOnce(narrowed).mockResolvedValueOnce(list);
  const { rerender } = bar(list, LIST, onChange);
  const toggle = screen.getByRole("button", { name: "Only the 3 with scripts" });
  expect(toggle).toHaveAttribute("aria-pressed", "false");
  await userEvent.click(toggle);
  expect(api.pageMarksOnly).toHaveBeenLastCalledWith(5, true);
  expect(onChange).toHaveBeenLastCalledWith(narrowed);
  rerender(<MarksBar tab={5} page={LIST} marks={narrowed} onChange={onChange} onSettings={() => {}} onClose={() => {}} />);
  expect(screen.getByRole("button", { name: "Only the 3 with scripts" })).toHaveAttribute("aria-pressed", "true");
  await userEvent.click(screen.getByRole("button", { name: "Only the 3 with scripts" }));
  expect(api.pageMarksOnly).toHaveBeenLastCalledWith(5, false);
  expect(onChange).toHaveBeenLastCalledWith(list);
});

test("narrowing that fails says why", async () => {
  api.pageMarksOnly.mockRejectedValue("no_such_tab");
  bar({ ...folder, links: 24, marked: 3 });
  await userEvent.click(screen.getByRole("button", { name: "Only the 3 with scripts" }));
  expect(await screen.findByRole("alert")).toBeInTheDocument();
});

test("with only a folder and nothing in it that fits, the bar points to looking online in Settings", async () => {
  const onSettings = vi.fn();
  bar({ ...folder, links: 24 }, LIST, vi.fn(), onSettings);
  expect(screen.getByText(/None of the videos here fits a script in your folder/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Settings" }));
  expect(onSettings).toHaveBeenCalled();
  expect(api.onlineStatus).not.toHaveBeenCalled();
});

test("when looking online found nothing and EroScripts is signed out, the bar offers its sign-in", async () => {
  const { browserApi } = await import("../browser/api");
  bar({ ...online, checked: 12 });
  expect(await screen.findByText("None of the 12 videos looked up here is on FapTap. Sign in to EroScripts to search there too.")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Sign in to EroScripts" }));
  expect(browserApi.open).toHaveBeenCalledWith("https://discuss.eroscripts.com/");
});

test("signed in to EroScripts, nothing found is just that", async () => {
  api.onlineStatus.mockResolvedValue({ on: true, eroscripts: true, note: null });
  bar({ ...online, checked: 12 });
  expect(await screen.findByText("None of the 12 videos looked up here has a script online yet.")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Sign in to EroScripts" })).not.toBeInTheDocument();
});

test("a list of videos says how the looking up stands", () => {
  expect(marksText(null, LIST, null).text).toBe("Looking at the videos on this page…");
  expect(marksText({ ...online, marked: 3 }, LIST, null).text).toBe("This page lists videos: 3 have a script and are marked.");
  expect(marksText({ ...online, marked: 1 }, LIST, null).text).toBe("This page lists videos: 1 has a script and is marked.");
  expect(marksText(online, LIST, null).text).toBe("This page lists videos. Looking them up…");
  expect(marksText({ ...online, checked: 12, pending: 19 }, LIST, null).text).toBe("This page lists videos. Looking them up… 12 of 31");
  expect(marksText({ ...online, marked: 2, checked: 12, pending: 19 }, LIST, null).text).toBe(
    "This page lists videos: 2 have a script and are marked. Looking up the rest… 12 of 31",
  );
  expect(marksText({ ...online, checked: 12 }, LIST, false)).toEqual({
    text: "None of the 12 videos looked up here is on FapTap. Sign in to EroScripts to search there too.",
    action: "eroscripts",
  });
  // A search is a list whatever was seen on it yet.
  expect(marksText(folder, "https://videos.example/video/search?search=jane+doe", null).action).toBe("settings");
});

test("a video's page is about that video: its related videos are counted, but are no list to narrow", () => {
  const video = "https://videos.example/view_video.php?viewkey=ph5b590847deea1";
  const related = { ...online, marked: 2 };
  expect(isList(related, video)).toBe(false);
  expect(isList(related, "https://videos.example/video/search?search=jane")).toBe(true);
  expect(isList(related, LIST)).toBe(true);
  expect(isList({ ...online, links: 3 }, LIST)).toBe(false);
  expect(marksText(related, video, true).text).toBe("2 videos linked from this page have a script and are marked.");
  expect(marksText({ ...online, marked: 1 }, video, true).text).toBe("1 video linked from this page has a script and is marked.");
  expect(marksText(online, video, true).text).toBe("No video linked from this page is marked. Marks are for pages that list videos.");
  bar(related, video);
  expect(screen.queryByRole("button", { name: /Only the 2/ })).not.toBeInTheDocument();
});

test("a page left narrowed can be widened again even where it is no list", () => {
  bar({ ...online, marked: 2, only_marked: true }, "https://videos.example/watch/7");
  expect(screen.getByRole("button", { name: "Only the 2 with scripts" })).toHaveAttribute("aria-pressed", "true");
});
