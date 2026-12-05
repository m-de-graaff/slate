// The extension side of Slate's extension API. Served by Slate as /_slate/sdk.js and loaded
// by every extension page before its own script. The page is sandboxed: this talks to
// Slate's window by message, and Slate checks every call against the extension's permissions.
(() => {
  "use strict";
  const host = window.parent;
  const id = location.pathname.split("/")[1] || "";
  let next = 1;
  const waiting = new Map();
  const offers = new Map();
  const heard = new Map();
  const send = (message) => host.postMessage({ slate: 1, ...message }, "*");

  window.addEventListener("message", (event) => {
    if (event.source !== host) return;
    const message = event.data;
    if (!message || message.slate !== 1) return;
    if (typeof message.reply === "number") {
      const pending = waiting.get(message.reply);
      if (!pending) return;
      waiting.delete(message.reply);
      if (message.ok) pending.resolve(message.value);
      else pending.reject(new Error(String(message.error || "failed")));
    } else if (typeof message.event === "string") {
      for (const handler of heard.get(message.event) || []) {
        try {
          handler(message.data);
        } catch (error) {
          console.error(error);
        }
      }
    } else if (typeof message.ask === "number") {
      const offer = offers.get(message.name);
      Promise.resolve()
        .then(() => {
          if (!offer) throw new Error("not_offered");
          return offer(message.args);
        })
        .then(
          (value) => send({ answer: message.ask, ok: true, value: value === undefined ? null : value }),
          (error) => send({ answer: message.ask, ok: false, error: String((error && error.message) || error) }),
        );
    }
  });

  const call = (method, args) =>
    new Promise((resolve, reject) => {
      const n = next++;
      waiting.set(n, { resolve, reject });
      send({ call: n, method, args: args === undefined ? {} : args });
    });

  const slate = {
    platform: "__PLATFORM__",
    id,
    storage: {
      get: (key) => call("storage.get", { key }),
      set: (key, value) => call("storage.set", { key, value }),
      remove: (key) => call("storage.remove", { key }),
      keys: () => call("storage.keys"),
    },
    net: { fetch: (url, options) => call("net.fetch", { url, ...(options || {}) }) },
    cookies: { names: (host) => call("cookies.names", { host }) },
    tabs: { open: (url) => call("tabs.open", { url }) },
    // The app's own clock, in milliseconds.
    time: { now: () => call("time.now") },
    bluetooth: {
      scan: (seconds) => call("bluetooth.scan", { seconds: seconds === undefined ? 30 : seconds }),
      connect: (id, link) => call("bluetooth.connect", { id, ...link }),
      write: (id, bytes) => call("bluetooth.write", { id, bytes: Array.from(bytes) }),
      disconnect: (id) => call("bluetooth.disconnect", { id }),
      stopScan: () => call("bluetooth.stopScan"),
      status: () => call("bluetooth.status"),
    },
    video: { current: () => call("video.current"), follow: (on) => call("video.follow", { on: Boolean(on) }), watch: (tab) => call("video.watch", { tab: tab === undefined ? null : tab }) },
    socket: {
      open: (address) => call("socket.open", { address }),
      send: (socket, text) => call("socket.send", { socket, text }),
      close: (socket) => call("socket.close", { socket }),
    },
    stored: {
      forVideo: (video) => call("stored.forVideo", { video }),
      attachToVideo: (video, name, text) => call("stored.attachToVideo", { video, name, text }),
      detachFromVideo: (video) => call("stored.detachFromVideo", { video }),
      forPage: (page) => call("stored.forPage", { page }),
      attachToPage: (page, name, text) => call("stored.attachToPage", { page, name, text }),
      detachFromPage: (page) => call("stored.detachFromPage", { page }),
      attached: () => call("stored.attached"),
      kept: () => call("stored.kept"),
      keep: (name, page, text) => call("stored.keep", { name, page: page === undefined ? null : page, text }),
      keptText: (id) => call("stored.keptText", { id }),
      forget: (id) => call("stored.forget", { id }),
      save: (name, text) => call("stored.save", { name, text }),
      formerSettings: () => call("stored.formerSettings"),
    },
    files: { list: (folder) => call("files.list", { folder }), read: (folder, path) => call("files.read", { folder, path }), expect: (seconds) => call("files.expect", { seconds: seconds === undefined ? 0 : seconds }) },
    // Answered by the app's window, not by the app behind it.
    ui: { button: (state) => call("ui.button", state || {}), bar: (open) => call("ui.bar", { open: Boolean(open) }), settings: () => call("ui.settings") },
    on: (name, handler) => {
      const key = String(name);
      if (!heard.has(key)) heard.set(key, []);
      heard.get(key).push(handler);
    },
    tell: (name, data) => call("ext.tell", { name, data: data === undefined ? null : data }),
    ask: (kind, name, args) => call("ext.ask", { kind, name, args: args === undefined ? null : args }),
    provide: (name, handler) => {
      offers.set(String(name), handler);
    },
    call: (extension, name, args) => call("ext.call", { extension, name, args: args === undefined ? null : args }),
  };
  Object.freeze(slate.storage);
  Object.freeze(slate.net);
  Object.freeze(slate.cookies);
  Object.freeze(slate.tabs);
  Object.freeze(slate.time);
  for (const part of ["bluetooth", "video", "socket", "stored", "files", "ui"]) Object.freeze(slate[part]);
  Object.defineProperty(window, "slate", { value: Object.freeze(slate), writable: false, configurable: false });

  // Once the page's own scripts have run and made their offers.
  window.addEventListener("load", () => {
    send({ ready: true });
    // How tall the page is, so a frame set among other content can fit it.
    if (typeof ResizeObserver === "function") {
      new ResizeObserver(() => send({ height: document.documentElement.scrollHeight })).observe(document.documentElement);
    }
  });
})();
