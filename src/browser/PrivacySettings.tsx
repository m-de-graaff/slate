import { useEffect, useState } from "react";
import { errorMessage } from "../api";
import { browserApi, type HistoryStatus } from "./api";

type Props = { ephemeral: boolean };

export default function PrivacySettings({ ephemeral }: Props) {
  const [status, setStatus] = useState<HistoryStatus | null>(null);
  const [done, setDone] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    let cancelled = false;
    void browserApi.historyStatus().then((current) => {
      if (!cancelled) setStatus(current);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  async function run(action: () => Promise<HistoryStatus | void>, message = "") {
    setError("");
    setDone("");
    try {
      const next = await action();
      if (next) setStatus(next);
      setDone(message);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  return (
    <section className="privacy-settings">
      <h2>Privacy</h2>
      {ephemeral && (
        <p className="note">Nothing from this session is kept: it is erased when the app locks.</p>
      )}
      {status && (
        <>
          <label className="check">
            <input
              type="checkbox"
              checked={status.enabled}
              onChange={(e) => void run(() => browserApi.setHistoryEnabled(e.target.checked))}
            />
            Remember visited pages
          </label>
          <p>{status.count === 1 ? "1 page remembered." : `${status.count} pages remembered.`}</p>
        </>
      )}
      <div className="row">
        <button type="button" onClick={() => void run(() => browserApi.clearHistory())}>
          Clear history
        </button>
        <button type="button" onClick={() => void run(() => browserApi.clearCookies(), "Signed out of all sites.")}>
          Sign out of all sites
        </button>
      </div>
      <p className="note">Signing out removes every saved login. Open pages stay open until reloaded.</p>
      {done && <p role="status">{done}</p>}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
