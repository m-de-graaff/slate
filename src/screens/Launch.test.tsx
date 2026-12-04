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
      listProfiles: vi.fn(),
      unlockProfile: vi.fn(),
      createAndOpenProfile: vi.fn(),
      startEphemeral: vi.fn(),
      resetEverything: vi.fn(),
    },
  };
});

const mocked = vi.mocked(api);
const first = "a".repeat(32);
const second = "b".repeat(32);
const profile = { id: second, name: "Notes", ephemeral: false };

beforeEach(() => {
  vi.clearAllMocks();
  mocked.listProfiles.mockResolvedValue([first, second]);
});

test("shows one numbered tile per profile, a tile to add one, and an ephemeral session", async () => {
  render(<Launch onUnlocked={() => {}} />);
  expect(await screen.findByRole("button", { name: "Profile 1" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Profile 2" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "New profile" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /Ephemeral session/ })).toBeInTheDocument();
  expect(screen.queryByLabelText("Passcode")).not.toBeInTheDocument();
});

test("a profile asks for its own passcode and opens with it", async () => {
  mocked.unlockProfile.mockResolvedValue(profile);
  const onUnlocked = vi.fn();
  const user = userEvent.setup();
  render(<Launch onUnlocked={onUnlocked} />);
  await user.click(await screen.findByRole("button", { name: "Profile 2" }));
  expect(screen.getByRole("heading", { name: "Profile 2" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Unlock" })).toBeDisabled();
  await user.type(screen.getByLabelText("Passcode"), "1234");
  await user.click(screen.getByRole("button", { name: "Unlock" }));
  expect(mocked.unlockProfile).toHaveBeenCalledWith(second, "1234");
  expect(onUnlocked).toHaveBeenCalledWith(profile);
});

test("a wrong passcode shows an error and clears the field; back returns to the profiles", async () => {
  mocked.unlockProfile.mockRejectedValue("wrong_passcode");
  const onUnlocked = vi.fn();
  const user = userEvent.setup();
  render(<Launch onUnlocked={onUnlocked} />);
  await user.click(await screen.findByRole("button", { name: "Profile 1" }));
  const field = screen.getByLabelText("Passcode");
  await user.type(field, "0000");
  await user.click(screen.getByRole("button", { name: "Unlock" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Incorrect passcode.");
  expect(field).toHaveValue("");
  expect(onUnlocked).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "All profiles" }));
  expect(screen.getByRole("button", { name: "Profile 1" })).toBeInTheDocument();
  expect(screen.getByRole("alert")).toHaveTextContent("");
});

test("the plus tile makes a profile once both passcodes match, then opens it", async () => {
  mocked.createAndOpenProfile.mockResolvedValue(profile);
  const onUnlocked = vi.fn();
  const user = userEvent.setup();
  render(<Launch onUnlocked={onUnlocked} />);
  await user.click(await screen.findByRole("button", { name: "New profile" }));
  const create = screen.getByRole("button", { name: "Create and open" });
  await user.type(screen.getByLabelText("Passcode"), "5678");
  await user.type(screen.getByLabelText("Repeat passcode"), "5679");
  expect(screen.getByText("The passcodes do not match.")).toBeInTheDocument();
  expect(create).toBeDisabled();
  await user.clear(screen.getByLabelText("Repeat passcode"));
  await user.type(screen.getByLabelText("Repeat passcode"), "5678");
  await user.click(create);
  expect(mocked.createAndOpenProfile).toHaveBeenCalledWith("5678");
  expect(onUnlocked).toHaveBeenCalledWith(profile);
});

test("with no profiles yet, the screen invites making one", async () => {
  mocked.listProfiles.mockResolvedValue([]);
  render(<Launch onUnlocked={() => {}} />);
  expect(await screen.findByText("Make a profile to begin.")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /^Profile \d/ })).not.toBeInTheDocument();
});

test("ephemeral session starts without a passcode", async () => {
  const ephemeral = { id: "c".repeat(32), name: "Drafts", ephemeral: true };
  mocked.startEphemeral.mockResolvedValue(ephemeral);
  const onUnlocked = vi.fn();
  render(<Launch onUnlocked={onUnlocked} />);
  await userEvent.click(await screen.findByRole("button", { name: /Ephemeral session/ }));
  expect(onUnlocked).toHaveBeenCalledWith(ephemeral);
});

test("reset needs the word RESET typed before it runs", async () => {
  mocked.resetEverything.mockResolvedValue();
  render(<Launch onUnlocked={() => {}} />);
  await userEvent.click(await screen.findByRole("button", { name: "Reset everything…" }));
  const confirm = screen.getByRole("button", { name: "Erase all profiles" });
  expect(confirm).toBeDisabled();
  await userEvent.type(screen.getByLabelText("Type RESET to confirm"), "RESET");
  expect(confirm).toBeEnabled();
  mocked.listProfiles.mockResolvedValue([]);
  await userEvent.click(confirm);
  expect(mocked.resetEverything).toHaveBeenCalledTimes(1);
  expect(await screen.findByText("All profiles erased.")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Profile 1" })).not.toBeInTheDocument();
});
