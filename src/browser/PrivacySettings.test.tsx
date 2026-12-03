import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import PrivacySettings from "./PrivacySettings";
import { browserApi } from "./api";

vi.mock("./api", () => ({
  browserApi: {
    historyStatus: vi.fn(),
    setHistoryEnabled: vi.fn(),
    clearHistory: vi.fn(),
    clearCookies: vi.fn(),
  },
}));

const mocked = vi.mocked(browserApi);

beforeEach(() => {
  vi.clearAllMocks();
  mocked.historyStatus.mockResolvedValue({ enabled: true, count: 3 });
});

test("shows whether history is kept and how much", async () => {
  render(<PrivacySettings ephemeral={false} />);
  expect(await screen.findByRole("checkbox", { name: "Remember visited pages" })).toBeChecked();
  expect(screen.getByText("3 pages remembered.")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Privacy" })).toBeInTheDocument();
});

test("history can be switched off and cleared", async () => {
  mocked.setHistoryEnabled.mockResolvedValue({ enabled: false, count: 3 });
  mocked.clearHistory.mockResolvedValue({ enabled: false, count: 0 });
  render(<PrivacySettings ephemeral={false} />);
  await userEvent.click(await screen.findByRole("checkbox", { name: "Remember visited pages" }));
  expect(mocked.setHistoryEnabled).toHaveBeenCalledWith(false);
  expect(await screen.findByRole("checkbox", { name: "Remember visited pages" })).not.toBeChecked();
  await userEvent.click(screen.getByRole("button", { name: "Clear history" }));
  expect(await screen.findByText("0 pages remembered.")).toBeInTheDocument();
});

test("signing out everywhere says when it is done", async () => {
  mocked.clearCookies.mockResolvedValue();
  render(<PrivacySettings ephemeral={false} />);
  await userEvent.click(await screen.findByRole("button", { name: "Sign out of all sites" }));
  expect(mocked.clearCookies).toHaveBeenCalled();
  expect(await screen.findByRole("status")).toHaveTextContent("Signed out of all sites.");
});

test("an ephemeral session is told that nothing is kept", async () => {
  render(<PrivacySettings ephemeral={true} />);
  expect(await screen.findByText(/Nothing from this session is kept/)).toBeInTheDocument();
});

test("a failure is reported", async () => {
  mocked.clearHistory.mockRejectedValue("locked");
  render(<PrivacySettings ephemeral={false} />);
  await userEvent.click(await screen.findByRole("button", { name: "Clear history" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The session is locked.");
});
