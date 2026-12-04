// The app's side of the extension API. Extension pages run in sandboxed frames and can only
// post messages; this takes them in, passes each call to the backend under the id of the
// frame it came from (never an id the page claims), and carries calls between extensions.
//
// The backend checks every call against the extension's permissions. Nothing here is the
// security boundary; what this adds is routing.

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

type Pending = { window: FrameWindow; resolve: (value: unknown) => void; reject: (error: Error) => void; timer: ReturnType<typeof setTimeout> };

/** How long a call into an extension may take. Lookups online wait on slow sites. */
const ASK_TIMEOUT_MS = 90_000;
const READY_TIMEOUT_MS = 10_000;

export class ExtensionHost {
  private frames = new Map<FrameWindow, Frame>();
  private pending = new Map<number, Pending>();
  private next = 1;
  private listeners = new Set<() => void>();

  constructor(
    private backend: Backend,
    /** A page opened a tab: the app shows it. */
    private onTabOpened: () => void = () => {},
  ) {}

  /** Lets the host know the frame showing a page of `manifest`'s extension. Returns the undo. */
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
      this.changed();
    };
  }

  /** Runs `listener` whenever a frame comes or goes, or a background page becomes ready. */
  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private changed() {
    for (const listener of this.listeners) listener();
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
      this.call(frame, message.method, message.args).then(
        (value) => window.postMessage({ slate: 1, reply: n, ok: true, value: value ?? null }, "*"),
        (error: unknown) => window.postMessage({ slate: 1, reply: n, ok: false, error: errorCode(error) }, "*"),
      );
    }
  }

  private async call(frame: Frame, method: string, args: unknown): Promise<unknown> {
    const id = frame.manifest.id;
    if (method === "ext.call") {
      const asked = (args ?? {}) as { extension?: unknown; name?: unknown; args?: unknown };
      if (typeof asked.extension !== "string" || typeof asked.name !== "string") throw new Error("not_allowed");
      // Only what it said it needs, which the user saw when installing it.
      if (!frame.manifest.needs.includes(asked.extension)) throw new Error("not_allowed");
      return this.ask(asked.extension, asked.name, asked.args ?? null);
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

/** The one host of the app's window. */
export const extensionHost = new ExtensionHost(
  (id, method, args) => extensionsApi.call(id, method, args),
  () => tabOpened(),
);

/** What to do when an extension opens a tab: the browser screen brings the page in front. */
export function onExtensionTab(handler: () => void): () => void {
  tabOpened = handler;
  return () => {
    if (tabOpened === handler) tabOpened = () => {};
  };
}
