import { useEffect, useState } from "react";
import { errorMessage } from "../api";
import { updatesApi, type Available, type UpdateStatus } from "./api";

/** The app's version and, once updates are on, a newer one to install. */
export default function UpdateSettings() {
  const [status, setStatus] = useState<UpdateStatus | null>(null);
  // undefined: not asked yet; null: this version is the newest.
  const [available, setAvailable] = useState<Available | null | undefined>(undefined);
  const [busy, setBusy] = useState<"checking" | "installing" | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let cancelled = false;
    void updatesApi
      .status()
      .then((s) => !cancelled && setStatus(s))
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);

  async function run(what: "checking" | "installing", action: () => Promise<void>) {
    setError("");
    setBusy(what);
    try {
      await action();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  }

  if (!status) return null;

  return (
    <section className="update-settings">
      <h2>Version</h2>
      <p>Slate {status.version}</p>
      {!status.enabled ? (
        <p className="note">Slate does not look for updates yet. To update, run the newer installer; your profiles stay as they are.</p>
      ) : available ? (
        <>
          <p>
            Slate {available.version} is ready to install. Slate locks, installs it and opens again.
          </p>
          {available.notes && <p className="note">{available.notes}</p>}
          <button type="button" className="small" disabled={busy !== null} onClick={() => void run("installing", updatesApi.install)}>
            {busy === "installing" ? "Installing…" : `Install ${available.version}`}
          </button>
        </>
      ) : (
        <>
          {available === null && <p className="note">This is the newest version.</p>}
          <button
            type="button"
            className="small"
            disabled={busy !== null}
            onClick={() => void run("checking", async () => setAvailable(await updatesApi.check()))}
          >
            {busy === "checking" ? "Checking…" : "Check for updates"}
          </button>
        </>
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
