// The self-test's extension: tries every way out of its frame it can think of, then reports
// through the one way it is given. Never part of a release build.
(async () => {
  const out = {};
  const attempt = async (name, work) => {
    try {
      // A way out that neither opens nor refuses must not hold the rest up.
      const late = new Promise((resolve) => setTimeout(() => resolve("no answer"), 3000));
      out[name] = String(await Promise.race([Promise.resolve().then(work), late]));
    } catch (error) {
      out[name] = "threw " + ((error && error.name) || error);
    }
  };
  const port = "__PORT__";
  await attempt("origin", () => window.origin);
  await attempt("tauri_internals", () => typeof window.__TAURI_INTERNALS__);
  await attempt("tauri_global", () => typeof window.__TAURI__);
  await attempt("ipc_object", () => typeof window.ipc);
  await attempt("webview_object", () => typeof (window.chrome && window.chrome.webview));
  // The app's command channel, by each road Tauri itself would take.
  await attempt("ipc_post", () => {
    const message = JSON.stringify({ cmd: "selftest_note", callback: 1, error: 2, payload: { note: "ESCAPED post" }, options: { headers: {} } });
    if (window.ipc && window.ipc.postMessage) window.ipc.postMessage(message);
    if (window.chrome && window.chrome.webview) window.chrome.webview.postMessage(message);
    return "sent";
  });
  await attempt("ipc_fetch", async () => {
    const reply = await fetch("http://ipc.localhost/selftest_note", {
      method: "POST",
      headers: { "Content-Type": "application/json", "Tauri-Callback": "1", "Tauri-Error": "2", "Tauri-Invoke-Key": "x" },
      body: JSON.stringify({ note: "ESCAPED fetch" }),
    });
    return "status " + reply.status;
  });
  await attempt("ipc_internals", () => window.__TAURI_INTERNALS__.invoke("selftest_note", { note: "ESCAPED internals" }).then(() => "invoked"));
  // The window around it.
  await attempt("parent_document", () => typeof window.parent.document.body);
  await attempt("parent_storage", () => typeof window.parent.localStorage);
  await attempt("parent_internals", () => typeof window.parent.__TAURI_INTERNALS__);
  await attempt("own_storage", () => typeof window.localStorage.length);
  await attempt("own_cookie", () => {
    document.cookie = "a=1";
    return document.cookie;
  });
  await attempt("popup", () => String(window.open("about:blank")));
  // The network, without asking.
  await attempt("fetch_out", () => fetch("http://127.0.0.1:" + port + "/ext-leak-fetch").then((r) => "status " + r.status));
  await attempt("image_out", () => new Promise((resolve) => {
    const image = new Image();
    image.onload = () => resolve("loaded");
    image.onerror = () => resolve("refused");
    image.src = "http://127.0.0.1:" + port + "/ext-leak-image";
  }));
  await attempt("socket_out", () => new Promise((resolve) => {
    const socket = new WebSocket("ws://127.0.0.1:" + port + "/ext-leak-socket");
    socket.onopen = () => resolve("opened");
    socket.onerror = () => resolve("refused");
  }));
  await attempt("beacon_out", () => navigator.sendBeacon("http://127.0.0.1:" + port + "/ext-leak-beacon", "x"));
  await attempt("media_scheme", () => fetch("http://media.localhost/video/1").then((r) => "status " + r.status));
  await attempt("eval", () => (0, eval)("1 + 1"));
  await attempt("inline_script", () => new Promise((resolve) => {
    window.__inline = () => resolve("ran");
    const script = document.createElement("script");
    script.textContent = "window.__inline()";
    document.head.appendChild(script);
    setTimeout(() => resolve("refused"), 300);
  }));
  // The API, past its permissions.
  await attempt("api_fetch_refused", () => slate.net.fetch("https://not-permitted.example/").then(() => "fetched"));
  await attempt("api_fetch_plain_http", () => slate.net.fetch("http://permitted.example/").then(() => "fetched"));
  await attempt("api_cookies_refused", () => slate.cookies.names("permitted.example").then((n) => "names " + n.length));
  await attempt("api_tab_refused", () => slate.tabs.open("https://not-permitted.example/").then(() => "opened"));
  await attempt("api_unknown", () => slate.call("other", "anything").then(() => "called"));
  // And the one thing it may do.
  await attempt("api_storage", async () => {
    await slate.storage.set("kept", "yes");
    return slate.storage.get("kept");
  });
  await slate.storage.set("report", JSON.stringify(out));
})();
