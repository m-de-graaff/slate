// Scripts, as far as the app itself goes: marks on the videos of web pages that have one,
// making one from a library video's motion, and the Library's attached and kept scripts.
// Playing a script on a device is the Sync extension's work (see `feel.ts` for the one place
// the app hands it a script).

import { invoke } from "@tauri-apps/api/core";

/** The user's choices about marks, and the folder of their own scripts the marks come from. */
export type MarkPrefs = { folder: string; mark_pages: boolean; online: boolean };

/** Whether looking online is on, and whether EroScripts is searched (the user is signed in to it). */
export type OnlineStatus = { on: boolean; eroscripts: boolean; note: string | null };

export type Attached = { video: number; name: string; actions: number; duration_ms: number };

/** A script kept in the vault's own collection of scripts. */
export type KeptScript = { id: number; name: string; page: string | null; actions: number; duration_ms: number; added_at: number };

/** A script remembered for a web page. */
export type PageScript = { page: string; name: string; actions: number; duration_ms: number };

/** Part of a video frame, as shares of its width and height. */
export type Area = { x: number; y: number; width: number; height: number };

/** How a made script is shaped, each from 0 to 1. */
export type Tuning = { strength: number; detail: number; smoothness: number };

export const DEFAULT_TUNING: Tuning = { strength: 1, detail: 0.3, smoothness: 1 / 12 };

/** A made script shaped with some tuning: positions (0 to 100) at even steps, to draw. */
export type Shaped = { video: number; actions: number; graph: number[] };

/** A made script shaped with some tuning, as a `.funscript` file's text. */
export type MadeScript = { video: number; name: string; text: string };

/** A script being made from a library video's motion. */
export type MakeStatus = { video: number; state: "running" | "done" | "failed"; progress: number; error: string | null; actions: number };

/** The marks on the page a tab shows. */
export type PageMarks = {
  /** Video links on the page marked as having a script. */
  marked: number;
  /** True while the page shows only those. */
  only_marked: boolean;
  /** Video links seen on the page, and how many were looked up online. */
  links: number;
  checked: number;
  pending: number;
  /** Video links on pages are being marked. */
  marking: boolean;
  /** Looking online is on. */
  online: boolean;
};

export const scriptsApi = {
  marksPrefs: () => invoke<MarkPrefs>("marks_prefs"),
  setMarksPrefs: (prefs: MarkPrefs) => invoke<MarkPrefs>("marks_set_prefs", { prefs }),
  /** How many scripts the user's folder holds. */
  folderCount: () => invoke<number>("scripts_folder_count"),
  /** Looking the videos on a page up online, for marks: on or off, and EroScripts' sign-in. */
  onlineStatus: () => invoke<OnlineStatus>("script_online_status"),
  pageMarks: (tab: number) => invoke<PageMarks>("page_marks", { tab }),
  /** Shows only the marked videos on the tab's page, or all again. */
  pageMarksOnly: (tab: number, only: boolean) => invoke<PageMarks>("page_marks_only", { tab, only }),
  /** The script remembered for the tab's page, which can be saved with its video. */
  pageScript: (tab: number) => invoke<PageScript | null>("page_script", { tab }),
  scripts: () => invoke<Attached[]>("scripts_list"),
  attach: (video: number, name: string, text: string) => invoke<Attached | null>("script_attach", { video, name, text }),
  detach: (video: number) => invoke<void>("script_detach", { video }),
  /** Makes a script from the motion in `area` of the frame (shares from 0 to 1), or all of it. */
  make: (video: number, area?: Area) => invoke<MakeStatus>("script_make", { video, area: area ?? null }),
  /** The last made script shaped again; null once forgotten (on lock). */
  shape: (tuning: Tuning) => invoke<Shaped | null>("script_shape", { tuning }),
  /** The last made script as shaped, as text, without attaching it; null once forgotten. */
  madeText: (tuning: Tuning) => invoke<MadeScript | null>("script_made_text", { tuning }),
  /** Attaches the last made script as shaped. Its number of actions. */
  keep: (tuning: Tuning) => invoke<number>("script_keep", { tuning }),
  makeStatus: () => invoke<MakeStatus | null>("script_make_status"),
  makeCancel: () => invoke<void>("script_make_cancel"),
  kept: () => invoke<KeptScript[]>("scripts_kept"),
  deleteKept: (id: number) => invoke<void>("script_kept_delete", { id }),
  attachKept: (id: number, video: number) => invoke<boolean>("script_kept_attach", { id, video }),
  exportKept: (id: number) => invoke<string | null>("script_kept_export", { id }),
};
