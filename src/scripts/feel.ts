// Feeling a made script on a device before keeping it. The app drives no device: the Sync
// extension does, and its background page offers `preview` (play this script with what is in
// front instead of the stored one, storing nothing; null ends it). Without Sync running there
// is nothing to feel a script on, and the player does not show the control.

import { useSyncExternalStore } from "react";
import { extensionHost } from "../extensions/host";
import { scriptsApi, type Tuning } from "./api";

const SYNC = "sync";
/** Sync answers at once; a page that does not is not held on to for long. */
const TIMEOUT_MS = 10_000;

const subscribe = (listener: () => void) => extensionHost.subscribe(listener);
const syncRuns = () => extensionHost.runs(SYNC);

/** True while the Sync extension is installed, switched on and running. */
export function useSync(): boolean {
  return useSyncExternalStore(subscribe, syncRuns);
}

/**
 * Has Sync play the last made script, shaped with `tuning`, with the video in the player.
 * False if there is nothing to play (forgotten on lock) or Sync would not take it.
 */
export async function feel(tuning: Tuning): Promise<boolean> {
  const made = await scriptsApi.madeText(tuning);
  if (!made) return false;
  const answer = (await extensionHost.ask(SYNC, "preview", { name: made.name, text: made.text }, TIMEOUT_MS)) as { ok?: unknown } | null;
  return answer?.ok === true;
}

/** Back to the script attached to the video, if it has one. */
export async function stopFeeling(): Promise<void> {
  await extensionHost.ask(SYNC, "preview", null, TIMEOUT_MS).catch(() => {});
}
