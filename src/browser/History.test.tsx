import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import History, { dayLabel } from "./History";
import { browserApi } from "./api";

vi.mock("./api", async () => {
  const actual = await vi.importActual<typeof import("./api")>("./api");
  return { ...actual, browserApi: { history: vi.fn(), removeVisit: vi.fn() } };
});

const mocked = vi.mocked(browserApi);
const now = Math.floor(Date.now() / 1000);

beforeEach(() => {
  vi.clearAllMocks();
  mocked.history.mockResolvedValue([
    { url: "https://a.example/watch", title: "Alpha", last_visit: now, count: 3 },
    { url: "https://b.example/", title: "", last_visit: now - 2 * 86400 - 3600, count: 1 },
  ]);
  mocked.removeVisit.mockResolvedValue();
});

test("visits are grouped by day and open in a new tab", async () => {
  const onOpen = vi.fn();
  const user = userEvent.setup();
  render(<History onOpen={onOpen} />);
  const today = await screen.findByRole("region", { name: "Today" });
  expect(within(today).getByText("Alpha")).toBeInTheDocument();
  expect(within(today).getByText("a.example")).toBeInTheDocument();
  expect(screen.getAllByRole("region")).toHaveLength(2);
  await user.click(within(today).getByText("Alpha"));
  expect(onOpen).toHaveBeenCalledWith("https://a.example/watch");
});

test("searching asks again and one page can be forgotten", async () => {
  const user = userEvent.setup();
  render(<History onOpen={() => {}} />);
  await screen.findByText("Alpha");
  await user.type(screen.getByRole("searchbox", { name: "Search history" }), "alp");
  await vi.waitFor(() => expect(mocked.history).toHaveBeenLastCalledWith("alp"));
  await user.click(screen.getByRole("button", { name: "Forget Alpha" }));
  expect(mocked.removeVisit).toHaveBeenCalledWith("https://a.example/watch");
  expect(screen.queryByText("Alpha")).not.toBeInTheDocument();
});

test("an empty history says how it fills", async () => {
  mocked.history.mockResolvedValue([]);
  render(<History onOpen={() => {}} />);
  expect(await screen.findByText(/No pages remembered/)).toBeInTheDocument();
});

test("days read as today, yesterday, or a date", () => {
  const noon = new Date(2026, 11, 3, 12);
  const at = (d: Date) => d.getTime() / 1000;
  expect(dayLabel(at(new Date(2026, 11, 3, 0, 5)), noon)).toBe("Today");
  expect(dayLabel(at(new Date(2026, 11, 2, 23)), noon)).toBe("Yesterday");
  expect(dayLabel(at(new Date(2026, 10, 28, 9)), noon)).not.toMatch(/Today|Yesterday/);
});
