import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import UpdateSettings from "./UpdateSettings";
import { updatesApi } from "./api";

vi.mock("./api", () => ({ updatesApi: { status: vi.fn(), check: vi.fn(), install: vi.fn() } }));
const api = vi.mocked(updatesApi);

beforeEach(() => {
  vi.clearAllMocks();
});

test("with updates off, the version is shown and nothing is checked", async () => {
  api.status.mockResolvedValue({ version: "0.1.0", enabled: false });
  render(<UpdateSettings />);
  expect(await screen.findByText("Slate 0.1.0")).toBeInTheDocument();
  expect(screen.getByText(/does not look for updates yet/)).toBeInTheDocument();
  expect(screen.queryByRole("button")).not.toBeInTheDocument();
  expect(api.check).not.toHaveBeenCalled();
});

test("a check says when this is the newest version", async () => {
  api.status.mockResolvedValue({ version: "0.1.0", enabled: true });
  api.check.mockResolvedValue(null);
  render(<UpdateSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Check for updates" }));
  expect(await screen.findByText("This is the newest version.")).toBeInTheDocument();
});

test("a newer version is offered and installed", async () => {
  api.status.mockResolvedValue({ version: "0.1.0", enabled: true });
  api.check.mockResolvedValue({ version: "0.2.0", notes: "Faster lookups." });
  api.install.mockResolvedValue(undefined);
  render(<UpdateSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Check for updates" }));
  expect(await screen.findByText("Faster lookups.")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Install 0.2.0" }));
  expect(api.install).toHaveBeenCalled();
});

test("a failed check says so", async () => {
  api.status.mockResolvedValue({ version: "0.1.0", enabled: true });
  api.check.mockRejectedValue("update_unreachable");
  render(<UpdateSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Check for updates" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Slate could not reach its updates.");
});
