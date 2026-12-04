// Scripts found by extensions. An extension that lists "scripts" under `provides` offers
// `scripts.find`, `scripts.fetch` and `scripts.status` from its background page (see
// `extensions/api/slate.d.ts`); device sync asks every one that is running.

import { extensionHost, type ExtensionHost } from "./host";

/** A script an extension found on a site. `downloadable`: it can be had and played in Slate. */
export type FoundScript = { site: string; title: string; url: string; actions: number; duration_ms: number; score: number; downloadable: boolean };

export type SiteStatus = { name: string; ready: boolean; note: string | null };

function isFound(value: unknown): value is FoundScript {
  const f = value as FoundScript | null;
  return (
    typeof f === "object" &&
    f !== null &&
    typeof f.site === "string" &&
    typeof f.title === "string" &&
    typeof f.url === "string" &&
    typeof f.actions === "number" &&
    typeof f.duration_ms === "number" &&
    typeof f.score === "number" &&
    typeof f.downloadable === "boolean"
  );
}

/** True if `url` is an https address on one of `hosts`. */
function onHost(url: string, hosts: string[]): boolean {
  try {
    const parsed = new URL(url);
    return parsed.protocol === "https:" && parsed.port === "" && parsed.username === "" && hosts.includes(parsed.hostname);
  } catch {
    return false;
  }
}

export class ScriptProviders {
  /** Which extension found which address, so that fetching asks the one that found it. */
  private foundBy = new Map<string, string>();

  constructor(private host: Pick<ExtensionHost, "providers" | "ask" | "netHosts">) {}

  /** True if an extension that finds scripts is running. */
  available(): boolean {
    return this.host.providers("scripts").length > 0;
  }

  /**
   * Scripts for a video titled `title`, on page `page` if known: every provider's, best
   * first. What a provider says is not trusted to be well formed, and a match is kept only if
   * its address is on a site that provider was allowed to reach: it becomes a tab the user opens.
   */
  async find(title: string, page: string | null): Promise<FoundScript[]> {
    const ids = this.host.providers("scripts");
    const answers = await Promise.allSettled(ids.map((id) => this.host.ask(id, "scripts.find", { title, page })));
    if (ids.length > 0 && answers.every((answer) => answer.status === "rejected")) throw new Error("update_failed");
    const found: FoundScript[] = [];
    answers.forEach((answer, at) => {
      if (answer.status !== "fulfilled" || !Array.isArray(answer.value)) return;
      const hosts = this.host.netHosts(ids[at]);
      for (const item of answer.value.slice(0, 20)) {
        if (!isFound(item) || !onHost(item.url, hosts) || found.some((known) => known.url === item.url)) continue;
        this.foundBy.set(item.url, ids[at]);
        found.push({ site: item.site.slice(0, 40), title: item.title.slice(0, 300), url: item.url, actions: item.actions, duration_ms: item.duration_ms, score: item.score, downloadable: item.downloadable });
      }
    });
    return found.sort((a, b) => b.score - a.score);
  }

  /** The script behind a found address, from the extension that found it; null if it cannot be fetched. */
  async fetch(url: string, title: string): Promise<{ name: string; text: string } | null> {
    const id = this.foundBy.get(url);
    if (!id) return null;
    const answer = (await this.host.ask(id, "scripts.fetch", { url, title }).catch(() => null)) as { name?: unknown; text?: unknown } | null;
    if (!answer || typeof answer.name !== "string" || typeof answer.text !== "string") return null;
    return { name: answer.name, text: answer.text };
  }

  /** What each provider can reach now. */
  async sites(): Promise<SiteStatus[]> {
    const ids = this.host.providers("scripts");
    const answers = await Promise.allSettled(ids.map((id) => this.host.ask(id, "scripts.status", null, 15_000)));
    const sites: SiteStatus[] = [];
    for (const answer of answers) {
      const list = answer.status === "fulfilled" ? (answer.value as { sites?: unknown } | null)?.sites : null;
      if (!Array.isArray(list)) continue;
      for (const site of list as SiteStatus[]) {
        if (typeof site?.name === "string" && typeof site.ready === "boolean") {
          sites.push({ name: site.name.slice(0, 40), ready: site.ready, note: typeof site.note === "string" ? site.note.slice(0, 300) : null });
        }
      }
    }
    return sites;
  }
}

export const scriptProviders = new ScriptProviders(extensionHost);
