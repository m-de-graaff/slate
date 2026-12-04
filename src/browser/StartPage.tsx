import { useEffect, useState, type FormEvent } from "react";
import Icon from "../Icon";
import type { Bookmark } from "./api";

type Props = {
  bookmarks: Bookmark[];
  /** Opens an address, or searches for words, in this tab. */
  onOpen: (input: string) => void;
  onRemove: (url: string) => void;
};

function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

/** A steady colour per site, so the same bookmark always looks the same. */
function hueOf(text: string): number {
  let hash = 0;
  for (const char of text) hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  return hash % 360;
}

function greeting(hour: number): string {
  if (hour < 5) return "Good night";
  if (hour < 12) return "Good morning";
  if (hour < 18) return "Good afternoon";
  return "Good evening";
}

function useNow(): Date {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(new Date()), 15_000);
    return () => window.clearInterval(timer);
  }, []);
  return now;
}

export default function StartPage({ bookmarks, onOpen, onRemove }: Props) {
  const now = useNow();
  const [query, setQuery] = useState("");
  const time = now.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

  function submit(event: FormEvent) {
    event.preventDefault();
    const input = query.trim();
    if (input) onOpen(input);
  }

  return (
    <div className="start-page">
      <div className="start-glow" aria-hidden="true" />
      <div className="start-inner">
        <p className="start-time">{time}</p>
        <h1 className="start-greeting">{greeting(now.getHours())}</h1>
        <form className="start-search" role="search" onSubmit={submit}>
          <Icon name="search" size={16} />
          <input
            aria-label="Search or enter an address"
            placeholder="Search or enter an address"
            autoComplete="off"
            spellCheck={false}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          <kbd>Enter</kbd>
        </form>

        {bookmarks.length > 0 ? (
          <section className="start-section">
            <h2>Bookmarks</h2>
            <ul className="bookmark-grid" aria-label="Bookmarks">
              {bookmarks.map((bookmark) => {
                const host = hostOf(bookmark.url);
                const hue = hueOf(host);
                return (
                  <li key={bookmark.url} className="bookmark">
                    <button
                      type="button"
                      className="bookmark-open"
                      aria-label={`${bookmark.title}, ${host}`}
                      title={bookmark.url}
                      onClick={() => onOpen(bookmark.url)}
                    >
                      <span
                        aria-hidden="true"
                        className="bookmark-letter"
                        style={{ background: `hsl(${hue} 45% 22%)`, color: `hsl(${hue} 80% 82%)` }}
                      >
                        {(bookmark.title || host).slice(0, 1).toUpperCase()}
                      </span>
                      <span aria-hidden="true" className="bookmark-text">
                        <span className="bookmark-title">{bookmark.title || host}</span>
                        <span className="bookmark-host">{host.replace(/^www\./, "")}</span>
                      </span>
                    </button>
                    <button
                      type="button"
                      className="bookmark-remove"
                      aria-label={`Remove bookmark ${bookmark.title}`}
                      onClick={() => onRemove(bookmark.url)}
                    >
                      <Icon name="close" size={12} />
                    </button>
                  </li>
                );
              })}
            </ul>
          </section>
        ) : (
          <p className="start-empty">
            <Icon name="star" size={14} />
            Pages you bookmark with the star appear here.
          </p>
        )}

        <p className="start-keys">
          <span>
            <kbd>Ctrl</kbd> <kbd>T</kbd> new tab
          </span>
          <span>
            <kbd>Ctrl</kbd> <kbd>L</kbd> address bar
          </span>
          <span>
            <kbd>Ctrl</kbd> <kbd>W</kbd> close tab
          </span>
        </p>
      </div>
    </div>
  );
}
