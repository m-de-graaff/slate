import { useEffect, useState } from "react";
import { errorMessage } from "../api";
import { browserApi, type BlockingStatus } from "./api";

export default function BlockingSettings() {
  const [status, setStatus] = useState<BlockingStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let cancelled = false;
    void browserApi.blockingStatus().then((current) => {
      if (!cancelled) setStatus(current);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  async function update() {
    setBusy(true);
    setError("");
    try {
      setStatus(await browserApi.updateLists());
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="blocking-settings">
      <h2>Blocking</h2>
      {status && (
        <p>
          {status.fetched_at === null
            ? "Using the filter lists built into the app."
            : `Filter lists updated on ${new Date(status.fetched_at * 1000).toLocaleDateString()}.`}
        </p>
      )}
      <p className="note">
        Updating downloads EasyList and EasyPrivacy from easylist.to. That site sees your network
        address, as any site you visit does.
      </p>
      <button type="button" disabled={busy || status === null} onClick={() => void update()}>
        {busy ? "Updating…" : "Update lists"}
      </button>
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
