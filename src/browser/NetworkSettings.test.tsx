import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import NetworkSettings from "./NetworkSettings";
import { browserApi } from "./api";

vi.mock("./api", () => ({
  browserApi: { networkStatus: vi.fn(), setDns: vi.fn() },
}));

const mocked = vi.mocked(browserApi);
const encrypted = { dns: "cloudflare", refused_service: 3, refused_filter: 12 };

beforeEach(() => {
  vi.clearAllMocks();
});

test("shows who looks site names up and what that means", async () => {
  mocked.networkStatus.mockResolvedValue(encrypted);
  render(<NetworkSettings />);
  expect(await screen.findByLabelText("Look up site names with")).toHaveValue("cloudflare");
  expect(screen.getByRole("heading", { name: "Network" })).toBeInTheDocument();
  expect(screen.getByText(/over an encrypted connection/)).toBeInTheDocument();
});

test("shows how many connections were refused", async () => {
  mocked.networkStatus.mockResolvedValue(encrypted);
  render(<NetworkSettings />);
  expect(
    await screen.findByText("Refused since the app started: 12 connections to listed hosts, 3 to services of the browser engine."),
  ).toBeInTheDocument();
});

test("choosing Windows saves the choice and says what it costs", async () => {
  mocked.networkStatus.mockResolvedValue(encrypted);
  mocked.setDns.mockResolvedValue({ ...encrypted, dns: "system" });
  render(<NetworkSettings />);
  await userEvent.selectOptions(await screen.findByLabelText("Look up site names with"), "system");
  expect(mocked.setDns).toHaveBeenCalledWith("system");
  expect(await screen.findByText(/Windows keeps a list of the names/)).toBeInTheDocument();
  expect(screen.getByLabelText("Look up site names with")).toHaveValue("system");
});

test("a choice that could not be saved is reported and not shown as made", async () => {
  mocked.networkStatus.mockResolvedValue(encrypted);
  mocked.setDns.mockRejectedValue("internal");
  render(<NetworkSettings />);
  await userEvent.selectOptions(await screen.findByLabelText("Look up site names with"), "adguard");
  expect(await screen.findByRole("alert")).toHaveTextContent("Something went wrong.");
  expect(screen.getByLabelText("Look up site names with")).toHaveValue("cloudflare");
});
