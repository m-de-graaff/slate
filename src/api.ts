import { invoke } from "@tauri-apps/api/core";

export type ProfileInfo = { id: string; name: string; ephemeral: boolean };

export type Settings = {
  panic_hotkey: string;
  idle_lock_secs: number;
  lock_on_minimize: boolean;
  lock_on_os_lock: boolean;
  dns: string;
  /** Where address-bar searches go: duckduckgo, startpage or brave. */
  search: string;
};

export const api = {
  sessionStatus: () => invoke<ProfileInfo | null>("session_status"),
  unlock: (passcode: string) => invoke<ProfileInfo>("unlock", { passcode }),
  /** The profiles' ids, oldest first. Their names are encrypted, so the launch screen numbers them. */
  listProfiles: () => invoke<string[]>("list_profiles"),
  unlockProfile: (id: string, passcode: string) => invoke<ProfileInfo>("unlock_profile", { id, passcode }),
  createAndOpenProfile: (passcode: string) => invoke<ProfileInfo>("create_and_open_profile", { passcode }),
  startEphemeral: () => invoke<ProfileInfo>("start_ephemeral"),
  lock: () => invoke<void>("lock"),
  createProfile: (passcode: string) => invoke<void>("create_profile", { passcode }),
  renameProfile: (name: string) => invoke<ProfileInfo>("rename_profile", { name }),
  changePasscode: (oldPasscode: string, newPasscode: string) =>
    invoke<void>("change_passcode", { oldPasscode, newPasscode }),
  deleteCurrentProfile: (passcode: string) =>
    invoke<void>("delete_current_profile", { passcode }),
  resetEverything: () => invoke<void>("reset_everything"),
  getSettings: () => invoke<Settings>("get_settings"),
  setSettings: (settings: Settings) => invoke<void>("set_settings", { settings }),
  /** Keeps the panic key from firing while a new one is being recorded. */
  setHotkeyPaused: (paused: boolean) => invoke<void>("set_hotkey_paused", { paused }),
  setSearchEngine: (engine: string) => invoke<Settings>("set_search_engine", { engine }),
};

const MESSAGES: Record<string, string> = {
  locked: "The session is locked.",
  wrong_passcode: "Incorrect passcode.",
  passcode_in_use: "Choose a different passcode.",
  passcode_too_short: "Passcode must be at least 4 characters.",
  invalid_name: "Name must be 1 to 40 characters.",
  ephemeral: "Not available in an ephemeral session.",
  bad_hotkey: "That key combination could not be registered.",
  too_many_tabs: "Too many tabs are open.",
  invalid_address: "Enter an address or a search.",
  no_such_tab: "That tab is no longer open.",
  update_failed: "The filter lists could not be updated.",
  updates_off: "Updates are off in this version of Slate.",
  update_unreachable: "Slate could not reach its updates. Check the connection and try again.",
  update_not_installed: "The update could not be installed. Nothing was changed.",
  internal: "Something went wrong.",
};

export function errorMessage(e: unknown): string {
  return (typeof e === "string" && MESSAGES[e]) || MESSAGES.internal;
}
