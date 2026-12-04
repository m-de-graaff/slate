import { invoke } from "@tauri-apps/api/core";

/** This build's version, and whether it looks for updates. */
export type UpdateStatus = { version: string; enabled: boolean };

/** A newer version, ready to install. */
export type Available = { version: string; notes: string | null };

export const updatesApi = {
  status: () => invoke<UpdateStatus>("update_status"),
  /** `null`: this version is the newest. */
  check: () => invoke<Available | null>("update_check"),
  /** Locks the vault, installs and restarts. */
  install: () => invoke<void>("update_install"),
};
