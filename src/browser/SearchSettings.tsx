import { useEffect, useState } from "react";
import { api, errorMessage } from "../api";

export const ENGINES = [
  { value: "duckduckgo", label: "DuckDuckGo" },
  { value: "startpage", label: "Startpage" },
  { value: "brave", label: "Brave Search" },
  { value: "mojeek", label: "Mojeek" },
];

export default function SearchSettings() {
  const [engine, setEngine] = useState<string | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let cancelled = false;
    void api.getSettings().then((settings) => {
      if (!cancelled && settings) setEngine(settings.search);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  async function choose(next: string) {
    setError("");
    try {
      setEngine((await api.setSearchEngine(next)).search);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  return (
    <section className="search-settings">
      <h2>Search</h2>
      {engine !== null && (
        <>
          <label htmlFor="search-engine">Search from the address bar with</label>
          <select id="search-engine" value={engine} onChange={(e) => void choose(e.target.value)}>
            {ENGINES.map((choice) => (
              <option key={choice.value} value={choice.value}>
                {choice.label}
              </option>
            ))}
          </select>
          <p className="note">None of these keep a profile of what you search. Searches go through the app like every page.</p>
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
