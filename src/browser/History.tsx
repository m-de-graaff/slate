import { useEffect, useState } from "react";
import Icon from "../Icon";
import { errorMessage } from "../api";
import { browserApi, type Visit } from "./api";

type Props = { onOpen: (url: string) => void };

const DAY = 86400;

/** "Today", "Yesterday", or a date such as "Mon 1 Dec". */
export function dayLabel(seconds: number, now = new Date()): string {
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime() / 1000;
  if (seconds >= start) return "Today";
  if (seconds >= start - DAY) return "Yesterday";
  return new Date(seconds * 1000).toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" });
}

function timeOf(seconds: number): string {
  return new Date(seconds * 1000).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
}

function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

export default function History({ onOpen }: Props) {
  const [query, setQuery] = useState("");
  const [visits, setVisits] = useState<Visit[] | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let cancelled = false;
    const timer = window.setTimeout(() => {
      browserApi.history(query).then(
        (found) => !cancelled && setVisits(found),
        (e) => !cancelled && setError(errorMessage(e)),
      );
    }, 120);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [query]);

  async function remove(url: string) {
    setError("");
    try {
      await browserApi.removeVisit(url);
      setVisits((current) => current && current.filter((v) => v.url !== url));
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  const groups: [string, Visit[]][] = [];
  for (const visit of visits ?? []) {
    const label = dayLabel(visit.last_visit);
    const last = groups[groups.length - 1];
    if (last && last[0] === label) last[1].push(visit);
    else groups.push([label, [visit]]);
  }

  return (
    <div className="history-view">
      <div className="library-head">
        <h1>History</h1>
        <div className="search-wrap">
          <Icon name="search" size={14} />
          <input type="search" aria-label="Search history" placeholder="Search" value={query} onChange={(e) => setQuery(e.target.value)} />
        </div>
      </div>
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      {visits && visits.length === 0 && (
        <div className="library-empty">
          <Icon name="clock" size={28} />
          <p>{query.trim() ? "No visited page matches." : "No pages remembered. Pages you visit show here while history is on."}</p>
        </div>
      )}
      {groups.map(([label, items]) => (
        <section key={label} className="history-day" aria-label={label}>
          <h2>{label}</h2>
          <ul>
            {items.map((visit) => (
              <li key={visit.url}>
                <button type="button" className="history-open" onClick={() => onOpen(visit.url)}>
                  <span className="history-time">{timeOf(visit.last_visit)}</span>
                  <span className="history-title">{visit.title || visit.url}</span>
                  <span className="history-host">{hostOf(visit.url)}</span>
                </button>
                <button
                  type="button"
                  className="icon-button history-remove"
                  aria-label={`Forget ${visit.title || visit.url}`}
                  onClick={() => void remove(visit.url)}
                >
                  <Icon name="close" size={14} />
                </button>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </div>
  );
}
