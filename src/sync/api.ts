import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Device = { id: string; name: string; added_at: number; last_seen: number | null };

export type SharingStatus = {
  on: boolean;
  /** Where phones reach this PC, as `ip:port`, while phone access is on. */
  address: string | null;
  /** The pairing QR code as SVG markup, while a pairing is open. */
  qr: string | null;
  /** Seconds the pairing code still works. */
  pairing_left: number | null;
  devices: Device[];
};

export const syncApi = {
  status: () => invoke<SharingStatus>("sharing_status"),
  start: () => invoke<SharingStatus>("sharing_start"),
  stop: () => invoke<SharingStatus>("sharing_stop"),
  pair: () => invoke<SharingStatus>("sharing_pair"),
  removeDevice: (id: string) => invoke<SharingStatus>("devices_remove", { id }),
  onDevicesChanged: (handler: () => void): Promise<UnlistenFn> => listen("devices-changed", () => handler()),
};

/** "Just now", "5 minutes ago", "3 days ago", or "Never". */
export function lastSeenText(seconds: number | null, now = Date.now() / 1000): string {
  if (seconds === null) return "Never connected";
  const ago = Math.max(0, now - seconds);
  if (ago < 60) return "Seen just now";
  const units: [number, string][] = [
    [86400, "day"],
    [3600, "hour"],
    [60, "minute"],
  ];
  for (const [size, name] of units) {
    if (ago >= size) {
      const n = Math.floor(ago / size);
      return `Seen ${n} ${name}${n === 1 ? "" : "s"} ago`;
    }
  }
  return "Seen just now";
}
