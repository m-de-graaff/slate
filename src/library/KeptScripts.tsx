import { useEffect, useState } from "react";
import { errorMessage } from "../api";
import Icon from "../Icon";
import { hapticsApi, type KeptScript } from "../haptics/api";
import { formatDuration, type Video } from "./api";

type Props = {
  /** The library's videos, to attach a script to. */
  videos: Video[];
};

/** The scripts kept in the vault: export one, attach it to a video, or delete it. */
export default function KeptScripts({ videos }: Props) {
  const [kept, setKept] = useState<KeptScript[] | null>(null);
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  const [confirming, setConfirming] = useState<number | null>(null);

  useEffect(() => {
    let cancelled = false;
    void hapticsApi
      .kept()
      .then((all) => !cancelled && setKept(all ?? []))
      .catch((e) => !cancelled && setError(errorMessage(e)));
    return () => {
      cancelled = true;
    };
  }, []);

  async function run(action: () => Promise<string | void>) {
    setError("");
    setNote("");
    try {
      const said = await action();
      if (said) setNote(said);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  const host = (page: string | null) => {
    if (!page) return null;
    try {
      return new URL(page).hostname.replace(/^www\./, "");
    } catch {
      return null;
    }
  };

  return (
    <>
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      {note && (
        <p className="note" role="status">
          {note}
        </p>
      )}
      {kept !== null && kept.length === 0 && (
        <div className="library-empty">
          <Icon name="pulse" size={28} />
          <p>Scripts you keep appear here. Apply one from a site, or use Keep in vault in Downloads.</p>
        </div>
      )}
      {kept !== null && kept.length > 0 && (
        <ul className="kept-list" aria-label="Kept scripts">
          {kept.map((script) => (
            <li key={script.id} className="kept-row">
              <span className="media-icon" aria-hidden="true">
                <Icon name="pulse" size={16} />
              </span>
              <span className="media-name" title={script.name}>
                {script.name}
                <span className="media-host">
                  {[`${script.actions} moves`, formatDuration(script.duration_ms), host(script.page)].filter(Boolean).join(" · ")}
                </span>
              </span>
              {videos.length > 0 && (
                <select
                  aria-label={`Attach ${script.name} to a video`}
                  value=""
                  onChange={(e) => {
                    const video = videos.find((v) => v.id === Number(e.target.value));
                    if (!video) return;
                    void run(async () => {
                      const done = await hapticsApi.attachKept(script.id, video.id);
                      return done ? `Attached to ${video.title || video.site}.` : "That script could not be attached.";
                    });
                  }}
                >
                  <option value="">Attach to video…</option>
                  {videos.map((v) => (
                    <option key={v.id} value={v.id}>
                      {v.title || v.site}
                    </option>
                  ))}
                </select>
              )}
              <button
                type="button"
                className="ghost small"
                onClick={() =>
                  void run(async () => {
                    const path = await hapticsApi.exportKept(script.id);
                    return path ? `Saved to ${path}. That file is outside Slate's vault.` : undefined;
                  })
                }
              >
                Export file
              </button>
              {confirming === script.id ? (
                <>
                  <button
                    type="button"
                    className="small danger"
                    onClick={() =>
                      void run(async () => {
                        await hapticsApi.deleteKept(script.id);
                        setKept((all) => (all ?? []).filter((s) => s.id !== script.id));
                        setConfirming(null);
                      })
                    }
                  >
                    Delete for good
                  </button>
                  <button type="button" className="ghost small" onClick={() => setConfirming(null)}>
                    Keep
                  </button>
                </>
              ) : (
                <button type="button" className="ghost small" aria-label={`Delete ${script.name}`} onClick={() => setConfirming(script.id)}>
                  Delete
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
    </>
  );
}
