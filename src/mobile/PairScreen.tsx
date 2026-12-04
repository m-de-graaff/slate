import { useState, type FormEvent } from "react";
import { phoneErrorMessage } from "./errors";
import Icon from "../Icon";
import { phoneApi } from "./api";

/** Pairs with a desktop by its QR code: scanned, or pasted. */
export default function PairScreen({ onPaired }: { onPaired: () => void }) {
  const [code, setCode] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function pair(text: string) {
    setError("");
    setBusy(true);
    try {
      await phoneApi.pair(text.trim());
      onPaired();
    } catch (e) {
      setError(phoneErrorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  async function scan() {
    setError("");
    try {
      const text = await phoneApi.scan();
      if (text) await pair(text);
    } catch (e) {
      setError(phoneErrorMessage(e));
    }
  }

  function paste(event: FormEvent) {
    event.preventDefault();
    if (code.trim()) void pair(code);
  }

  return (
    <main className="phone phone-center">
      <div className="phone-form">
        <span className="phone-glyph" aria-hidden="true">
          <Icon name="phone" size={22} />
        </span>
        <h1>Pair with your desktop</h1>
        <p className="muted">On the desktop, open Settings → Phones and turn sharing on. Then scan the code it shows. Both must be on the same Wi-Fi.</p>
        <button type="button" className="primary" onClick={() => void scan()} disabled={busy}>
          Scan the code
        </button>
        <form className="phone-paste" onSubmit={paste}>
          <input type="text" aria-label="Pairing code" placeholder="Or paste the code" value={code} onChange={(e) => setCode(e.target.value)} />
          <button type="submit" disabled={busy || !code.trim()}>
            Pair
          </button>
        </form>
        <p className="error" role="alert">
          {error}
        </p>
      </div>
    </main>
  );
}
