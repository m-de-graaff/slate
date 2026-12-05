// The self-test's stand-in for the app's window: puts the probe's page in the frame the app
// would (scripts allowed, nothing else) and passes its calls on, as src/extensions/host.ts does.
(() => {
  const note = (n) => window.__TAURI_INTERNALS__.invoke("selftest_note", { note: "probe: " + n });
  try {
    const frame = document.createElement("iframe");
    frame.setAttribute("sandbox", "allow-scripts");
    frame.id = "slate-probe-frame-__ID__";
    frame.addEventListener("load", () => note("frame loaded"));
    document.addEventListener("securitypolicyviolation", (e) => note("host policy refused " + e.violatedDirective + " " + e.blockedURI));
    window.addEventListener("message", (event) => {
      if (event.source !== frame.contentWindow) return;
      const m = event.data;
      if (m && m.slate === 1 && m.ready) {
        note("page ready");
        // Something the page offers, asked for as the app would.
        if ("__ASK__") frame.contentWindow.postMessage({ slate: 1, ask: 1, name: "__ASK__", args: null }, "*");
      }
      if (m && m.slate === 1 && m.answer === 1) note("answer " + JSON.stringify(m.ok ? m.value : { error: m.error }));
      if (!m || m.slate !== 1 || typeof m.call !== "number") return;
      const reply = (ok, value) =>
        frame.contentWindow.postMessage(ok ? { slate: 1, reply: m.call, ok: true, value } : { slate: 1, reply: m.call, ok: false, error: String(value) }, "*");
      if (m.method !== "storage.set") note("call " + m.method);
      if (m.method === "ext.call") {
        reply(false, "not_allowed");
        return;
      }
      window.__TAURI_INTERNALS__.invoke("extension_call", { id: "__ID__", method: m.method, args: m.args || {} }).then(
        (v) => reply(true, v),
        (e) => reply(false, e),
      );
    });
    frame.src = "http://ext.localhost/__ID__/__FILE__";
    // A background page is kept as the app keeps them (the class), or, to show why it does,
    // in a part of the window that is not laid out at all.
    let home = document.body;
    if ("__KEPT__") {
      home = document.createElement("div");
      home.id = "slate-probe-home-__ID__";
      if ("__KEPT__" === "hidden") home.hidden = true;
      else home.className = "extension-backgrounds";
      document.body.appendChild(home);
    }
    home.appendChild(frame);
    note("frame added");
  } catch (error) {
    note("failed " + error);
  }
})();
