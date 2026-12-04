import { expect, test, vi } from "vitest";
import type { Manifest } from "./api";
import { ExtensionHost } from "./host";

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
