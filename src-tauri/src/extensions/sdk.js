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
