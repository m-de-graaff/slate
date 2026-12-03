import Icon from "../Icon";
import type { Bookmark } from "./api";

type Props = {
  bookmarks: Bookmark[];
  onOpen: (url: string) => void;
  onRemove: (url: string) => void;
};

function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

export default function StartPage({ bookmarks, onOpen, onRemove }: Props) {
  return (
    <div className="start-page">
      <div className="start-mark" aria-hidden="true" />
      <p>Type an address or a search above.</p>
      {bookmarks.length > 0 && (
        <ul className="bookmark-grid" aria-label="Bookmarks">
          {bookmarks.map((bookmark) => {
            const host = hostOf(bookmark.url);
            return (
              <li key={bookmark.url} className="bookmark">
                <button
                  type="button"
                  className="bookmark-open"
                  aria-label={`${bookmark.title}, ${host}`}
                  title={bookmark.url}
                  onClick={() => onOpen(bookmark.url)}
                >
                  <span aria-hidden="true" className="bookmark-letter">
                    {(bookmark.title || host).slice(0, 1).toUpperCase()}
                  </span>
                  <span aria-hidden="true" className="bookmark-title">
                    {bookmark.title}
                  </span>
                  <span aria-hidden="true" className="bookmark-host">
                    {host}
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
      )}
    </div>
  );
}
