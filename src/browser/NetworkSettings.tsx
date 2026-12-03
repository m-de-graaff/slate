import { useEffect, useState } from "react";
import { errorMessage } from "../api";
import { browserApi, type NetworkStatus } from "./api";

const CHOICES = [
  { value: "cloudflare", label: "Cloudflare (encrypted)" },
  { value: "adguard", label: "AdGuard (encrypted)" },
  { value: "dnssb", label: "DNS.SB (encrypted)" },
  { value: "system", label: "Windows (not encrypted)" },
];

export default function NetworkSettings() {
  const [status, setStatus] = useState<NetworkStatus | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let cancelled = false;
    void browserApi.networkStatus().then((current) => {
      if (!cancelled) setStatus(current);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  async function choose(dns: string) {
    setError("");
    try {
      setStatus(await browserApi.setDns(dns));
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  return (
    <section className="network-settings">
      <h2>Network</h2>
      {status && (
        <>
          <label htmlFor="dns-choice">Look up site names with</label>
          <select id="dns-choice" value={status.dns} onChange={(e) => void choose(e.target.value)}>
            {CHOICES.map((choice) => (
              <option key={choice.value} value={choice.value}>
                {choice.label}
              </option>
            ))}
          </select>
          <p className="note">
            {status.dns === "system"
              ? "Windows looks site names up. They are sent unencrypted, and Windows keeps a list of the names it looked up recently."
              : "Site names are looked up over an encrypted connection and never reach Windows. The provider you choose sees the names. Your network can still see which sites you connect to."}
          </p>
          <p>
            Refused since the app started: {status.refused_filter} connections to listed hosts,{" "}
            {status.refused_service} to services of the browser engine.
          </p>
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
