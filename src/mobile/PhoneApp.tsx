import { useCallback, useEffect, useState } from "react";
import { errorMessage } from "../api";
import Icon from "../Icon";
import { phoneApi, type PhoneStatus } from "./api";
import LibraryScreen from "./LibraryScreen";
import LockScreen from "./LockScreen";
import PairScreen from "./PairScreen";
import SettingsScreen from "./SettingsScreen";

type Tab = "library" | "settings";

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
      setError(errorMessage(e));
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  async function lock() {
    await phoneApi.lock().catch(() => {});
    setTab("library");
    await refresh();
  }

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
