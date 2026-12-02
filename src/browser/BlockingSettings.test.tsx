import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import BlockingSettings from "./BlockingSettings";
import { browserApi } from "./api";

vi.mock("./api", () => ({
  browserApi: { blockingStatus: vi.fn(), updateLists: vi.fn() },
}));

const mocked = vi.mocked(browserApi);

beforeEach(() => {
  vi.clearAllMocks();
});

test("says the built-in lists are in use", async () => {
  mocked.blockingStatus.mockResolvedValue({ ready: true, fetched_at: null });
  render(<BlockingSettings />);
  expect(await screen.findByText("Using the filter lists built into the app.")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Blocking" })).toBeInTheDocument();
});

test("says when the lists were updated", async () => {
  mocked.blockingStatus.mockResolvedValue({ ready: true, fetched_at: 1796256000 });
  render(<BlockingSettings />);
  const date = new Date(1796256000 * 1000).toLocaleDateString();
  expect(await screen.findByText(`Filter lists updated on ${date}.`)).toBeInTheDocument();
});

test("updating is busy while it runs and then shows the new date", async () => {
  mocked.blockingStatus.mockResolvedValue({ ready: true, fetched_at: null });
  let finish: (status: { ready: boolean; fetched_at: number | null }) => void = () => {};
  mocked.updateLists.mockReturnValue(new Promise((resolve) => (finish = resolve)));
  render(<BlockingSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Update lists" }));
  expect(screen.getByRole("button", { name: "Updating…" })).toBeDisabled();
  finish({ ready: true, fetched_at: 1796256000 });
  expect(await screen.findByRole("button", { name: "Update lists" })).toBeEnabled();
  expect(screen.getByText(/^Filter lists updated on /)).toBeInTheDocument();
});

test("a failed update is reported and the button comes back", async () => {
  mocked.blockingStatus.mockResolvedValue({ ready: true, fetched_at: null });
  mocked.updateLists.mockRejectedValue("update_failed");
  render(<BlockingSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Update lists" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The filter lists could not be updated.");
  expect(screen.getByRole("button", { name: "Update lists" })).toBeEnabled();
});
