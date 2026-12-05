import { invoke } from "@tauri-apps/api/core";

/** Where a page of an extension runs. */
export type On = "desktop" | "mobile" | "both";
export type Entry = { file: string; on: On };

export type Manifest = {
  manifest: number;
  id: string;
  name: string;
  version: string;
  description: string;
  icon?: string;
  permissions: string[];
  /** Extensions that must be installed first, and whose offers this one may call. */
  needs: string[];
  /** What it offers to the app, by kind: "scripts". */
  provides: string[];
  /** The kinds of offer it may ask every extension that provides them for. */
  uses?: string[];
  entries: { background?: Entry; view?: Entry; settings?: Entry; bar?: Entry; player?: Entry };
};

export type Installed = { manifest: Manifest; enabled: boolean; source: string; sha256: string; installed_at: number };

/** A permission an extension asks for, in words; `added` if the installed version lacks it. */
export type AskedPermission = { permission: string; says: string; added: boolean };

/** An extension in a file the user picked, and what installing it would change. */
export type Offered = {
  manifest: Manifest;
  sha256: string;
  change: { from: string | null; permissions: AskedPermission[]; missing: string[] };
};

/** Where the app serves extensions' files. */
export const EXT_ORIGIN = "http://ext.localhost";

export function entryUrl(id: string, file: string): string {
  return `${EXT_ORIGIN}/${id}/${file}`;
}

/** Where the player's video is; `video` is null, with an empty title, once the player has closed. */
export type PlayerClock = { video: number | null; title: string; timeMs: number; playing: boolean; rate: number };

export const extensionsApi = {
  list: () => invoke<Installed[]>("extensions_list"),
  /** Reads a `.slate` file without installing anything. */
  inspect: (file: Uint8Array) => invoke<Offered[]>("extension_inspect", file),
  /** Installs everything in a `.slate` file. The list of installed extensions afterwards. */
  install: (file: Uint8Array) => invoke<Installed[]>("extension_install", file),
  remove: (id: string) => invoke<Installed[]>("extension_remove", { id }),
  setEnabled: (id: string, enabled: boolean) => invoke<Installed[]>("extension_set_enabled", { id, enabled }),
  /** What a page of extension `id` asked for; checked against its permissions by the backend. */
  call: (id: string, method: string, args: unknown) => invoke<unknown>("extension_call", { id, method, args }),
  /** Tells the app where the player's video is, for extensions that follow videos. */
  playerClock: (clock: PlayerClock) => invoke<void>("extension_player_clock", clock),
};

const MESSAGES: Record<string, string> = {
  bad_extension: "That file is not a Slate extension.",
  extension_newer: "That extension needs a newer version of Slate.",
  extension_missing: "That extension needs another one installed first.",
  extension_needed: "Another extension needs this one. Remove that one first.",
  no_such_extension: "That extension is no longer installed.",
  locked: "The session is locked.",
};

export function extensionError(e: unknown): string {
  return (typeof e === "string" && MESSAGES[e]) || "Something went wrong.";
}
