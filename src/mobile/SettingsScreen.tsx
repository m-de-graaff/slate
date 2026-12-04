import { useEffect, useState, type FormEvent } from "react";
import { phoneErrorMessage } from "./errors";
import { MIN_PASSCODE } from "./LockScreen";
import { phoneApi, type Desktop, type PhoneSettings } from "./api";

const LOCK_AFTER = [
  { secs: 60, label: "1 min" },
  { secs: 300, label: "5 min" },
  { secs: 900, label: "15 min" },
];

type Props = { desktop: Desktop; onForgotten: () => void; onLock: () => void };

export default function SettingsScreen({ desktop, onForgotten, onLock }: Props) {
  const [settings, setSettings] = useState<PhoneSettings | null>(null);
  const [old, setOld] = useState("");
  const [next, setNext] = useState("");
  const [note, setNote] = useState("");
  const [error, setError] = useState("");
  const [confirm, setConfirm] = useState<"forget" | "delete" | null>(null);

  useEffect(() => {
    void phoneApi.settings().then(setSettings).catch((e) => setError(phoneErrorMessage(e)));
  }, []);

  async function run(action: () => Promise<string | void>) {
    setError("");
    setNote("");
    try {
      const said = await action();
      if (said) setNote(said);
    } catch (e) {
      setError(phoneErrorMessage(e));
    }
  }

  function changePasscode(event: FormEvent) {
    event.preventDefault();
    if (next.length < MIN_PASSCODE) return setError(`Use at least ${MIN_PASSCODE} characters.`);
    void run(async () => {
      if (!(await phoneApi.changePasscode(old, next))) throw new Error("The current passcode is wrong.");
      setOld("");
      setNext("");
      return "Passcode changed.";
    });
  }

  return (
    <section className="phone-settings" aria-label="Settings">
      <header className="phone-head">
        <h1>Settings</h1>
      </header>

      <div className="phone-group">
        <h2>Lock</h2>
        <div className="phone-segment" role="group" aria-label="Lock after">
          {LOCK_AFTER.map((option) => (
            <button
              key={option.secs}
              type="button"
              aria-pressed={settings?.lock_after_secs === option.secs}
              onClick={() => void run(async () => setSettings(await phoneApi.setSettings({ lock_after_secs: option.secs })))}
            >
              {option.label}
            </button>
          ))}
        </div>
        <p className="muted">Slate also locks whenever it leaves the screen.</p>
        <button type="button" onClick={onLock}>
          Lock now
        </button>
      </div>

      <form className="phone-group" onSubmit={changePasscode}>
        <h2>Passcode</h2>
        <input type="password" aria-label="Current passcode" placeholder="Current passcode" autoComplete="current-password" value={old} onChange={(e) => setOld(e.target.value)} />
        <input type="password" aria-label="New passcode" placeholder="New passcode" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} />
        <button type="submit" disabled={!old || !next}>
          Change passcode
        </button>
      </form>

      <div className="phone-group">
        <h2>Desktop</h2>
        <p className="muted">
          Paired with <strong>{desktop.profile}</strong> at {desktop.address}.
        </p>
        {confirm === "forget" ? (
          <div className="phone-confirm">
            <span>Forget this desktop? Pairing again needs its code.</span>
            <button type="button" className="danger" onClick={() =>
                void run(async () => {
                  await phoneApi.forget();
                  onForgotten();
                })
              }>
              Forget
            </button>
            <button type="button" className="ghost" onClick={() => setConfirm(null)}>
              Cancel
            </button>
          </div>
        ) : (
          <button type="button" className="danger" onClick={() => setConfirm("forget")}>
            Forget desktop
          </button>
        )}
      </div>

      <div className="phone-group">
        <h2>Copies</h2>
        {confirm === "delete" ? (
          <div className="phone-confirm">
            <span>Delete every video kept on this phone? The desktop keeps its own.</span>
            <button
              type="button"
              className="danger"
              onClick={() =>
                void run(async () => {
                  const n = await phoneApi.deleteCopies();
                  setConfirm(null);
                  return n === 1 ? "1 copy deleted." : `${n} copies deleted.`;
                })
              }
            >
              Delete
            </button>
            <button type="button" className="ghost" onClick={() => setConfirm(null)}>
              Cancel
            </button>
          </div>
        ) : (
          <button type="button" className="danger" onClick={() => setConfirm("delete")}>
            Delete all copies
          </button>
        )}
      </div>

      {note && (
        <p className="phone-note" role="status">
          {note}
        </p>
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
