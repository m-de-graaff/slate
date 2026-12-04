import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { checkPermissions, Format, requestPermissions, scan } from "@tauri-apps/plugin-barcode-scanner";

/** The desktop this phone is paired with. */
export type Desktop = { profile: string; address: string };

export type PhoneStatus = { vault: "none" | "locked" | "open"; desktop: Desktop | null };

/** A video of the desktop's library, or a copy kept on the phone, or both. */
export type PhoneVideo = {
  id: number;
  title: string;
  duration_ms: number;
  width: number;
  height: number;
  bytes: number;
  has_poster: boolean;
  /** A copy is on the phone: it plays without the desktop. */
  on_phone: boolean;
};

export type PhoneLibrary = {
  /** The desktop answered. When it did not, `videos` holds only the phone's copies. */
  reachable: boolean;
  videos: PhoneVideo[];
};

export type PhonePlaylist = { id: number; name: string; videos: number[] };

export type PhoneSettings = { lock_after_secs: number };

export type CopyProgress = { id: number; progress: number };

/** The commands the phone's screens call. See docs/plans/2026-12-05-phone-screens.md. */
export const phoneApi = {
  status: () => invoke<PhoneStatus>("phone_status"),
  create: (passcode: string) => invoke<void>("phone_create", { passcode }),
  /** False for a wrong passcode. */
  unlock: (passcode: string) => invoke<boolean>("phone_unlock", { passcode }),
  lock: () => invoke<void>("phone_lock"),
  /** Opens the camera; the QR code's text, or null if the user backed out. */
  scan: scanCode,
  pair: (code: string) => invoke<Desktop>("phone_pair", { code }),
  forget: () => invoke<void>("phone_forget"),
  videos: () => invoke<PhoneLibrary>("phone_videos"),
  playlists: () => invoke<PhonePlaylist[]>("phone_playlists"),
  keep: (id: number) => invoke<void>("phone_keep", { id }),
  drop: (id: number) => invoke<void>("phone_drop", { id }),
  deleteCopies: () => invoke<number>("phone_copies_delete"),
  settings: () => invoke<PhoneSettings>("phone_settings"),
  setSettings: (settings: PhoneSettings) => invoke<PhoneSettings>("phone_set_settings", { settings }),
  /** False if `old` is not the passcode. */
  changePasscode: (old: string, next: string) => invoke<boolean>("phone_change_passcode", { old, next }),
  onCopy: (handler: (progress: CopyProgress) => void): Promise<UnlistenFn> =>
    listen<CopyProgress>("phone-copy", (event) => handler(event.payload)),
};

// The app's private `media` scheme, as Android's WebView serves it (as on Windows).
export const phoneVideoUrl = (id: number) => `http://media.localhost/video/${id}`;
export const phonePosterUrl = (id: number) => `http://media.localhost/poster/${id}`;

/** The camera, through the barcode scanner plugin. Asks for the camera the first time. */
async function scanCode(): Promise<string | null> {
  if ((await checkPermissions()) !== "granted" && (await requestPermissions()) !== "granted") {
    throw new Error("The camera is not allowed. Paste the code instead, or allow the camera in Android's settings.");
  }
  try {
    const found = await scan({ windowed: false, formats: [Format.QRCode] });
    return found.content || null;
  } catch (e) {
    if (String(e).toLowerCase().includes("cancel")) return null;
    throw e;
  }
}
