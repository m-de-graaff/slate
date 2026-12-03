import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Home from "./Home";
import { api, type Settings } from "../api";

vi.mock("../api", async () => {
  const actual = await vi.importActual<typeof import("../api")>("../api");
  return {
    ...actual,
    api: {
      lock: vi.fn(),
      createProfile: vi.fn(),
      renameProfile: vi.fn(),
      changePasscode: vi.fn(),
      deleteCurrentProfile: vi.fn(),
      getSettings: vi.fn(),
      setSettings: vi.fn(),
    },
  };
});

const mocked = vi.mocked(api);
const profile = { id: "a".repeat(32), name: "Notes", ephemeral: false };
const ephemeral = { id: "b".repeat(32), name: "Drafts", ephemeral: true };
const settings: Settings = {
  panic_hotkey: "Ctrl+Shift+F12",
  idle_lock_secs: 300,
  lock_on_minimize: true,
  lock_on_os_lock: true,
  dns: "cloudflare",
  search: "duckduckgo",
};

function renderHome(current = profile) {
  const onProfileChange = vi.fn();
  const onLocked = vi.fn();
  render(<Home profile={current} onProfileChange={onProfileChange} onLocked={onLocked} />);
  return { onProfileChange, onLocked };
}

beforeEach(() => {
  vi.clearAllMocks();
  mocked.getSettings.mockResolvedValue(settings);
});

test("shows the profile name and locks on request", async () => {
  mocked.lock.mockResolvedValue();
  const { onLocked } = renderHome();
  expect(screen.getByRole("heading", { name: "Notes" })).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Lock" }));
  expect(mocked.lock).toHaveBeenCalledTimes(1);
  expect(onLocked).toHaveBeenCalledTimes(1);
});

test("creating a profile needs matching passcodes", async () => {
  mocked.createProfile.mockResolvedValue();
  renderHome();
  await userEvent.type(screen.getByLabelText("New profile passcode"), "5678");
  await userEvent.type(screen.getByLabelText("Repeat passcode"), "5670");
  await userEvent.click(screen.getByRole("button", { name: "Create profile" }));
  expect(mocked.createProfile).not.toHaveBeenCalled();
  expect(screen.getByText("Passcodes do not match.")).toBeInTheDocument();

  await userEvent.clear(screen.getByLabelText("Repeat passcode"));
  await userEvent.type(screen.getByLabelText("Repeat passcode"), "5678");
  await userEvent.click(screen.getByRole("button", { name: "Create profile" }));
  expect(mocked.createProfile).toHaveBeenCalledWith("5678");
  expect(
    await screen.findByText("Profile created. Lock, then enter its passcode to open it."),
  ).toBeInTheDocument();
  expect(screen.getByLabelText("New profile passcode")).toHaveValue("");
});

test("a passcode already in use is reported", async () => {
  mocked.createProfile.mockRejectedValue("passcode_in_use");
  renderHome();
  await userEvent.type(screen.getByLabelText("New profile passcode"), "1234");
  await userEvent.type(screen.getByLabelText("Repeat passcode"), "1234");
  await userEvent.click(screen.getByRole("button", { name: "Create profile" }));
  expect(await screen.findByText("Choose a different passcode.")).toBeInTheDocument();
});

test("renaming reports the new profile", async () => {
  const renamed = { ...profile, name: "Reading" };
  mocked.renameProfile.mockResolvedValue(renamed);
  const { onProfileChange } = renderHome();
  const field = screen.getByLabelText("Profile name");
  await userEvent.clear(field);
  await userEvent.type(field, "Reading");
  await userEvent.click(screen.getByRole("button", { name: "Rename" }));
  expect(mocked.renameProfile).toHaveBeenCalledWith("Reading");
  expect(onProfileChange).toHaveBeenCalledWith(renamed);
});

test("deleting the profile needs its passcode and returns to the launch screen", async () => {
  mocked.deleteCurrentProfile.mockResolvedValue();
  const { onLocked } = renderHome();
  await userEvent.type(screen.getByLabelText("Passcode to delete this profile"), "1234");
  await userEvent.click(screen.getByRole("button", { name: "Delete this profile" }));
  expect(mocked.deleteCurrentProfile).toHaveBeenCalledWith("1234");
  expect(onLocked).toHaveBeenCalledTimes(1);
});

test("an ephemeral session hides rename, passcode change and delete", () => {
  renderHome(ephemeral);
  expect(screen.getByText(/Nothing from this session is kept/)).toBeInTheDocument();
  expect(screen.queryByLabelText("Profile name")).not.toBeInTheDocument();
  expect(screen.queryByLabelText("Current passcode")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Delete this profile" })).not.toBeInTheDocument();
  expect(screen.getByLabelText("New profile passcode")).toBeInTheDocument();
});

test("settings load, convert minutes to seconds, and save", async () => {
  mocked.setSettings.mockResolvedValue();
  renderHome();
  const minutes = await screen.findByLabelText("Lock after idle minutes (0 = never)");
  expect(minutes).toHaveValue(5);
  await userEvent.clear(minutes);
  await userEvent.type(minutes, "2");
  await userEvent.click(screen.getByLabelText("Lock when minimised"));
  await userEvent.click(screen.getByRole("button", { name: "Save settings" }));
  expect(mocked.setSettings).toHaveBeenCalledWith({
    ...settings,
    idle_lock_secs: 120,
    lock_on_minimize: false,
  });
  expect(await screen.findByText("Settings saved.")).toBeInTheDocument();
});
