import { expect, test, vi } from "vitest";
import { ScriptProviders } from "./scripts";

function found(extra: Record<string, unknown> = {}) {
  return { site: "FapTap", title: "Morning Swim", url: "https://faptap.net/v/1", actions: 100, duration_ms: 1000, score: 0.9, downloadable: true, ...extra };
}

function host(answers: Record<string, unknown>, hosts: Record<string, string[]> = { finder: ["faptap.net", "discuss.eroscripts.com"] }) {
  return {
    providers: vi.fn(() => Object.keys(hosts)),
    netHosts: vi.fn((id: string) => hosts[id] ?? []),
    ask: vi.fn((id: string, name: string) => {
      const answer = answers[`${id}:${name}`];
      return answer instanceof Error ? Promise.reject(answer) : Promise.resolve(answer);
    }),
  };
}

test("with no extension that finds scripts, nothing is asked and nothing is found", async () => {
  const none = host({}, {});
  const providers = new ScriptProviders(none);
  expect(providers.available()).toBe(false);
  expect(await providers.find("Morning Swim", null)).toEqual([]);
  expect(none.ask).not.toHaveBeenCalled();
});

test("matches come back best first, asked with the title and the page", async () => {
  const one = host({ "finder:scripts.find": [found({ score: 0.7 }), found({ url: "https://discuss.eroscripts.com/t/a/1", site: "EroScripts", score: 0.95 })] });
  const providers = new ScriptProviders(one);
  const list = await providers.find("Morning Swim", "https://example.com/v/1");
  expect(one.ask).toHaveBeenCalledWith("finder", "scripts.find", { title: "Morning Swim", page: "https://example.com/v/1" });
  expect(list.map((f) => f.site)).toEqual(["EroScripts", "FapTap"]);
});

test("a match is dropped if it is malformed or points anywhere the extension may not reach", async () => {
  const one = host({
    "finder:scripts.find": [
      found({ url: "https://evil.example/v/1" }),
      found({ url: "http://faptap.net/v/2" }),
      found({ url: "https://faptap.net:8443/v/3" }),
      found({ url: "https://user@faptap.net/v/4" }),
      found({ url: "javascript:alert(1)" }),
      found({ url: "https://faptap.net/v/5", score: "high" }),
      { url: "https://faptap.net/v/6" },
      null,
      found({ url: "https://faptap.net/v/7" }),
      found({ url: "https://faptap.net/v/7" }),
    ],
  });
  const list = await new ScriptProviders(one).find("Morning Swim", null);
  expect(list.map((f) => f.url)).toEqual(["https://faptap.net/v/7"]);
});

test("one provider failing does not hide what another found; all failing is an error", async () => {
  const two = host(
    { "a:scripts.find": new Error("the lookup failed"), "b:scripts.find": [found()] },
    { a: ["faptap.net"], b: ["faptap.net"] },
  );
  expect(await new ScriptProviders(two).find("Morning Swim", null)).toHaveLength(1);
  const none = host({ "a:scripts.find": new Error("the lookup failed") }, { a: ["faptap.net"] });
  await expect(new ScriptProviders(none).find("Morning Swim", null)).rejects.toThrow();
});

test("a script is fetched by the extension that found it, and only something it found", async () => {
  const one = host({ "finder:scripts.find": [found()], "finder:scripts.fetch": { name: "a.funscript", text: "{}" } });
  const providers = new ScriptProviders(one);
  expect(await providers.fetch("https://faptap.net/v/1", "Morning Swim")).toBeNull();
  await providers.find("Morning Swim", null);
  expect(await providers.fetch("https://faptap.net/v/1", "Morning Swim")).toEqual({ name: "a.funscript", text: "{}" });
  expect(one.ask).toHaveBeenLastCalledWith("finder", "scripts.fetch", { url: "https://faptap.net/v/1", title: "Morning Swim" });
});

test("a fetch that fails or answers nonsense is no script", async () => {
  const failing = host({ "finder:scripts.find": [found()], "finder:scripts.fetch": new Error("nope") });
  const a = new ScriptProviders(failing);
  await a.find("t t", null);
  expect(await a.fetch("https://faptap.net/v/1", "t")).toBeNull();
  const odd = host({ "finder:scripts.find": [found()], "finder:scripts.fetch": { name: 1 } });
  const b = new ScriptProviders(odd);
  await b.find("t t", null);
  expect(await b.fetch("https://faptap.net/v/1", "t")).toBeNull();
});

test("the sites each provider reaches are listed with whether they are ready", async () => {
  const one = host({ "finder:scripts.status": { sites: [{ name: "FapTap", ready: true, note: null }, { name: "EroScripts", ready: false, note: "Sign in" }, { name: 3 }] } });
  expect(await new ScriptProviders(one).sites()).toEqual([
    { name: "FapTap", ready: true, note: null },
    { name: "EroScripts", ready: false, note: "Sign in" },
  ]);
});
