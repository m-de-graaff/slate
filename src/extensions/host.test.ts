import { expect, test, vi } from "vitest";
import type { Manifest } from "./api";
import { ExtensionHost, extensionHost, followAppEvents } from "./host";

const tauri = vi.hoisted(() => {
  const unlisten = vi.fn();
  return { unlisten, listen: vi.fn(async (_name: string, _handler: unknown) => unlisten) };
});

vi.mock("@tauri-apps/api/event", () => ({ listen: tauri.listen }));

function manifest(id: string, extra: Partial<Manifest> = {}): Manifest {
  return { manifest: 1, id, name: id, version: "1", description: "", permissions: [], needs: [], provides: [], entries: {}, ...extra };
}

function frame() {
  return { postMessage: vi.fn() };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

test("a call is passed on under the id of the frame it came from, whatever the page claims", async () => {
  const backend = vi.fn().mockResolvedValue("value");
  const host = new ExtensionHost(backend);
  const page = frame();
  host.attach(page, manifest("probe"), false);
  host.handle({ source: page, data: { slate: 1, call: 7, method: "storage.get", args: { key: "k", id: "other" }, id: "other" } });
  await settle();
  expect(backend).toHaveBeenCalledWith("probe", "storage.get", { key: "k", id: "other" });
  expect(page.postMessage).toHaveBeenCalledWith({ slate: 1, reply: 7, ok: true, value: "value" }, "*");
});

test("a refusal from the backend reaches the page as its code", async () => {
  const host = new ExtensionHost(vi.fn().mockRejectedValue("not_allowed"));
  const page = frame();
  host.attach(page, manifest("probe"), false);
  host.handle({ source: page, data: { slate: 1, call: 1, method: "net.fetch", args: { url: "https://evil.example/" } } });
  await settle();
  expect(page.postMessage).toHaveBeenCalledWith({ slate: 1, reply: 1, ok: false, error: "not_allowed" }, "*");
});

test("messages from windows the host does not know are ignored", async () => {
  const backend = vi.fn();
  const host = new ExtensionHost(backend);
  const page = frame();
  host.attach(page, manifest("probe"), false);
  const stranger = frame();
  host.handle({ source: stranger, data: { slate: 1, call: 1, method: "storage.get", args: {} } });
  host.handle({ source: null, data: { slate: 1, call: 1, method: "storage.get", args: {} } });
  host.handle({ source: page, data: "not a message" });
  host.handle({ source: page, data: { slate: 2, call: 1, method: "storage.get" } });
  await settle();
  expect(backend).not.toHaveBeenCalled();
  expect(stranger.postMessage).not.toHaveBeenCalled();
});

test("a frame that is gone is no longer served", async () => {
  const backend = vi.fn();
  const host = new ExtensionHost(backend);
  const page = frame();
  const detach = host.attach(page, manifest("probe"), false);
  detach();
  host.handle({ source: page, data: { slate: 1, call: 1, method: "storage.get", args: {} } });
  await settle();
  expect(backend).not.toHaveBeenCalled();
});

test("the app asks a background page, once it is ready, and gets its answer", async () => {
  const host = new ExtensionHost(vi.fn());
  const background = frame();
  host.attach(background, manifest("finder", { provides: ["scripts"] }), true);
  expect(host.providers("scripts")).toEqual(["finder"]);
  const answer = host.ask("finder", "scripts.find", { title: "t" });
  expect(background.postMessage).not.toHaveBeenCalled();
  host.handle({ source: background, data: { slate: 1, ready: true } });
  expect(background.postMessage).toHaveBeenCalledTimes(1);
  const [sent] = background.postMessage.mock.calls[0];
  expect(sent).toMatchObject({ slate: 1, name: "scripts.find", args: { title: "t" } });
  host.handle({ source: background, data: { slate: 1, answer: sent.ask, ok: true, value: [1, 2] } });
  await expect(answer).resolves.toEqual([1, 2]);
});

test("an extension runs while its background page is up, whatever other pages it shows", () => {
  const host = new ExtensionHost(vi.fn());
  const heard = vi.fn();
  host.subscribe(heard);
  expect(host.runs("sync")).toBe(false);
  const bar = frame();
  host.attach(bar, manifest("sync"), false);
  expect(host.runs("sync")).toBe(false);
  const background = frame();
  const detach = host.attach(background, manifest("sync"), true);
  expect(host.runs("sync")).toBe(true);
  expect(host.runs("finder")).toBe(false);
  heard.mockClear();
  detach();
  expect(host.runs("sync")).toBe(false);
  expect(heard).toHaveBeenCalled();
});

test("only the frame that was asked may answer", async () => {
  const host = new ExtensionHost(vi.fn());
  const background = frame();
  const other = frame();
  host.attach(background, manifest("finder"), true);
  host.attach(other, manifest("other"), true);
  host.handle({ source: background, data: { slate: 1, ready: true } });
  const answer = host.ask("finder", "x", null);
  const [sent] = background.postMessage.mock.calls[0];
  host.handle({ source: other, data: { slate: 1, answer: sent.ask, ok: true, value: "forged" } });
  host.handle({ source: background, data: { slate: 1, answer: sent.ask, ok: true, value: "real" } });
  await expect(answer).resolves.toBe("real");
});

test("asking an extension that is not running fails at once, and so does one that goes away", async () => {
  const host = new ExtensionHost(vi.fn());
  await expect(host.ask("absent", "x", null)).rejects.toThrow("not_running");
  const view = frame();
  host.attach(view, manifest("finder"), false);
  await expect(host.ask("finder", "x", null)).rejects.toThrow("not_running");
  const background = frame();
  const detach = host.attach(background, manifest("gone"), true);
  host.handle({ source: background, data: { slate: 1, ready: true } });
  const answer = host.ask("gone", "x", null);
  detach();
  await expect(answer).rejects.toThrow("not_running");
});

test("an extension may call only the extensions it needs", async () => {
  const host = new ExtensionHost(vi.fn());
  const sync = frame();
  const finder = frame();
  const stranger = frame();
  host.attach(sync, manifest("sync"), true);
  host.attach(finder, manifest("finder", { needs: ["sync"] }), true);
  host.attach(stranger, manifest("stranger"), true);
  host.handle({ source: sync, data: { slate: 1, ready: true } });

  host.handle({ source: stranger, data: { slate: 1, call: 1, method: "ext.call", args: { extension: "sync", name: "play", args: 1 } } });
  await settle();
  expect(stranger.postMessage).toHaveBeenCalledWith({ slate: 1, reply: 1, ok: false, error: "not_allowed" }, "*");
  expect(sync.postMessage).not.toHaveBeenCalled();

  host.handle({ source: finder, data: { slate: 1, call: 2, method: "ext.call", args: { extension: "sync", name: "play", args: 1 } } });
  await settle();
  const [sent] = sync.postMessage.mock.calls[0];
  expect(sent).toMatchObject({ name: "play", args: 1 });
  host.handle({ source: sync, data: { slate: 1, answer: sent.ask, ok: true, value: "played" } });
  await settle();
  expect(finder.postMessage).toHaveBeenCalledWith({ slate: 1, reply: 2, ok: true, value: "played" }, "*");
});

test("opening a tab tells the app, so the page comes in front", async () => {
  const opened = vi.fn();
  const host = new ExtensionHost(vi.fn().mockResolvedValue(null), opened);
  const page = frame();
  host.attach(page, manifest("probe"), false);
  host.handle({ source: page, data: { slate: 1, call: 1, method: "tabs.open", args: { url: "https://example.com/" } } });
  await settle();
  expect(opened).toHaveBeenCalledTimes(1);
});

test("an event from the app reaches every page of that extension, and no other", () => {
  const host = new ExtensionHost(vi.fn());
  const background = frame();
  const bar = frame();
  const other = frame();
  host.attach(background, manifest("sync"), true);
  host.attach(bar, manifest("sync"), false);
  host.attach(other, manifest("finder"), true);
  host.event("sync", "bluetooth.found", { id: "d1", name: "Handy" });
  const sent = [{ slate: 1, event: "bluetooth.found", data: { id: "d1", name: "Handy" } }, "*"];
  expect(background.postMessage).toHaveBeenCalledWith(...sent);
  expect(bar.postMessage).toHaveBeenCalledWith(...sent);
  expect(other.postMessage).not.toHaveBeenCalled();
});

test("the app's events are heard from Tauri and passed on by extension id", async () => {
  const page = frame();
  const detach = extensionHost.attach(page, manifest("sync"), true);
  const stop = followAppEvents();
  await settle();
  expect(tauri.listen).toHaveBeenCalledWith("extension-event", expect.any(Function));
  const heard = tauri.listen.mock.calls[0][1] as (event: { payload: unknown }) => void;
  heard({ payload: { id: "sync", name: "video.changed", data: null } });
  heard({ payload: { id: "absent", name: "video.changed", data: null } });
  heard({ payload: { name: "no id" } });
  expect(page.postMessage).toHaveBeenCalledTimes(1);
  expect(page.postMessage).toHaveBeenCalledWith({ slate: 1, event: "video.changed", data: null }, "*");
  stop();
  expect(tauri.unlisten).toHaveBeenCalledTimes(1);
  detach();
});

test("a page tells the extension's other pages, not itself and not other extensions", async () => {
  const backend = vi.fn();
  const host = new ExtensionHost(backend);
  const background = frame();
  const bar = frame();
  const strip = frame();
  const other = frame();
  host.attach(background, manifest("sync"), true);
  host.attach(bar, manifest("sync"), false);
  host.attach(strip, manifest("sync"), false);
  host.attach(other, manifest("finder"), true);
  host.handle({ source: bar, data: { slate: 1, call: 3, method: "ext.tell", args: { name: "paused", data: { by: "bar" } } } });
  await settle();
  const sent = [{ slate: 1, event: "paused", data: { by: "bar" } }, "*"];
  expect(background.postMessage).toHaveBeenCalledWith(...sent);
  expect(strip.postMessage).toHaveBeenCalledWith(...sent);
  expect(other.postMessage).not.toHaveBeenCalled();
  expect(bar.postMessage).toHaveBeenCalledTimes(1);
  expect(bar.postMessage).toHaveBeenCalledWith({ slate: 1, reply: 3, ok: true, value: null }, "*");
  expect(backend).not.toHaveBeenCalled();
});

test("a page may call its own extension's background page", async () => {
  const host = new ExtensionHost(vi.fn());
  const background = frame();
  const bar = frame();
  host.attach(background, manifest("sync"), true);
  host.attach(bar, manifest("sync"), false);
  host.handle({ source: background, data: { slate: 1, ready: true } });
  host.handle({ source: bar, data: { slate: 1, call: 1, method: "ext.call", args: { extension: "sync", name: "status", args: null } } });
  await settle();
  const [sent] = background.postMessage.mock.calls[0];
  expect(sent).toMatchObject({ name: "status", args: null });
  host.handle({ source: background, data: { slate: 1, answer: sent.ask, ok: true, value: "idle" } });
  await settle();
  expect(bar.postMessage).toHaveBeenCalledWith({ slate: 1, reply: 1, ok: true, value: "idle" }, "*");
});

test("asking by kind needs the kind under uses, and gets one answer per provider, failed or not", async () => {
  const host = new ExtensionHost(vi.fn());
  const sync = frame();
  const finder = frame();
  const broken = frame();
  const bystander = frame();
  const stranger = frame();
  host.attach(sync, manifest("sync", { uses: ["scripts"] }), true);
  host.attach(finder, manifest("finder", { provides: ["scripts"] }), true);
  host.attach(broken, manifest("broken", { provides: ["scripts"] }), true);
  host.attach(bystander, manifest("bystander", { provides: ["themes"] }), true);
  host.attach(stranger, manifest("stranger"), true);
  for (const page of [finder, broken, bystander]) host.handle({ source: page, data: { slate: 1, ready: true } });

  host.handle({ source: stranger, data: { slate: 1, call: 1, method: "ext.ask", args: { kind: "scripts", name: "scripts.find", args: { title: "t" } } } });
  await settle();
  expect(stranger.postMessage).toHaveBeenCalledWith({ slate: 1, reply: 1, ok: false, error: "not_allowed" }, "*");
  expect(finder.postMessage).not.toHaveBeenCalled();

  host.handle({ source: sync, data: { slate: 1, call: 2, method: "ext.ask", args: { kind: "scripts", name: "scripts.find", args: { title: "t" } } } });
  await settle();
  expect(bystander.postMessage).not.toHaveBeenCalled();
  const [toFinder] = finder.postMessage.mock.calls[0];
  const [toBroken] = broken.postMessage.mock.calls[0];
  expect(toFinder).toMatchObject({ name: "scripts.find", args: { title: "t" } });
  host.handle({ source: finder, data: { slate: 1, answer: toFinder.ask, ok: true, value: ["found"] } });
  host.handle({ source: broken, data: { slate: 1, answer: toBroken.ask, ok: false, error: "site_down" } });
  await settle();
  expect(sync.postMessage).toHaveBeenCalledWith(
    {
      slate: 1,
      reply: 2,
      ok: true,
      value: [
        { extension: "finder", ok: true, value: ["found"] },
        { extension: "broken", ok: false, value: null, error: "site_down" },
      ],
    },
    "*",
  );
});

const barEntry = { bar: { file: "bar.html", on: "desktop" as const } };

test("an extension with a bar sets how its button looks, a field at a time, and the app's window hears", async () => {
  const backend = vi.fn();
  const host = new ExtensionHost(backend);
  const changed = vi.fn();
  host.subscribe(changed);
  const background = frame();
  host.attach(background, manifest("sync", { entries: barEntry }), true);
  changed.mockClear();
  expect(host.ui()).toEqual({ bar: null, buttons: {} });

  host.handle({ source: background, data: { slate: 1, call: 1, method: "ui.button", args: { active: true, title: "Following" } } });
  await settle();
  expect(background.postMessage).toHaveBeenCalledWith({ slate: 1, reply: 1, ok: true, value: null }, "*");
  expect(host.ui().buttons).toEqual({ sync: { active: true, dot: false, title: "Following" } });
  expect(changed).toHaveBeenCalledTimes(1);

  host.handle({ source: background, data: { slate: 1, call: 2, method: "ui.button", args: { dot: true } } });
  await settle();
  expect(host.ui().buttons.sync).toEqual({ active: true, dot: true, title: "Following" });
  expect(backend).not.toHaveBeenCalled();
});

test("what the app's window sees of the buttons and the bar is the same object until something changes", async () => {
  const host = new ExtensionHost(vi.fn());
  const background = frame();
  host.attach(background, manifest("sync", { entries: barEntry }), true);
  const before = host.ui();
  host.attach(frame(), manifest("sync", { entries: barEntry }), false);
  host.setBar(null);
  expect(host.ui()).toBe(before);
  host.setBar("sync");
  expect(host.ui()).not.toBe(before);
});

test("one bar is open at a time, and a page closes only its own", async () => {
  const host = new ExtensionHost(vi.fn());
  const sync = frame();
  const notes = frame();
  host.attach(sync, manifest("sync", { entries: barEntry }), true);
  host.attach(notes, manifest("notes", { entries: barEntry }), true);
  const bar = (page: ReturnType<typeof frame>, open: boolean) => host.handle({ source: page, data: { slate: 1, call: 1, method: "ui.bar", args: { open } } });

  bar(sync, true);
  await settle();
  expect(host.ui().bar).toBe("sync");
  bar(notes, true);
  await settle();
  expect(host.ui().bar).toBe("notes");
  bar(sync, false);
  await settle();
  expect(host.ui().bar).toBe("notes");
  bar(notes, false);
  await settle();
  expect(host.ui().bar).toBeNull();
});

test("an extension without a bar has no button to set and no bar to open", async () => {
  const host = new ExtensionHost(vi.fn());
  const page = frame();
  host.attach(page, manifest("plain"), true);
  host.handle({ source: page, data: { slate: 1, call: 1, method: "ui.bar", args: { open: true } } });
  host.handle({ source: page, data: { slate: 1, call: 2, method: "ui.button", args: { dot: true } } });
  await settle();
  expect(page.postMessage).toHaveBeenCalledWith({ slate: 1, reply: 1, ok: false, error: "not_allowed" }, "*");
  expect(page.postMessage).toHaveBeenCalledWith({ slate: 1, reply: 2, ok: false, error: "not_allowed" }, "*");
  expect(host.ui()).toEqual({ bar: null, buttons: {} });
});

test("an extension whose last page is gone leaves no button state behind", async () => {
  const host = new ExtensionHost(vi.fn());
  const background = frame();
  const bar = frame();
  const stopBackground = host.attach(background, manifest("sync", { entries: barEntry }), true);
  const stopBar = host.attach(bar, manifest("sync", { entries: barEntry }), false);
  host.handle({ source: background, data: { slate: 1, call: 1, method: "ui.button", args: { dot: true } } });
  await settle();
  stopBar();
  expect(host.ui().buttons.sync).toBeDefined();
  stopBackground();
  expect(host.ui().buttons).toEqual({});
});

test("a page opens Settings at its own extension, if the extension has settings", async () => {
  const backend = vi.fn();
  const settings = vi.fn();
  const host = new ExtensionHost(backend, () => {}, settings);
  const strip = frame();
  const plain = frame();
  host.attach(strip, manifest("sync", { entries: { settings: { file: "settings.html", on: "desktop" } } }), false);
  host.attach(plain, manifest("plain"), false);
  // Whatever the page names, it is its own settings that open.
  host.handle({ source: strip, data: { slate: 1, call: 1, method: "ui.settings", args: { extension: "plain", id: "plain" } } });
  host.handle({ source: plain, data: { slate: 1, call: 2, method: "ui.settings", args: {} } });
  await settle();
  expect(strip.postMessage).toHaveBeenCalledWith({ slate: 1, reply: 1, ok: true, value: null }, "*");
  expect(plain.postMessage).toHaveBeenCalledWith({ slate: 1, reply: 2, ok: false, error: "not_allowed" }, "*");
  expect(settings.mock.calls).toEqual([["sync"]]);
  expect(backend).not.toHaveBeenCalled();
});
