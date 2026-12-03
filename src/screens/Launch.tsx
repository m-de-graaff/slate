import { useState, type FormEvent } from "react";
import { api, errorMessage, type ProfileInfo } from "../api";

type Props = { onUnlocked: (info: ProfileInfo) => void };

export default function Launch({ onUnlocked }: Props) {
  const [passcode, setPasscode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [resetOpen, setResetOpen] = useState(false);
  const [resetText, setResetText] = useState("");
  const [notice, setNotice] = useState("");

  async function run(action: () => Promise<ProfileInfo>) {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      onUnlocked(await action());
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setPasscode("");
      setBusy(false);
    }
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    const entered = passcode;
    void run(() => api.unlock(entered));
  }

  async function reset() {
    setBusy(true);
    setError("");
    try {
      await api.resetEverything();
      setNotice("All profiles erased.");
      setResetOpen(false);
      setResetText("");
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <main className="launch">
      <div className="launch-mark" aria-hidden="true" />
      <h1>Slate</h1>
      <p className="launch-sub">Enter a passcode to open its profile.</p>
      <form onSubmit={submit}>
        <label htmlFor="passcode">Passcode</label>
        <input
          id="passcode"
          type="password"
          autoComplete="off"
          autoFocus
          value={passcode}
          onChange={(e) => setPasscode(e.target.value)}
        />
        <div className="row">
          <button className="primary" type="submit" disabled={busy || passcode.length === 0}>
            Unlock
          </button>
          <button type="button" className="ghost" disabled={busy} onClick={() => void run(api.startEphemeral)}>
            Ephemeral session
          </button>
        </div>
      </form>
      <p className="error" role="alert">{error}</p>
      {notice && <p className="note">{notice}</p>}

      {!resetOpen && (
        <button type="button" className="link danger" onClick={() => setResetOpen(true)}>
          Reset everything…
        </button>
      )}
      {resetOpen && (
        <section>
          <p className="note">
            This permanently erases every profile and everything saved in them. It cannot be
            undone.
          </p>
          <label htmlFor="reset-confirm">Type RESET to confirm</label>
          <input
            id="reset-confirm"
            type="text"
            autoComplete="off"
            value={resetText}
            onChange={(e) => setResetText(e.target.value)}
          />
          <div className="row">
            <button
              type="button"
              className="danger"
              disabled={busy || resetText !== "RESET"}
              onClick={() => void reset()}
            >
              Erase all profiles
            </button>
            <button
              type="button"
              onClick={() => {
                setResetOpen(false);
                setResetText("");
              }}
            >
              Cancel
            </button>
          </div>
        </section>
      )}
    </main>
  );
}
