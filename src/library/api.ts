import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Video = {
  id: number;
  title: string;
  page_url: string;
  site: string;
  duration_ms: number;
  width: number;
  height: number;
  bytes: number;
  added_at: number;
  has_thumb: boolean;
};

export type Playlist = { id: number; name: string; videos: number[] };

export const libraryApi = {
  videos: () => invoke<Video[]>("library_videos"),
  rename: (id: number, title: string) => invoke<Video[]>("library_rename", { id, title }),
  remove: (id: number) => invoke<Video[]>("library_delete", { id }),
  playlists: () => invoke<Playlist[]>("playlists_list"),
  createPlaylist: (name: string) => invoke<Playlist[]>("playlist_create", { name }),
  renamePlaylist: (id: number, name: string) => invoke<Playlist[]>("playlist_rename", { id, name }),
  deletePlaylist: (id: number) => invoke<Playlist[]>("playlist_delete", { id }),
  addToPlaylist: (id: number, video: number) => invoke<Playlist[]>("playlist_add", { id, video }),
  removeFromPlaylist: (id: number, video: number) => invoke<Playlist[]>("playlist_remove", { id, video }),
  moveInPlaylist: (id: number, video: number, to: number) => invoke<Playlist[]>("playlist_move", { id, video, to }),
  setPlaying: (playing: boolean) => invoke<void>("library_set_playing", { playing }),
  onChanged: (handler: () => void): Promise<UnlistenFn> => listen("library-changed", () => handler()),
};

// The app's private `media` scheme, as WebView2 on Windows serves it.
export const videoUrl = (id: number) => `http://media.localhost/video/${id}`;
export const posterUrl = (id: number) => `http://media.localhost/poster/${id}`;

export function formatDuration(ms: number): string {
  const total = Math.round(ms / 1000);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = String(total % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}
