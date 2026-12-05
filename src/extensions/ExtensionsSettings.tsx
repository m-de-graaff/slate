import { useEffect, useRef, useState } from "react";
import { entryUrl, extensionError, extensionsApi, type Installed, type Offered } from "./api";
import ExtensionFrame from "./ExtensionFrame";
import { runsHere } from "./ExtensionRuntime";

type Props = {
  ephemeral: boolean;
  /** The installed extensions changed: the rest of the app follows. */
  onChange?: (extensions: Installed[]) => void;
  /** An extension whose settings were asked for: opened and brought in sight. A new `n` asks again. */
  show?: { id: string; n: number } | null;
};

/** The largest file read: the backend refuses more. */
const MAX_FILE = 32 * 1024 * 1024;

export function ExtensionIcon({ extension, size = 16 }: { extension: Installed["manifest"]; size?: number }) {
  if (extension.icon) {
    return <img className="extension-icon" src={entryUrl(extension.id, extension.icon)} width={size} height={size} alt="" />;
  }
  return (
    <span className="extension-icon letter" aria-hidden="true" style={{ width: size, height: size }}>
      {extension.name.slice(0, 1).toUpperCase()}
    </span>
  );
}

export default function ExtensionsSettings({ ephemeral, onChange, show = null }: Props) {
  const [extensions, setExtensions] = useState<Installed[] | null>(null);
  const [offer, setOffer] = useState<{ file: Uint8Array; items: Offered[] } | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [removing, setRemoving] = useState<string | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const shownRow = useRef<HTMLLIElement>(null);

  // The list arrives after the first render, so this waits for it: only a row that is there
  // can be scrolled to.
  const loaded = extensions !== null;
  useEffect(() => {
    if (!show || !loaded) return;
    setOpen(show.id);
    shownRow.current?.scrollIntoView?.({ block: "nearest" });
  }, [show?.id, show?.n, loaded]);

  useEffect(() => {
    let cancelled = false;
    void extensionsApi
      .list()
      .then((all) => !cancelled && setExtensions(all))
      .catch(() => !cancelled && setExtensions([]));
    return () => {
      cancelled = true;
    };
  }, []);

  function apply(all: Installed[]) {
    setExtensions(all);
    onChange?.(all);
  }

  async function run(action: () => Promise<Installed[]>) {
    setError("");
    setBusy(true);
    try {
      apply(await action());
      return true;
    } catch (e) {
      setError(extensionError(e));
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function pick(file: File | undefined) {
    if (!file) return;
    setError("");
    setOffer(null);
    if (file.size > MAX_FILE) {
      setError(extensionError("bad_extension"));
      return;
    }
    setBusy(true);
    try {
      const bytes = new Uint8Array(await file.arrayBuffer());
      setOffer({ file: bytes, items: await extensionsApi.inspect(bytes) });
    } catch (e) {
      setError(extensionError(e));
    } finally {
      setBusy(false);
      if (input.current) input.current.value = "";
    }
  }

  const missing = offer?.items.flatMap((item) => item.change.missing) ?? [];

  return (
    <section className="extensions-settings">
      <h2>Extensions</h2>
      <p>
        Extensions add features to Slate. They are kept in this profile, encrypted with the rest of it, and can
        only do what they asked for when you installed them.
      </p>
      {ephemeral && <p className="note">In an ephemeral session, extensions are gone when you lock or close the app.</p>}
      <input
        ref={input}
        type="file"
        accept=".slate"
        hidden
        aria-label="Extension file"
        onChange={(e) => void pick(e.target.files?.[0])}
      />
      <button type="button" disabled={busy} onClick={() => input.current?.click()}>
        Install from a file
      </button>
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}

      {offer && (
        <div className="extension-offer" role="group" aria-label="Install extensions">
          {offer.items.map((item) => (
            <div key={item.manifest.id} className="extension-offered">
              <h3>
                {item.change.from === null ? "Install" : "Update"} {item.manifest.name} {item.manifest.version}?
              </h3>
              {item.manifest.description && <p>{item.manifest.description}</p>}
              {item.change.from !== null && <p className="note">Installed now: version {item.change.from}.</p>}
              {item.change.permissions.length === 0 ? (
                <p className="note">It asks for nothing beyond its own pages.</p>
              ) : (
                <>
                  <p className="extension-asks">It will be able to:</p>
                  <ul className="permission-list">
                    {item.change.permissions.map((asked) => (
                      <li key={asked.permission}>
                        {asked.says}
                        {asked.added && <span className="permission-new"> (new in this version)</span>}
                      </li>
                    ))}
                  </ul>
                </>
              )}
              {item.change.missing.length > 0 && (
                <p className="error">Needs {item.change.missing.join(", ")} installed first.</p>
              )}
            </div>
          ))}
          <div className="row">
            <button
              type="button"
              className="primary"
              disabled={busy || missing.length > 0}
              onClick={() => void run(() => extensionsApi.install(offer.file)).then((done) => done && setOffer(null))}
            >
              {offer.items.length === 1 ? "Install" : `Install all ${offer.items.length}`}
            </button>
            <button type="button" disabled={busy} onClick={() => setOffer(null)}>
              Cancel
            </button>
          </div>
        </div>
      )}

      {extensions && extensions.length === 0 && !offer && <p className="note">No extensions are installed.</p>}
      {extensions && extensions.length > 0 && (
        <ul className="extension-list">
          {extensions.map((extension) => {
            const { manifest } = extension;
            const hasSettings = runsHere(extension, "settings");
            return (
              <li key={manifest.id} ref={show?.id === manifest.id ? shownRow : undefined}>
                <div className="extension-row">
                  <ExtensionIcon extension={manifest} size={20} />
                  <div className="extension-about">
                    <span className="extension-name">
                      {manifest.name} <span className="note">{manifest.version}</span>
                    </span>
                    {manifest.description && <span className="note">{manifest.description}</span>}
                  </div>
                  <label className="check">
                    <input
                      type="checkbox"
                      checked={extension.enabled}
                      disabled={busy}
                      aria-label={`${manifest.name} on`}
                      onChange={(e) => void run(() => extensionsApi.setEnabled(manifest.id, e.target.checked))}
                    />
                  </label>
                </div>
                <div className="row extension-actions">
                  {hasSettings && (
                    <button
                      type="button"
                      className="ghost"
                      aria-expanded={open === manifest.id}
                      onClick={() => setOpen((current) => (current === manifest.id ? null : manifest.id))}
                    >
                      Settings
                    </button>
                  )}
                  {removing === manifest.id ? (
                    <>
                      <span className="note">Remove it and everything it stored?</span>
                      <button
                        type="button"
                        className="danger"
                        disabled={busy}
                        onClick={() => void run(() => extensionsApi.remove(manifest.id)).then(() => setRemoving(null))}
                      >
                        Remove {manifest.name}
                      </button>
                      <button type="button" disabled={busy} onClick={() => setRemoving(null)}>
                        Keep
                      </button>
                    </>
                  ) : (
                    <button type="button" className="ghost danger" onClick={() => setRemoving(manifest.id)}>
                      Remove
                    </button>
                  )}
                </div>
                {hasSettings && open === manifest.id && <ExtensionFrame extension={extension} entry="settings" fit />}
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
