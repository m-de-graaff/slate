import { useCallback, useEffect, useState } from "react";
import { phoneErrorMessage } from "./errors";
import Icon from "../Icon";
import { phoneApi, type PhoneStatus } from "./api";
import LibraryScreen from "./LibraryScreen";
import LockScreen from "./LockScreen";
import PairScreen from "./PairScreen";
import SettingsScreen from "./SettingsScreen";

type Tab = "library" | "settings";

/** Background events that count as use: a touch, a key, a video playing. */
const ACTIVITY = ["pointerdown", "keydown", "timeupdate"] as const;

/**
 * Locks when the app goes to the background, and after the settings' idle time with no touch
 * and no video playing.
 */
function useAutoLock(open: boolean, tab: string, lock: () => Promise<void>) {
  useEffect(() => {
    if (!open) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let after = 0;
    let gone = false;
    const arm = () => {
      clearTimeout(timer);
      if (after > 0) timer = setTimeout(() => void lock(), after * 1000);
    };
    phoneApi
      .settings()
      .then((settings) => {
        if (gone) return;
        after = settings.lock_after_secs;
        arm();
      })
      .catch(() => {});
    const hidden = () => {
      if (document.visibilityState === "hidden") void lock();
    };
    document.addEventListener("visibilitychange", hidden);
    // Capturing: media events do not bubble.
    for (const name of ACTIVITY) document.addEventListener(name, arm, true);
    return () => {
      gone = true;
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", hidden);
      for (const name of ACTIVITY) document.removeEventListener(name, arm, true);
    };
    // The tab is a dependency so that a new idle time from Settings is read on leaving it.
  }, [open, tab, lock]);
}

/** The phone app: locked, then paired with a desktop, then its library and settings. */
export default function PhoneApp() {
  const [status, setStatus] = useState<PhoneStatus | null>(null);
  const [error, setError] = useState("");
  const [tab, setTab] = useState<Tab>("library");

  const refresh = useCallback(async () => {
    try {
      setStatus(await phoneApi.status());
      setError("");
    } catch (e) {
      setError(phoneErrorMessage(e));
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const lock = useCallback(async () => {
    await phoneApi.lock().catch(() => {});
    setTab("library");
    await refresh();
  }, [refresh]);

  useAutoLock(status?.vault === "open", tab, lock);

  if (!status) {
    return (
      <main className="phone phone-center">
        {error ? (
          <p className="error" role="alert">
            {error}
          </p>
        ) : (
          <span className="brand-mark" aria-label="Loading" />
        )}
      </main>
    );
  }
  if (status.vault !== "open") return <LockScreen create={status.vault === "none"} onOpen={() => void refresh()} />;
  if (!status.desktop) return <PairScreen onPaired={() => void refresh()} />;

  return (
    <div className="phone">
      <main className="phone-body">
        {tab === "library" ? (
          <LibraryScreen desktop={status.desktop} />
        ) : (
          <SettingsScreen desktop={status.desktop} onForgotten={() => void refresh()} onLock={() => void lock()} />
        )}
      </main>
      <nav className="phone-tabs" aria-label="Sections">
        <button type="button" aria-current={tab === "library" ? "page" : undefined} onClick={() => setTab("library")}>
          <Icon name="film" size={20} />
          <span>Library</span>
        </button>
        <button type="button" aria-current={tab === "settings" ? "page" : undefined} onClick={() => setTab("settings")}>
          <Icon name="settings" size={20} />
          <span>Settings</span>
        </button>
        <button type="button" onClick={() => void lock()}>
          <Icon name="lock" size={20} />
          <span>Lock</span>
        </button>
      </nav>
    </div>
  );
}
