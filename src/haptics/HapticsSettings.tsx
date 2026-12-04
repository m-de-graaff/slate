import { useEffect, useState, type FormEvent } from "react";
import { errorMessage } from "../api";
import { browserApi } from "../browser/api";
import { hapticsApi, type BluetoothStatus, type HapticDevice, type HapticPrefs, type HapticStatus } from "./api";

function kindOf(device: HapticDevice): string {
  if (device.linear > 0) return "Strokes";
  const kinds = [...new Set(device.scalars)].map((k) => k.toLowerCase());
  return kinds.length ? kinds.join(", ") : "No features Slate can use";
}

/** Settings → Sync: devices over Slate's own Bluetooth or through Intiface, and how they follow a video. */
export default function HapticsSettings() {
  const [status, setStatus] = useState<HapticStatus | null>(null);
  const [bluetooth, setBluetooth] = useState<BluetoothStatus | null>(null);
  const [prefs, setPrefs] = useState<HapticPrefs | null>(null);
  const [address, setAddress] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [saved, setSaved] = useState("");
  const [folder, setFolder] = useState("");
  const [count, setCount] = useState<number | null>(null);
  // Signed in to EroScripts in the app's browser; null until known.
  const [eroscripts, setEroscripts] = useState<boolean | null>(null);
  const [eroNote, setEroNote] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void hapticsApi
      .status()
      .then(({ status, bluetooth, prefs }) => {
        if (cancelled) return;
        setStatus(status);
        setBluetooth(bluetooth);
        setPrefs(prefs);
        setAddress(prefs.address);
        setFolder(prefs.folder);
        if (prefs.folder) void hapticsApi.folderCount().then((n) => !cancelled && setCount(n));
        void hapticsApi
          .onlineStatus()
          .then((s) => {
            if (cancelled) return;
            setEroscripts(s.eroscripts);
            setEroNote(s.note);
          })
          .catch(() => {});
      })
      .catch((e) => !cancelled && setError(errorMessage(e)));
    return () => {
      cancelled = true;
    };
  }, []);

  // While Bluetooth is on or Intiface connected, devices come and go.
  const watching = Boolean(status?.connected || bluetooth?.on);
  useEffect(() => {
    if (!watching) return;
    const timer = window.setInterval(() => {
      void hapticsApi.status().then(({ status, bluetooth }) => {
        setStatus(status);
        setBluetooth(bluetooth);
      });
    }, 2000);
    return () => window.clearInterval(timer);
  }, [watching]);

  async function switchBluetooth(on: boolean) {
    setBusy(true);
    try {
      setBluetooth(await hapticsApi.bluetooth(on));
      setPrefs((p) => (p ? { ...p, bluetooth: on } : p));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  async function connect(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError("");
    try {
      const next = await hapticsApi.connect(address);
      setStatus(next);
      if (next.error) setError(next.error);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  async function disconnect() {
    await hapticsApi.disconnect();
    setStatus((s) => (s ? { ...s, connected: false, devices: [] } : s));
  }

  async function savePrefs(next: HapticPrefs) {
    setPrefs(next);
    try {
      setPrefs(await hapticsApi.setPrefs(next));
      setSaved("Saved.");
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function saveFolder(event: FormEvent) {
    event.preventDefault();
    if (!prefs) return;
    setCount(null);
    await savePrefs({ ...prefs, folder: folder.trim() });
    if (folder.trim()) setCount(await hapticsApi.folderCount());
  }

  if (!status || !prefs || !bluetooth) return error ? <p className="error">{error}</p> : null;

  const devices = [...bluetooth.devices, ...status.devices];

  return (
    <>
      <section aria-labelledby="haptic-bluetooth">
        <h2 id="haptic-bluetooth">Bluetooth</h2>
        <label className="check">
          <input type="checkbox" checked={bluetooth.on} disabled={busy} onChange={(e) => void switchBluetooth(e.target.checked)} />
          Connect The Handy and Svakom Sam Neo 2 over Bluetooth
        </label>
        <p className="note">
          Slate finds and drives these itself, with no other app. Turn the device on and keep it near this computer. If Intiface is
          running, close it first: a device takes one connection at a time.
        </p>
        {bluetooth.on && (
          <div className="haptics-connected">
            <span className={bluetooth.devices.length ? "status-dot on" : "status-dot"} aria-hidden="true" />
            <span aria-live="polite">
              {bluetooth.searching
                ? "Looking for devices…"
                : bluetooth.devices.length
                  ? `${bluetooth.devices.length} connected`
                  : "No devices found."}
            </span>
            {!bluetooth.searching && (
              <button type="button" className="ghost small" onClick={() => void hapticsApi.scan()}>
                Look again
              </button>
            )}
          </div>
        )}
        {bluetooth.error && (
          <p className="error" role="alert">
            {bluetooth.error}
          </p>
        )}
      </section>

      {devices.length > 0 && (
        <section aria-labelledby="haptic-devices">
          <h2 id="haptic-devices">Devices</h2>
          <ul className="haptic-devices">
            {devices.map((device) => (
              <li key={device.index}>
                <span className="haptic-name">
                  {device.name}
                  <span className="muted">{kindOf(device)}</span>
                </span>
                <button type="button" className="small" onClick={() => void hapticsApi.test(device.index)}>
                  Test
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}

      <section className="haptics-connection">
        <h2>Intiface</h2>
        <p className="note">
          For other devices: <strong>Intiface Central</strong>, running on this computer with its server started. Pair them there;
          Slate plays scripts on whatever it offers.
        </p>
        {status.connected ? (
          <div className="haptics-connected">
            <span className="status-dot on" aria-hidden="true" />
            <span>
              Connected to {status.server || "Intiface"}
              <span className="muted"> · {address}</span>
            </span>
            <button type="button" className="ghost small" onClick={() => void hapticsApi.scan()}>
              Look for devices
            </button>
            <button type="button" className="ghost small" onClick={() => void disconnect()}>
              Disconnect
            </button>
          </div>
        ) : (
          <form className="haptics-connect" onSubmit={connect}>
            <label htmlFor="intiface-address">Server address</label>
            <div className="row">
              <input id="intiface-address" type="text" spellCheck={false} value={address} onChange={(e) => setAddress(e.target.value)} />
              <button type="submit" className="primary" disabled={busy || !address.trim()}>
                {busy ? "Connecting…" : "Connect"}
              </button>
            </div>
          </form>
        )}
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
      </section>

      {status.connected && status.devices.length === 0 && (
        <p className="note">No devices from Intiface yet. Turn one on and pair it there, or press Look for devices.</p>
      )}

      <section aria-labelledby="script-folder">
        <h2 id="script-folder">Your scripts</h2>
        <p className="note">
          A folder of <code>.funscript</code> files on this computer. Slate looks through it by name and offers the script that fits
          the video you watch.
        </p>
        <form className="haptics-connect" onSubmit={(e) => void saveFolder(e)}>
          <label htmlFor="script-folder-path">Folder</label>
          <div className="row">
            <input
              id="script-folder-path"
              type="text"
              spellCheck={false}
              placeholder="D:\Scripts"
              value={folder}
              onChange={(e) => setFolder(e.target.value)}
            />
            <button type="submit" disabled={folder.trim() === prefs.folder}>
              Save
            </button>
          </div>
        </form>
        {prefs.folder && count !== null && (
          <p className="note">{count === 0 ? "No scripts found there. Check the folder." : `${count} ${count === 1 ? "script" : "scripts"} found.`}</p>
        )}
        <label className="check">
          <input
            type="checkbox"
            checked={prefs.mark_pages}
            disabled={!prefs.folder && !prefs.online}
            onChange={(e) => void savePrefs({ ...prefs, mark_pages: e.target.checked })}
          />
          Mark videos on web pages that have a script
        </label>
        <p className="note">
          The page can see these marks, but never your scripts' names.
          {prefs.online && " With looking online on, the other videos on a page are looked up too, a few at a time."}
        </p>
      </section>

      <section aria-labelledby="script-online">
        <h2 id="script-online">Online</h2>
        <label className="check">
          <input type="checkbox" checked={prefs.online} onChange={(e) => void savePrefs({ ...prefs, online: e.target.checked })} />
          Look the videos on a page up online
        </label>
        <p className="note">
          For marks on pages that list videos: Slate searches FapTap by each video's title, and EroScripts too while you are signed in to it
          here. Those sites see the titles and your internet address, as any site you visit does; EroScripts also sees that the searches
          are yours. Finding a script for the video you are watching is the Script Finder extension's work: install it under Extensions.
        </p>
        {eroscripts !== null && (
          <p className="note">
            {eroscripts ? "EroScripts: signed in, searched with your account." : "EroScripts: not signed in, so not searched. Its scripts are for members only."}
            {eroscripts && eroNote && ` Last lookup: ${eroNote}.`}
            {!eroscripts && (
              <>
                {" "}
                <button type="button" className="ghost small" onClick={() => void browserApi.open("https://discuss.eroscripts.com/login")}>
                  Sign in in a tab
                </button>
              </>
            )}
          </p>
        )}
      </section>

      <section aria-labelledby="haptic-feel">
        <h2 id="haptic-feel">Feel</h2>
        <label htmlFor="haptic-offset">Timing: {prefs.offset_ms > 0 ? `${prefs.offset_ms} ms early` : prefs.offset_ms < 0 ? `${-prefs.offset_ms} ms late` : "in step"}</label>
        <input
          id="haptic-offset"
          type="range"
          min={-500}
          max={500}
          step={10}
          value={prefs.offset_ms}
          onChange={(e) => setPrefs({ ...prefs, offset_ms: Number(e.target.value) })}
          onPointerUp={() => void savePrefs(prefs)}
          onKeyUp={() => void savePrefs(prefs)}
        />
        <p className="note">Move it right if the device lags behind the picture.</p>
        <label htmlFor="haptic-low">Range: {prefs.low}% to {prefs.high}%</label>
        <div className="row range-pair">
          <input
            id="haptic-low"
            aria-label="Lowest point"
            type="range"
            min={0}
            max={100}
            value={prefs.low}
            onChange={(e) => setPrefs({ ...prefs, low: Math.min(Number(e.target.value), prefs.high) })}
            onPointerUp={() => void savePrefs(prefs)}
            onKeyUp={() => void savePrefs(prefs)}
          />
          <input
            aria-label="Highest point"
            type="range"
            min={0}
            max={100}
            value={prefs.high}
            onChange={(e) => setPrefs({ ...prefs, high: Math.max(Number(e.target.value), prefs.low) })}
            onPointerUp={() => void savePrefs(prefs)}
            onKeyUp={() => void savePrefs(prefs)}
          />
        </div>
        <p className="note">
          The part of the stroke used; for devices that buzz or squeeze instead, the strength. {saved}
        </p>
      </section>
    </>
  );
}
