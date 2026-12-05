import { useId, useRef, useState, type FormEvent, type KeyboardEvent, type RefObject } from "react";
import { errorMessage } from "../api";
import Icon from "../Icon";
import { browserApi, type Suggestion, type TabInfo } from "./api";
import type { Manifest } from "../extensions/api";
import { ExtensionIcon } from "../extensions/ExtensionsSettings";

/** An extension's button: how its pages last said it looks, and whether its bar is open. */
export type ExtensionButton = { manifest: Manifest; active: boolean; dot: boolean; title: string; open: boolean };

type Props = {
  tab: TabInfo | null;
  addressRef: RefObject<HTMLInputElement | null>;
  sitesOff: string[];
  bookmarked: boolean;
  onToggleBookmark: () => void;
  /** Opens the downloads view. */
  onSave?: () => void;
  /** The user went somewhere in the tab: the page should be in front again. */
  onBrowse?: () => void;
  /** Opens or closes the sync bar; `syncing` while a device follows this tab. */
  onSync?: () => void;
  syncOpen?: boolean;
  syncing?: boolean;
  /** Videos on the page marked as having a script. */
  marked?: number;
  /** The running extensions that have a bar: a button each, which opens or closes it. */
  extensions?: ExtensionButton[];
  onExtension?: (id: string) => void;
};

export default function Toolbar({
  tab,
  addressRef,
  sitesOff,
  bookmarked,
  onToggleBookmark,
  onSave,
  onBrowse,
  onSync,
  syncOpen = false,
  syncing = false,
  marked = 0,
  extensions = [],
  onExtension,
}: Props) {
  // While the field has focus it shows what the user is typing; otherwise the tab's address.
  const [draft, setDraft] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [suggestions, setSuggestions] = useState<Suggestion[]>([]);
  // Index of the suggestion chosen with the arrow keys, or -1 for what was typed.
  const [chosen, setChosen] = useState(-1);
  // Answers can arrive out of order; only the answer to the latest question is shown.
  const asked = useRef(0);
  const listId = useId();
  const value = draft ?? tab?.url ?? "";

  function closeSuggestions() {
    asked.current += 1;
    setSuggestions([]);
    setChosen(-1);
  }

  function ask(text: string) {
    const question = ++asked.current;
    setChosen(-1);
    if (text.trim() === "") {
      setSuggestions([]);
      return;
    }
    void browserApi
      .suggest(text)
      .then((found) => {
        if (asked.current === question) setSuggestions(found);
      })
      .catch(() => {
        if (asked.current === question) setSuggestions([]);
      });
  }

  async function go(input: string) {
    if (!tab) return;
    setError("");
    closeSuggestions();
    try {
      onBrowse?.();
      await browserApi.navigate(tab.id, input);
      setDraft(null);
      addressRef.current?.blur();
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    void go(chosen >= 0 && suggestions[chosen] ? suggestions[chosen].url : value);
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === "Escape") {
      if (suggestions.length > 0) {
        closeSuggestions();
        return;
      }
      setDraft(null);
      setError("");
      event.currentTarget.blur();
    } else if (event.key === "ArrowDown" && suggestions.length > 0) {
      event.preventDefault();
      setChosen((index) => (index + 1 >= suggestions.length ? -1 : index + 1));
    } else if (event.key === "ArrowUp" && suggestions.length > 0) {
      event.preventDefault();
      setChosen((index) => (index < 0 ? suggestions.length - 1 : index - 1));
    }
  }

  const site = tab?.site ?? "";
  const blockingOff = site !== "" && sitesOff.includes(site);
  const blockingLabel =
    site === ""
      ? "Blocking"
      : blockingOff
        ? `Blocking is off for ${site}`
        : `Blocking is on for ${site}, ${tab?.blocked ?? 0} blocked`;
  const open = suggestions.length > 0;

  return (
    <>
      <form className="toolbar" onSubmit={submit}>
        <button
          type="button"
          aria-label="Back"
          title="Back"
          disabled={!tab?.can_go_back}
          onClick={() => {
            onBrowse?.();
            if (tab) void browserApi.back(tab.id);
          }}
        >
          <Icon name="back" />
        </button>
        <button
          type="button"
          aria-label="Forward"
          title="Forward"
          disabled={!tab?.can_go_forward}
          onClick={() => {
            onBrowse?.();
            if (tab) void browserApi.forward(tab.id);
          }}
        >
          <Icon name="forward" />
        </button>
        {tab?.loading ? (
          <button type="button" aria-label="Stop" title="Stop loading" onClick={() => void browserApi.stop(tab.id)}>
            <Icon name="close" />
          </button>
        ) : (
          <button
            type="button"
            aria-label="Reload"
            title="Reload"
            disabled={!tab || tab.url === ""}
            onClick={() => {
              onBrowse?.();
              if (tab) void browserApi.reload(tab.id);
            }}
          >
            <Icon name="reload" />
          </button>
        )}
        <div className={tab?.loading ? "address-wrap loading" : "address-wrap"}>
        <Icon name={value === "" ? "search" : "globe"} size={14} />
        <input
          ref={addressRef}
          type="text"
          className="address"
          role="combobox"
          aria-label="Address or search"
          aria-autocomplete="list"
          aria-expanded={open}
          aria-controls={open ? listId : undefined}
          aria-activedescendant={open && chosen >= 0 ? `${listId}-${chosen}` : undefined}
          placeholder="Search or enter address"
          autoComplete="off"
          spellCheck={false}
          disabled={!tab}
          value={value}
          onFocus={(e) => {
            setDraft(tab?.url ?? "");
            e.currentTarget.select();
          }}
          onBlur={() => {
            setDraft(null);
            closeSuggestions();
          }}
          onChange={(e) => {
            setDraft(e.target.value);
            ask(e.target.value);
          }}
          onKeyDown={onKeyDown}
        />
        </div>
        <button
          type="button"
          aria-label={bookmarked ? "Remove bookmark" : "Bookmark this page"}
          title={bookmarked ? "Remove bookmark" : "Bookmark this page"}
          aria-pressed={bookmarked}
          disabled={!tab || tab.url === ""}
          onClick={onToggleBookmark}
        >
          <Icon name="star" filled={bookmarked} />
        </button>
        {onSave && (
          <button
            type="button"
            className={(tab?.media.length ?? 0) > 0 ? "save has-media" : "save"}
            aria-label={
              (tab?.media.length ?? 0) > 0 ? `Save video, ${tab?.media.length} found on this page` : "Save video"
            }
            title="Save video"
            onClick={onSave}
          >
            <Icon name="download" />
            {(tab?.media.length ?? 0) > 0 && <span aria-hidden="true">{tab?.media.length}</span>}
          </button>
        )}
        {onSync && (
          <button
            type="button"
            className={syncing || marked > 0 ? "sync on" : "sync"}
            aria-label={
              syncing
                ? "Device sync, following this video"
                : marked > 0
                  ? `Device sync, ${marked} videos here have a script`
                  : "Device sync"
            }
            aria-expanded={syncOpen}
            title={syncing ? "A device follows this video" : "Sync a device to this video"}
            disabled={!tab}
            onClick={onSync}
          >
            <Icon name="pulse" />
            {marked > 0 && !syncing && <span aria-hidden="true">{marked}</span>}
          </button>
        )}
        {extensions.map(({ manifest, active, dot, title, open: barOpen }) => (
          <button
            key={manifest.id}
            type="button"
            className={active || barOpen ? "extension on" : "extension"}
            aria-label={manifest.name}
            aria-expanded={barOpen}
            // What the extension says about itself is read after its name, as a description.
            title={title || manifest.name}
            onClick={() => onExtension?.(manifest.id)}
          >
            <ExtensionIcon extension={manifest} />
            {dot && <span className="dot" aria-hidden="true" />}
          </button>
        ))}
        <button
          type="button"
          className={blockingOff ? "blocking off" : "blocking"}
          aria-label={blockingLabel}
          aria-pressed={site === "" ? undefined : !blockingOff}
          title={blockingLabel}
          disabled={!tab || site === ""}
          onClick={() => tab && void browserApi.setSiteBlocking(tab.id, blockingOff)}
        >
          <Icon name="shield" />
          <span aria-hidden="true">{blockingOff ? "Off" : (tab?.blocked ?? 0)}</span>
        </button>
        {error && (
          <span className="toolbar-error" role="alert">
            {error}
          </span>
        )}
      </form>
      {open && (
        <ul id={listId} className="suggestions" role="listbox" aria-label="Suggestions">
          {suggestions.map((suggestion, index) => (
            <li
              key={suggestion.url}
              id={`${listId}-${index}`}
              role="option"
              aria-selected={index === chosen}
              className={index === chosen ? "suggestion chosen" : "suggestion"}
              // Keep the focus in the address bar: losing it would close the list before the click.
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => void go(suggestion.url)}
            >
              <Icon name={suggestion.bookmark ? "star" : "globe"} size={14} />
              <span className="suggestion-title">{suggestion.title || suggestion.url}</span>
              <span className="suggestion-url">
                {" — "}
                {suggestion.url}
                {suggestion.bookmark ? " (bookmark)" : ""}
              </span>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}
