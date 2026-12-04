import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { api, errorMessage, type ProfileInfo, type Settings } from "../api";
import HotkeyField from "./HotkeyField";

type Props = {
  profile: ProfileInfo;
  onProfileChange: (info: ProfileInfo) => void;
  onLocked: () => void;
  /** The app's other settings, shown after locking and before the profile-wide actions. */
  children?: ReactNode;
};

type Status = { kind: "error" | "note"; text: string } | null;

function StatusLine({ status }: { status: Status }) {
  if (!status) return null;
  return (
    <p className={status.kind === "error" ? "error" : "note"} role="status">
      {status.text}
    </p>
  );
}

export function CreateProfile() {
  const [passcode, setPasscode] = useState("");
  const [repeat, setRepeat] = useState("");
  const [status, setStatus] = useState<Status>(null);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (passcode !== repeat) {
      setStatus({ kind: "error", text: "Passcodes do not match." });
      return;
    }
    try {
      await api.createProfile(passcode);
      setStatus({
        kind: "note",
        text: "Profile created. Lock, then enter its passcode to open it.",
      });
    } catch (e) {
      setStatus({ kind: "error", text: errorMessage(e) });
    } finally {
      setPasscode("");
      setRepeat("");
    }
  }

  return (
    <form onSubmit={submit}>
      <h2>New profile</h2>
      <label htmlFor="new-passcode">New profile passcode</label>
      <input
        id="new-passcode"
        type="password"
        autoComplete="off"
        value={passcode}
        onChange={(e) => setPasscode(e.target.value)}
      />
      <label htmlFor="new-passcode-repeat">Repeat passcode</label>
      <input
        id="new-passcode-repeat"
        type="password"
        autoComplete="off"
        value={repeat}
        onChange={(e) => setRepeat(e.target.value)}
      />
      <button type="submit" disabled={passcode.length === 0}>
        Create profile
      </button>
      <StatusLine status={status} />
    </form>
  );
}

export function RenameProfile({ profile, onProfileChange }: Pick<Props, "profile" | "onProfileChange">) {
  const [name, setName] = useState(profile.name);
  const [status, setStatus] = useState<Status>(null);

  async function submit(event: FormEvent) {
    event.preventDefault();
    try {
      onProfileChange(await api.renameProfile(name));
      setStatus({ kind: "note", text: "Renamed." });
    } catch (e) {
      setStatus({ kind: "error", text: errorMessage(e) });
    }
  }

  return (
    <form onSubmit={submit}>
      <h2>Name</h2>
      <label htmlFor="profile-name">Profile name</label>
      <input
        id="profile-name"
        type="text"
        autoComplete="off"
        maxLength={40}
        value={name}
        onChange={(e) => setName(e.target.value)}
      />
      <button type="submit">Rename</button>
      <StatusLine status={status} />
    </form>
  );
}

export function ChangePasscode() {
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [status, setStatus] = useState<Status>(null);

  async function submit(event: FormEvent) {
    event.preventDefault();
    try {
      await api.changePasscode(current, next);
      setStatus({ kind: "note", text: "Passcode changed." });
    } catch (e) {
      setStatus({ kind: "error", text: errorMessage(e) });
    } finally {
      setCurrent("");
      setNext("");
    }
  }

  return (
    <form onSubmit={submit}>
      <h2>Passcode</h2>
      <label htmlFor="current-passcode">Current passcode</label>
      <input
        id="current-passcode"
        type="password"
        autoComplete="off"
        value={current}
        onChange={(e) => setCurrent(e.target.value)}
      />
      <label htmlFor="next-passcode">New passcode</label>
      <input
        id="next-passcode"
        type="password"
        autoComplete="off"
        value={next}
        onChange={(e) => setNext(e.target.value)}
      />
      <button type="submit" disabled={current.length === 0 || next.length === 0}>
        Change passcode
      </button>
      <StatusLine status={status} />
    </form>
  );
}

export function DeleteProfile({ onLocked }: Pick<Props, "onLocked">) {
  const [passcode, setPasscode] = useState("");
  const [status, setStatus] = useState<Status>(null);

  async function submit(event: FormEvent) {
    event.preventDefault();
    try {
      await api.deleteCurrentProfile(passcode);
      onLocked();
    } catch (e) {
      setStatus({ kind: "error", text: errorMessage(e) });
      setPasscode("");
    }
  }

  return (
    <form onSubmit={submit}>
      <h2>Delete</h2>
      <p className="note">Permanently erases this profile and everything saved in it.</p>
      <label htmlFor="delete-passcode">Passcode to delete this profile</label>
      <input
        id="delete-passcode"
        type="password"
        autoComplete="off"
        value={passcode}
        onChange={(e) => setPasscode(e.target.value)}
      />
      <button type="submit" className="danger" disabled={passcode.length === 0}>
        Delete this profile
      </button>
      <StatusLine status={status} />
    </form>
  );
}

export function SettingsForm() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [status, setStatus] = useState<Status>(null);

  useEffect(() => {
    let cancelled = false;
    api
      .getSettings()
      .then((loaded) => {
        if (!cancelled) setSettings(loaded);
      })
      .catch((e) => {
        if (!cancelled) setStatus({ kind: "error", text: errorMessage(e) });
      });
    return () => {
      cancelled = true;
    };
  }, []);

  if (!settings) return <StatusLine status={status} />;

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!settings) return;
    try {
      await api.setSettings(settings);
      setStatus({ kind: "note", text: "Settings saved." });
    } catch (e) {
      setStatus({ kind: "error", text: errorMessage(e) });
    }
  }

  return (
    <form onSubmit={submit}>
      <h2>Locking</h2>
      <label htmlFor="panic-hotkey">Panic key</label>
      <HotkeyField
        id="panic-hotkey"
        value={settings.panic_hotkey}
        onChange={(panic_hotkey) => setSettings((current) => (current ? { ...current, panic_hotkey } : current))}
      />
      <label htmlFor="idle-minutes">Lock after idle minutes (0 = never)</label>
      <input
        id="idle-minutes"
        type="number"
        min={0}
        max={720}
        value={Math.round(settings.idle_lock_secs / 60)}
        onChange={(e) =>
          setSettings({
            ...settings,
            idle_lock_secs: Math.max(0, Math.round(Number(e.target.value) || 0)) * 60,
          })
        }
      />
      <label className="check">
        <input
          type="checkbox"
          checked={settings.lock_on_minimize}
          onChange={(e) => setSettings({ ...settings, lock_on_minimize: e.target.checked })}
        />
        Lock when minimised
      </label>
      <label className="check">
        <input
          type="checkbox"
          checked={settings.lock_on_os_lock}
          onChange={(e) => setSettings({ ...settings, lock_on_os_lock: e.target.checked })}
        />
        Lock when Windows locks or sleeps
      </label>
      <button type="submit">Save settings</button>
      <StatusLine status={status} />
    </form>
  );
}

export default function Home({ profile, onProfileChange, onLocked, children }: Props) {
  async function lock() {
    await api.lock();
    onLocked();
  }

  return (
    <main>
      <div className="row">
        <h1 style={{ flex: 1 }}>{profile.name}</h1>
        <button type="button" onClick={() => void lock()} style={{ marginTop: 0 }}>
          Lock
        </button>
      </div>
      {profile.ephemeral && (
        <p className="note">
          Ephemeral session. Nothing from this session is kept after you lock or close the app.
        </p>
      )}
      {!profile.ephemeral && (
        <>
          <RenameProfile profile={profile} onProfileChange={onProfileChange} />
          <ChangePasscode />
        </>
      )}
      <SettingsForm />
      {children}
      <CreateProfile />
      {!profile.ephemeral && <DeleteProfile onLocked={onLocked} />}
    </main>
  );
}
