import { useEffect, useState } from "react";
import { errorMessage } from "../api";
import { lastSeenText, syncApi, type SharingStatus } from "./api";

type Props = { ephemeral: boolean };

export default function PhoneSettings({ ephemeral }: Props) {
  const [status, setStatus] = useState<SharingStatus | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (ephemeral) return;
    let cancelled = false;
    const refresh = () =>
      void syncApi.status().then((next) => {
        if (!cancelled) setStatus(next);
      });
    refresh();
    const unlisten = syncApi.onDevicesChanged(refresh);
    return () => {
      cancelled = true;
      void unlisten.then((stop) => stop());
    };
  }, [ephemeral]);

  // While a pairing code is shown, count down and drop it when it runs out.
  const pairing = status?.pairing_left ?? null;
  useEffect(() => {
    if (pairing === null) return;
    const timer = window.setTimeout(() => {
      if (pairing <= 1) void syncApi.status().then(setStatus);
      else setStatus((current) => current && { ...current, pairing_left: pairing - 1 });
    }, 1000);
    return () => window.clearTimeout(timer);
  }, [pairing]);

  async function run(action: () => Promise<SharingStatus>) {
    setError("");
    setBusy(true);
    try {
      setStatus(await action());
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="phone-settings">
      <h2>Phone</h2>
      {ephemeral ? (
        <p className="note">Not available in an ephemeral session.</p>
      ) : (
        status && (
          <>
            <label className="check">
              <input
                type="checkbox"
                checked={status.on}
                disabled={busy}
                onChange={(e) => void run(e.target.checked ? syncApi.start : syncApi.stop)}
              />
              Let paired phones on this network open this profile's videos
            </label>
            <p className="note">
              Phone access stays on only while this profile is open; locking the app switches it off. Everything
              sent is encrypted with a key only paired phones have.
            </p>
            {status.on && (
              <div className="phone-panel">
                <div className="row phone-address">
                  <span>
                    Listening on <code>{status.address}</code>
                  </span>
                  {!status.qr && (
                    <button type="button" disabled={busy} onClick={() => void run(syncApi.pair)}>
                      Pair a phone
                    </button>
                  )}
                </div>
                {status.qr && (
                  <div className="pairing">
                    <div
                      className="qr"
                      role="img"
                      aria-label="Pairing code"
                      // Made by the app from its own pairing text; contains no outside input.
                      dangerouslySetInnerHTML={{ __html: status.qr }}
                    />
                    <div>
                      <p>Scan this with Slate on your phone.</p>
                      <p className="note">
                        It works once, for {status.pairing_left} more second{status.pairing_left === 1 ? "" : "s"}.
                      </p>
                    </div>
                  </div>
                )}
              </div>
            )}
            {status.devices.length > 0 && (
              <>
                <h3>Paired phones</h3>
                <ul className="device-list">
                  {status.devices.map((device) => (
                    <li key={device.id}>
                      <div>
                        <span className="device-name">{device.name}</span>
                        <span className="note">{lastSeenText(device.last_seen)}</span>
                      </div>
                      <button
                        type="button"
                        className="danger"
                        aria-label={`Remove ${device.name}`}
                        onClick={() => void run(() => syncApi.removeDevice(device.id))}
                      >
                        Remove
                      </button>
                    </li>
                  ))}
                </ul>
              </>
            )}
          </>
        )
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
