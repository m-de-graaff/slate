import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Manifest } from "../extensions/api";
import { extensionHost } from "../extensions/host";
import { scriptsApi } from "./api";
import { feel, stopFeeling } from "./feel";

vi.mock("./api", () => ({ scriptsApi: { madeText: vi.fn() } }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

const sync: Manifest = { manifest: 1, id: "sync", name: "Sync", version: "1", description: "", permissions: [], needs: [], provides: [], entries: {} };
const tuning = { strength: 0.5, detail: 0.3, smoothness: 0.1 };
const made = { video: 1, name: "Made by Slate", text: '{"actions":[{"at":0,"pos":0},{"at":400,"pos":100}]}' };

/** Sync's background page, answering every `preview` with `answer`. What it was asked is in `asked`. */
function running(answer: unknown) {
  const asked: unknown[] = [];
  const page = {
    postMessage: (message: unknown) => {
      const { ask, name, args } = message as { ask: number; name: string; args: unknown };
      asked.push({ name, args });
      queueMicrotask(() => extensionHost.handle({ source: page, data: { slate: 1, answer: ask, ok: true, value: answer } }));
    },
  };
  const detach = extensionHost.attach(page, sync, true);
  extensionHost.handle({ source: page, data: { slate: 1, ready: true } });
  return { asked, detach };
}

let detach = () => {};

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(scriptsApi.madeText).mockResolvedValue(made);
});

afterEach(() => detach());

test("the made script goes to Sync as text to preview, and nowhere else", async () => {
  const page = running({ ok: true });
  detach = page.detach;
  expect(extensionHost.runs("sync")).toBe(true);
  expect(await feel(tuning)).toBe(true);
  expect(scriptsApi.madeText).toHaveBeenCalledWith(tuning);
  expect(page.asked).toEqual([{ name: "preview", args: { name: "Made by Slate", text: made.text } }]);
});

test("ending it asks Sync to go back to the stored script", async () => {
  const page = running({ ok: true });
  detach = page.detach;
  await stopFeeling();
  expect(page.asked).toEqual([{ name: "preview", args: null }]);
});

test("a script Sync will not take is not being felt", async () => {
  const page = running({ ok: false });
  detach = page.detach;
  expect(await feel(tuning)).toBe(false);
});

test("a script forgotten on lock is not sent at all", async () => {
  const page = running({ ok: true });
  detach = page.detach;
  vi.mocked(scriptsApi.madeText).mockResolvedValue(null);
  expect(await feel(tuning)).toBe(false);
  expect(page.asked).toEqual([]);
});

test("without Sync running there is nobody to ask: feeling fails, and ending it is quiet", async () => {
  expect(extensionHost.runs("sync")).toBe(false);
  await expect(feel(tuning)).rejects.toThrow("not_running");
  await expect(stopFeeling()).resolves.toBeUndefined();
});
