import { useState, type FormEvent, type KeyboardEvent, type RefObject } from "react";
import { errorMessage } from "../api";
import { browserApi, type TabInfo } from "./api";

type Props = {
  tab: TabInfo | null;
  addressRef: RefObject<HTMLInputElement | null>;
};

export default function Toolbar({ tab, addressRef }: Props) {
  // While the field has focus it shows what the user is typing; otherwise the tab's address.
  const [draft, setDraft] = useState<string | null>(null);
  const [error, setError] = useState("");
  const value = draft ?? tab?.url ?? "";

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!tab) return;
    setError("");
    try {
      await browserApi.navigate(tab.id, value);
      setDraft(null);
      addressRef.current?.blur();
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === "Escape") {
      setDraft(null);
      setError("");
      event.currentTarget.blur();
    }
  }

  return (
    <form className="toolbar" onSubmit={submit}>
      <button
        type="button"
        aria-label="Back"
        disabled={!tab?.can_go_back}
        onClick={() => tab && void browserApi.back(tab.id)}
      >
        <span aria-hidden="true">←</span>
      </button>
      <button
        type="button"
        aria-label="Forward"
        disabled={!tab?.can_go_forward}
        onClick={() => tab && void browserApi.forward(tab.id)}
      >
        <span aria-hidden="true">→</span>
      </button>
      {tab?.loading ? (
        <button type="button" aria-label="Stop" onClick={() => void browserApi.stop(tab.id)}>
          <span aria-hidden="true">✕</span>
        </button>
      ) : (
        <button
          type="button"
          aria-label="Reload"
          disabled={!tab || tab.url === ""}
          onClick={() => tab && void browserApi.reload(tab.id)}
        >
          <span aria-hidden="true">⟳</span>
        </button>
      )}
      <input
        ref={addressRef}
        type="text"
        className="address"
        aria-label="Address or search"
        placeholder="Search or enter address"
        autoComplete="off"
        spellCheck={false}
        disabled={!tab}
        value={value}
        onFocus={(e) => {
          setDraft(tab?.url ?? "");
          e.currentTarget.select();
        }}
        onBlur={() => setDraft(null)}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={onKeyDown}
      />
      {error && (
        <span className="toolbar-error" role="alert">
          {error}
        </span>
      )}
    </form>
  );
}
