import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Launch from "./Launch";
import { api } from "../api";

vi.mock("../api", async () => {
  const actual = await vi.importActual<typeof import("../api")>("../api");
  return {
    ...actual,
    api: {
      unlock: vi.fn(),
      startEphemeral: vi.fn(),
      resetEverything: vi.fn(),
    },
  };
});

const mocked = vi.mocked(api);
const profile = { id: "a".repeat(32), name: "Notes", ephemeral: false };

beforeEach(() => {
  vi.clearAllMocks();
});

test("shows only a passcode field and an ephemeral button, never a profile list", () => {
  render(<Launch onUnlocked={() => {}} />);
  expect(screen.getByLabelText("Passcode")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Unlock" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Ephemeral session" })).toBeInTheDocument();
  expect(screen.queryByRole("list")).not.toBeInTheDocument();
  expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
});

test("a correct passcode unlocks and reports the profile", async () => {
  mocked.unlock.mockResolvedValue(profile);
  const onUnlocked = vi.fn();
  render(<Launch onUnlocked={onUnlocked} />);
  await userEvent.type(screen.getByLabelText("Passcode"), "1234");
  await userEvent.click(screen.getByRole("button", { name: "Unlock" }));
  expect(mocked.unlock).toHaveBeenCalledWith("1234");
  expect(onUnlocked).toHaveBeenCalledWith(profile);
});

test("a wrong passcode shows an error and clears the field", async () => {
  mocked.unlock.mockRejectedValue("wrong_passcode");
  const onUnlocked = vi.fn();
  render(<Launch onUnlocked={onUnlocked} />);
  const field = screen.getByLabelText("Passcode");
  await userEvent.type(field, "0000");
  await userEvent.click(screen.getByRole("button", { name: "Unlock" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Incorrect passcode.");
  expect(field).toHaveValue("");
  expect(onUnlocked).not.toHaveBeenCalled();
});

test("unlock is disabled while the field is empty", () => {
  render(<Launch onUnlocked={() => {}} />);
  expect(screen.getByRole("button", { name: "Unlock" })).toBeDisabled();
});

test("ephemeral session starts without a passcode", async () => {
  const ephemeral = { id: "b".repeat(32), name: "Drafts", ephemeral: true };
  mocked.startEphemeral.mockResolvedValue(ephemeral);
  const onUnlocked = vi.fn();
  render(<Launch onUnlocked={onUnlocked} />);
  await userEvent.click(screen.getByRole("button", { name: "Ephemeral session" }));
  expect(onUnlocked).toHaveBeenCalledWith(ephemeral);
});

test("reset needs the word RESET typed before it runs", async () => {
  mocked.resetEverything.mockResolvedValue();
  render(<Launch onUnlocked={() => {}} />);
  await userEvent.click(screen.getByRole("button", { name: "Reset everything…" }));
  const confirm = screen.getByRole("button", { name: "Erase all profiles" });
  expect(confirm).toBeDisabled();
  await userEvent.type(screen.getByLabelText("Type RESET to confirm"), "RESET");
  expect(confirm).toBeEnabled();
  await userEvent.click(confirm);
  expect(mocked.resetEverything).toHaveBeenCalledTimes(1);
  expect(await screen.findByText("All profiles erased.")).toBeInTheDocument();
});
