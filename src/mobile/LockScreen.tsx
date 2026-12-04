import { useState, type FormEvent } from "react";
import { phoneErrorMessage } from "./errors";
import { phoneApi } from "./api";

/** The shortest passcode accepted. */
export const MIN_PASSCODE = 6;

type Props = {
  /** No vault yet: the passcode is chosen here, twice. */
  create: boolean;
  onOpen: () => void;
};

export default function LockScreen({ create, onOpen }: Props) {
  const [passcode, setPasscode] = useState("");
  const [again, setAgain] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function submit(event: FormEvent) {
    event.preventDefault();
    setError("");
    if (create) {
      if (passcode.length < MIN_PASSCODE) return setError(`Use at least ${MIN_PASSCODE} characters.`);
      if (passcode !== again) return setError("The two passcodes differ.");
    }
    setBusy(true);
    try {
      if (create) {
        await phoneApi.create(passcode);
        onOpen();
      } else if (await phoneApi.unlock(passcode)) {
        onOpen();
      } else {
        setPasscode("");
        setError("Wrong passcode.");
      }
    } catch (e) {
      setError(phoneErrorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <main className="phone phone-center">
      <form className="phone-form" onSubmit={(e) => void submit(e)}>
        <span className="brand-mark large" aria-hidden="true" />
        <h1>{create ? "Choose a passcode" : "Slate is locked"}</h1>
        <p className="muted">
          {create ? "It opens this phone's copy of Slate. Nothing can be read without it, and it cannot be recovered." : "Enter your passcode."}
        </p>
        <input
          type="password"
          aria-label="Passcode"
          autoComplete={create ? "new-password" : "current-password"}
          autoFocus
          value={passcode}
          onChange={(e) => setPasscode(e.target.value)}
        />
        {create && <input type="password" aria-label="Passcode again" autoComplete="new-password" value={again} onChange={(e) => setAgain(e.target.value)} />}
        <button type="submit" className="primary" disabled={busy || !passcode}>
          {create ? "Create" : "Unlock"}
        </button>
        <p className="error" role="alert">
          {error}
        </p>
      </form>
    </main>
  );
}
