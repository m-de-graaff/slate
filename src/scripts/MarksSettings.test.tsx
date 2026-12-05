import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import MarksSettings from "./MarksSettings";
import { scriptsApi } from "./api";

vi.mock("./api", () => ({
  scriptsApi: { marksPrefs: vi.fn(), setMarksPrefs: vi.fn(), folderCount: vi.fn(), onlineStatus: vi.fn() },
}));
vi.mock("../browser/api", () => ({ browserApi: { open: vi.fn() } }));

const api = vi.mocked(scriptsApi);
const prefs = { folder: "", mark_pages: false, online: false };

beforeEach(() => {
  vi.clearAllMocks();
  api.marksPrefs.mockResolvedValue(prefs);
  api.setMarksPrefs.mockImplementation(async (next) => next);
  api.onlineStatus.mockResolvedValue({ on: false, eroscripts: false, note: null });
});

test("a folder of scripts is saved and says how many it holds", async () => {
  api.folderCount.mockResolvedValue(12);
  render(<MarksSettings />);
  await userEvent.type(await screen.findByLabelText("Your scripts' folder"), "D:\\Scripts");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(api.setMarksPrefs).toHaveBeenCalledWith({ ...prefs, folder: "D:\\Scripts" });
  expect(await screen.findByText("12 scripts found.", { exact: false })).toBeInTheDocument();
});

test("marks need a folder or looking online to mark from", async () => {
  render(<MarksSettings />);
  const online = await screen.findByRole("checkbox", { name: "Look the videos on a page up online" });
  const mark = screen.getByRole("checkbox", { name: "Mark videos on web pages that have a script" });
  expect(online).not.toBeChecked();
  expect(mark).toBeDisabled();
  await userEvent.click(online);
  expect(api.setMarksPrefs).toHaveBeenCalledWith({ ...prefs, online: true });
  expect(online).toBeChecked();
  expect(mark).toBeEnabled();
  await userEvent.click(mark);
  expect(api.setMarksPrefs).toHaveBeenLastCalledWith({ ...prefs, online: true, mark_pages: true });
});

test("with a folder the marks can be switched on without looking online", async () => {
  api.marksPrefs.mockResolvedValue({ ...prefs, folder: "D:\\Scripts" });
  api.folderCount.mockResolvedValue(1);
  render(<MarksSettings />);
  expect(await screen.findByRole("checkbox", { name: "Mark videos on web pages that have a script" })).toBeEnabled();
  expect(await screen.findByText("1 script found.", { exact: false })).toBeInTheDocument();
});

test("settings say whether EroScripts is searched, and offer its sign-in", async () => {
  const { browserApi } = await import("../browser/api");
  render(<MarksSettings />);
  expect(await screen.findByText("EroScripts: not signed in", { exact: false })).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Sign in in a tab" }));
  expect(browserApi.open).toHaveBeenCalledWith("https://discuss.eroscripts.com/login");
});

test("nothing here connects or tunes a device: that is the Sync extension's", async () => {
  render(<MarksSettings />);
  await screen.findByRole("heading", { name: "Marks" });
  expect(screen.getByText(/Install them under Extensions/)).toBeInTheDocument();
  for (const gone of ["Bluetooth", "Intiface", "Feel"]) {
    expect(screen.queryByRole("heading", { name: gone })).not.toBeInTheDocument();
  }
  expect(screen.queryByRole("slider")).not.toBeInTheDocument();
  expect(screen.queryByLabelText("Server address")).not.toBeInTheDocument();
});

test("a choice that could not be saved says why", async () => {
  api.setMarksPrefs.mockRejectedValue("locked");
  render(<MarksSettings />);
  await userEvent.click(await screen.findByRole("checkbox", { name: "Look the videos on a page up online" }));
  expect(await screen.findByRole("alert")).toBeInTheDocument();
});
