import { useEffect, useState, type FormEvent } from "react";
import { api, errorMessage, type ProfileInfo } from "../api";
import Icon from "../Icon";

type Props = { onUnlocked: (info: ProfileInfo) => void };

/** Which step of the launch screen is shown. */
type Step = { kind: "pick" } | { kind: "unlock"; id: string; number: number } | { kind: "create" };

export default function Launch({ onUnlocked }: Props) {
  const [profiles, setProfiles] = useState<string[] | null>(null);
  const [step, setStep] = useState<Step>({ kind: "pick" });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");

  async function load() {
    try {
      setProfiles(await api.listProfiles());
    } catch (e) {
      setProfiles([]);
      setError(errorMessage(e));
    }
  }

  useEffect(() => {
    void load();
  }, []);

  function go(next: Step) {
    setError("");
    setNotice("");
    setStep(next);
  }

  async function open(action: () => Promise<ProfileInfo>): Promise<boolean> {
    setBusy(true);
    setError("");
    try {
      onUnlocked(await action());
      return true;
    } catch (e) {
      setError(errorMessage(e));
      return false;
    } finally {
      setBusy(false);
    }
  }

  return (
    <main className="launch">
      {step.kind === "pick" && (
        <Picker
          profiles={profiles}
          busy={busy}
          onPick={(id, number) => go({ kind: "unlock", id, number })}
          onCreate={() => go({ kind: "create" })}
          onEphemeral={() => void open(api.startEphemeral)}
          onReset={async () => {
            await api.resetEverything();
            await load();
            setNotice("All profiles erased.");
          }}
        />
      )}
      {step.kind === "unlock" && (
        <Unlock number={step.number} busy={busy} onBack={() => go({ kind: "pick" })} onSubmit={(passcode) => open(() => api.unlockProfile(step.id, passcode))} />
      )}
      {step.kind === "create" && (
        <Create busy={busy} onBack={() => go({ kind: "pick" })} onSubmit={(passcode) => open(() => api.createAndOpenProfile(passcode))} />
      )}
      <p className="error" role="alert">
        {error}
      </p>
      {notice && <p className="note">{notice}</p>}
    </main>
  );
}

type PickerProps = {
  profiles: string[] | null;
  busy: boolean;
  onPick: (id: string, number: number) => void;
  onCreate: () => void;
  onEphemeral: () => void;
  onReset: () => Promise<void>;
};

function Picker({ profiles, busy, onPick, onCreate, onEphemeral, onReset }: PickerProps) {
  const [resetOpen, setResetOpen] = useState(false);
  const [resetText, setResetText] = useState("");
  const [resetError, setResetError] = useState("");

  return (
    <>
      <div className="launch-mark" aria-hidden="true" />
      <h1>Slate</h1>
      <p className="launch-sub">{profiles?.length ? "Choose a profile." : "Make a profile to begin."}</p>
      {profiles && (
        <ul className="profile-tiles" aria-label="Profiles">
          {profiles.map((id, i) => (
            <li key={id}>
              <button type="button" className="profile-tile" disabled={busy} onClick={() => onPick(id, i + 1)}>
                <span className="profile-tile-face" aria-hidden="true">
                  {i + 1}
                </span>
                <span className="profile-tile-label">Profile {i + 1}</span>
              </button>
            </li>
          ))}
          <li>
            <button type="button" className="profile-tile add" disabled={busy} onClick={onCreate}>
              <span className="profile-tile-face" aria-hidden="true">
                <Icon name="plus" size={20} />
              </span>
              <span className="profile-tile-label">New profile</span>
            </button>
          </li>
        </ul>
      )}
      <button type="button" className="ephemeral-button" disabled={busy} onClick={onEphemeral}>
        <Icon name="ghost" size={15} />
        Ephemeral session
        <span className="ephemeral-hint">nothing is kept</span>
      </button>

      {!resetOpen && (
        <button type="button" className="link danger" onClick={() => setResetOpen(true)}>
          Reset everything…
        </button>
      )}
      {resetOpen && (
        <section>
          <p className="note">This permanently erases every profile and everything saved in them. It cannot be undone.</p>
          <label htmlFor="reset-confirm">Type RESET to confirm</label>
          <input id="reset-confirm" type="text" autoComplete="off" value={resetText} onChange={(e) => setResetText(e.target.value)} />
          <div className="row">
            <button
              type="button"
              className="danger"
              disabled={busy || resetText !== "RESET"}
              onClick={async () => {
                setResetError("");
                try {
                  await onReset();
                  setResetOpen(false);
                  setResetText("");
                } catch (e) {
                  setResetError(errorMessage(e));
                }
              }}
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
          {resetError && <p className="error">{resetError}</p>}
        </section>
      )}
    </>
  );
}

function BackLink({ onBack }: { onBack: () => void }) {
  return (
    <button type="button" className="ghost launch-back" onClick={onBack}>
      <Icon name="back" size={14} />
      All profiles
    </button>
  );
}

type UnlockProps = { number: number; busy: boolean; onBack: () => void; onSubmit: (passcode: string) => Promise<boolean> };

function Unlock({ number, busy, onBack, onSubmit }: UnlockProps) {
  const [passcode, setPasscode] = useState("");

  async function submit(event: FormEvent) {
    event.preventDefault();
    const entered = passcode;
    setPasscode("");
    await onSubmit(entered);
  }

  return (
    <>
      <BackLink onBack={onBack} />
      <div className="profile-tile-face large" aria-hidden="true">
        {number}
      </div>
      <h1>Profile {number}</h1>
      <p className="launch-sub">Enter its passcode.</p>
      <form onSubmit={submit}>
        <label htmlFor="passcode">Passcode</label>
        <input id="passcode" type="password" autoComplete="off" autoFocus value={passcode} onChange={(e) => setPasscode(e.target.value)} />
        <div className="row">
          <button className="primary" type="submit" disabled={busy || passcode.length === 0}>
            {busy ? "Unlocking…" : "Unlock"}
          </button>
        </div>
      </form>
    </>
  );
}

type CreateProps = { busy: boolean; onBack: () => void; onSubmit: (passcode: string) => Promise<boolean> };

function Create({ busy, onBack, onSubmit }: CreateProps) {
  const [passcode, setPasscode] = useState("");
  const [repeat, setRepeat] = useState("");
  const mismatch = repeat.length > 0 && repeat !== passcode;

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (passcode !== repeat) return;
    if (!(await onSubmit(passcode))) {
      setPasscode("");
      setRepeat("");
    }
  }

  return (
    <>
      <BackLink onBack={onBack} />
      <div className="profile-tile-face large add" aria-hidden="true">
        <Icon name="plus" size={22} />
      </div>
      <h1>New profile</h1>
      <p className="launch-sub">Its passcode is the only way in. It cannot be recovered.</p>
      <form onSubmit={submit}>
        <label htmlFor="new-passcode">Passcode</label>
        <input id="new-passcode" type="password" autoComplete="off" autoFocus value={passcode} onChange={(e) => setPasscode(e.target.value)} />
        <label htmlFor="repeat-passcode">Repeat passcode</label>
        <input id="repeat-passcode" type="password" autoComplete="off" value={repeat} onChange={(e) => setRepeat(e.target.value)} />
        {mismatch && <p className="note">The passcodes do not match.</p>}
        <div className="row">
          <button className="primary" type="submit" disabled={busy || passcode.length === 0 || passcode !== repeat}>
            {busy ? "Creating…" : "Create and open"}
          </button>
        </div>
      </form>
    </>
  );
}
