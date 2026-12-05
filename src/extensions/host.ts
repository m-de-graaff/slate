// The app's side of the extension API. Extension pages run in sandboxed frames and can only
// post messages; this takes them in, passes each call to the backend under the id of the
// frame it came from (never an id the page claims), and carries calls between extensions.
//
// The backend checks every call against the extension's permissions. Nothing here is the
// security boundary; what this adds is routing.

import { listen } from "@tauri-apps/api/event";
import { extensionsApi, type Manifest } from "./api";

type Backend = (id: string, method: string, args: unknown) => Promise<unknown>;

/** The part of a frame's window this needs: somewhere to post to. */
export type FrameWindow = { postMessage: (message: unknown, targetOrigin: string) => void };

type Frame = {
  manifest: Manifest;
  background: boolean;
  /** The page's scripts have run and made their offers. */
  ready: boolean;
  whenReady: (() => void)[];
  /** Told how tall the page inside is, when it says. */
  onHeight?: (height: number) => void;
};

/** How an extension's toolbar button looks. */
export type ButtonState = { active: boolean; dot: boolean; title: string };

/** What extensions show in the app's window: whose bar is open, and each one's button. */
export type ExtensionUi = { bar: string | null; buttons: Record<string, ButtonState> };

/** One provider's answer to a question asked by kind. */
export type KindAnswer = { extension: string; ok: boolean; value: unknown; error?: string };

type Pending = { window: FrameWindow; resolve: (value: unknown) => void; reject: (error: Error) => void; timer: ReturnType<typeof setTimeout> };

/** How long a call into an extension may take. Lookups online wait on slow sites. */
const ASK_TIMEOUT_MS = 90_000;
const READY_TIMEOUT_MS = 10_000;
/** A tooltip, not a page of text. */
const TITLE_MAX = 200;

export class ExtensionHost {
  private frames = new Map<FrameWindow, Frame>();
  private pending = new Map<number, Pending>();
  private next = 1;
  private listeners = new Set<() => void>();
  // Replaced, never changed in place: React compares what `ui` returns to know what to redraw.
  private shown: ExtensionUi = { bar: null, buttons: {} };

  constructor(
    private backend: Backend,
    /** A page opened a tab: the app shows it. */
    private onTabOpened: () => void = () => {},
    /** A page asked for its extension's settings: the app shows them. */
    private onSettings: (id: string) => void = () => {},
  ) {}

  /**
   * Lets the host know the frame showing a page of `manifest`'s extension. Returns the undo.
   * An extension can have several frames at once: its background page, its bar, its strip in
   * the player, its settings. Each is known by its own window.
   */
  attach(window: FrameWindow, manifest: Manifest, background: boolean, onHeight?: (height: number) => void): () => void {
    this.frames.set(window, { manifest, background, ready: false, whenReady: [], onHeight });
    this.changed();
    return () => {
      this.frames.delete(window);
      for (const [n, pending] of this.pending) {
        if (pending.window === window) {
          this.pending.delete(n);
          clearTimeout(pending.timer);
          pending.reject(new Error("not_running"));
        }
      }
      // The button belongs to the running extension: switched off or removed, it starts over.
      if (manifest.id in this.shown.buttons && this.windowsOf(manifest.id).length === 0) {
        const { [manifest.id]: _gone, ...buttons } = this.shown.buttons;
        this.shown = { ...this.shown, buttons };
      }
      this.changed();
    };
  }

  /**
   * Runs `listener` whenever a frame comes or goes, a background page becomes ready, or what
   * `ui` returns changes.
   */
  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private changed() {
    for (const listener of this.listeners) listener();
  }

  /** Whose bar is open and how each button looks. The same object until one of them changes. */
  ui(): ExtensionUi {
    return this.shown;
  }

  /** Opens the bar of extension `id`, in place of any other, or closes whichever is open. */
  setBar(id: string | null): void {
    if (this.shown.bar === id) return;
    this.shown = { ...this.shown, bar: id };
    this.changed();
  }

  /** The app has something to say to extension `id`: every page of it hears, and no other. */
  event(id: string, name: string, data: unknown): void {
    for (const window of this.windowsOf(id)) window.postMessage({ slate: 1, event: name, data: data ?? null }, "*");
  }

  private windowsOf(id: string): FrameWindow[] {
    const windows: FrameWindow[] = [];
    for (const [window, frame] of this.frames) {
      if (frame.manifest.id === id) windows.push(window);
    }
    return windows;
  }

  /** Ids of running extensions whose background page offers things of `kind`. */
  providers(kind: string): string[] {
    const ids: string[] = [];
    for (const frame of this.frames.values()) {
      if (frame.background && frame.manifest.provides.includes(kind) && !ids.includes(frame.manifest.id)) ids.push(frame.manifest.id);
    }
    return ids;
  }

  /** The sites extension `id` may reach: the hosts of its `net:` permissions. */
  netHosts(id: string): string[] {
    for (const frame of this.frames.values()) {
      if (frame.manifest.id === id) return frame.manifest.permissions.filter((p) => p.startsWith("net:")).map((p) => p.slice(4));
    }
    return [];
  }

  private background(id: string): [FrameWindow, Frame] | null {
    for (const entry of this.frames) {
      if (entry[1].background && entry[1].manifest.id === id) return entry;
    }
    return null;
  }

  /** Calls what extension `id`'s background page offers as `name`. */
  ask(id: string, name: string, args: unknown, timeoutMs = ASK_TIMEOUT_MS): Promise<unknown> {
    const found = this.background(id);
    if (!found) return Promise.reject(new Error("not_running"));
    const [window, frame] = found;
    return new Promise((resolve, reject) => {
      const n = this.next++;
      const timer = setTimeout(() => {
        this.pending.delete(n);
        reject(new Error("timed_out"));
      }, timeoutMs);
      this.pending.set(n, { window, resolve, reject, timer });
      const post = () => window.postMessage({ slate: 1, ask: n, name, args }, "*");
      if (frame.ready) {
        post();
      } else {
        frame.whenReady.push(post);
        // A page that never loads must not hold a caller for the whole timeout.
        setTimeout(() => {
          if (!frame.ready && this.pending.delete(n)) {
            clearTimeout(timer);
            reject(new Error("not_running"));
          }
        }, Math.min(READY_TIMEOUT_MS, timeoutMs));
      }
    });
  }

  /** A message arrived at the app's window. Anything not from a known frame is ignored. */
  handle(event: { source: unknown; data: unknown }): void {
    const window = event.source as FrameWindow | null;
    const frame = window ? this.frames.get(window) : undefined;
    if (!window || !frame) return;
    const message = event.data as Record<string, unknown> | null;
    if (!message || typeof message !== "object" || message.slate !== 1) return;

    if (message.ready === true) {
      if (frame.ready) return;
      frame.ready = true;
      for (const post of frame.whenReady.splice(0)) post();
      this.changed();
    } else if (typeof message.height === "number") {
      // Within reason: a page cannot make the screen around it endless.
      if (Number.isFinite(message.height)) frame.onHeight?.(Math.min(Math.max(Math.ceil(message.height), 40), 4000));
    } else if (typeof message.answer === "number") {
      const pending = this.pending.get(message.answer);
      // Only the frame that was asked may answer.
      if (!pending || pending.window !== window) return;
      this.pending.delete(message.answer);
      clearTimeout(pending.timer);
      if (message.ok === true) pending.resolve(message.value ?? null);
      else pending.reject(new Error(typeof message.error === "string" ? message.error : "failed"));
    } else if (typeof message.call === "number" && typeof message.method === "string") {
      const n = message.call;
      this.call(window, frame, message.method, message.args).then(
        (value) => window.postMessage({ slate: 1, reply: n, ok: true, value: value ?? null }, "*"),
        (error: unknown) => window.postMessage({ slate: 1, reply: n, ok: false, error: errorCode(error) }, "*"),
      );
    }
  }

  private async call(window: FrameWindow, frame: Frame, method: string, args: unknown): Promise<unknown> {
    const id = frame.manifest.id;
    if (method === "ext.call") {
      const asked = (args ?? {}) as { extension?: unknown; name?: unknown; args?: unknown };
      if (typeof asked.extension !== "string" || typeof asked.name !== "string") throw new Error("not_allowed");
      // Only what it said it needs, which the user saw when installing it; or itself, which
      // is how a bar or a settings page reaches its own background page.
      if (asked.extension !== id && !frame.manifest.needs.includes(asked.extension)) throw new Error("not_allowed");
      return this.ask(asked.extension, asked.name, asked.args ?? null);
    }
    if (method === "ext.tell") {
      const told = (args ?? {}) as { name?: unknown; data?: unknown };
      if (typeof told.name !== "string") throw new Error("not_allowed");
      for (const other of this.windowsOf(id)) {
        if (other !== window) other.postMessage({ slate: 1, event: told.name, data: told.data ?? null }, "*");
      }
      return null;
    }
    if (method === "ext.ask") {
      const asked = (args ?? {}) as { kind?: unknown; name?: unknown; args?: unknown };
      const { kind, name } = asked;
      if (typeof kind !== "string" || typeof name !== "string") throw new Error("not_allowed");
      // Only the kinds it said it uses, which the user saw when installing it.
      if (!(frame.manifest.uses ?? []).includes(kind)) throw new Error("not_allowed");
      // One provider failing, or being slow to fail, costs the others nothing.
      return Promise.all(
        this.providers(kind).map(
          (extension): Promise<KindAnswer> =>
            this.ask(extension, name, asked.args ?? null).then(
              (value) => ({ extension, ok: true, value }),
              (error: unknown) => ({ extension, ok: false, value: null, error: errorCode(error) }),
            ),
        ),
      );
    }
    if (method === "ui.settings") {
      // Its own settings only, and only if it has a page of them to show.
      if (!frame.manifest.entries.settings) throw new Error("not_allowed");
      this.onSettings(id);
      return null;
    }
    if (method === "ui.button" || method === "ui.bar") {
      // The button and the bar come with a `bar` entry; without one there is nowhere to show them.
      if (!frame.manifest.entries.bar) throw new Error("not_allowed");
      if (method === "ui.bar") {
        const open = (args as { open?: unknown } | null)?.open === true;
        // Closing is only for its own bar: another extension's stays as the user left it.
        if (open) this.setBar(id);
        else if (this.shown.bar === id) this.setBar(null);
        return null;
      }
      const wanted = (args ?? {}) as { active?: unknown; dot?: unknown; title?: unknown };
      const now = this.shown.buttons[id] ?? { active: false, dot: false, title: "" };
      // What the page leaves out stays as it was, so it can set the dot without knowing the rest.
      const next: ButtonState = {
        active: typeof wanted.active === "boolean" ? wanted.active : now.active,
        dot: typeof wanted.dot === "boolean" ? wanted.dot : now.dot,
        title: typeof wanted.title === "string" ? wanted.title.slice(0, TITLE_MAX) : now.title,
      };
      if (next.active !== now.active || next.dot !== now.dot || next.title !== now.title || !(id in this.shown.buttons)) {
        this.shown = { ...this.shown, buttons: { ...this.shown.buttons, [id]: next } };
        this.changed();
      }
      return null;
    }
    const value = await this.backend(id, method, args ?? {});
    if (method === "tabs.open") this.onTabOpened();
    return value;
  }
}

function errorCode(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return "failed";
}

let tabOpened: () => void = () => {};
let settingsAsked: (id: string) => void = () => {};

/** The one host of the app's window. */
export const extensionHost = new ExtensionHost(
  (id, method, args) => extensionsApi.call(id, method, args),
  () => tabOpened(),
  (id) => settingsAsked(id),
);

/**
 * Passes what the app tells extensions (a device found, where the video is) on to their
 * pages, for as long as the browser screen is up. Returns the undo.
 */
export function followAppEvents(): () => void {
  let stopped = false;
  let unlisten: (() => void) | undefined;
  void listen<{ id?: unknown; name?: unknown; data?: unknown } | null>("extension-event", ({ payload }) => {
    if (typeof payload?.id === "string" && typeof payload.name === "string") extensionHost.event(payload.id, payload.name, payload.data);
  })
    .then((stop) => (stopped ? stop() : (unlisten = stop)))
    .catch(() => {});
  return () => {
    stopped = true;
    unlisten?.();
  };
}

/** What to do when an extension's page asks for its settings: the browser screen opens Settings there. */
export function onExtensionSettings(handler: (id: string) => void): () => void {
  settingsAsked = handler;
  return () => {
    if (settingsAsked === handler) settingsAsked = () => {};
  };
}

/** What to do when an extension opens a tab: the browser screen brings the page in front. */
export function onExtensionTab(handler: () => void): () => void {
  tabOpened = handler;
  return () => {
    if (tabOpened === handler) tabOpened = () => {};
  };
}
