import { useEffect, useState, type FormEvent } from "react";
import { errorMessage } from "../api";
import { browserApi } from "../browser/api";
import { scriptsApi, type MarkPrefs } from "./api";

/** Settings → Scripts: marks on the videos of web pages that have a script, and where they come from. */
export default function MarksSettings() {
  const [prefs, setPrefs] = useState<MarkPrefs | null>(null);
  const [error, setError] = useState("");
  const [folder, setFolder] = useState("");
  const [count, setCount] = useState<number | null>(null);
  // Signed in to EroScripts in the app's browser; null until known.
  const [eroscripts, setEroscripts] = useState<boolean | null>(null);
  const [eroNote, setEroNote] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void scriptsApi
      .marksPrefs()
      .then((prefs) => {
        if (cancelled) return;
        setPrefs(prefs);
        setFolder(prefs.folder);
        if (prefs.folder) void scriptsApi.folderCount().then((n) => !cancelled && setCount(n));
        void scriptsApi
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

  async function savePrefs(next: MarkPrefs) {
    setPrefs(next);
    setError("");
    try {
      setPrefs(await scriptsApi.setMarksPrefs(next));
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function saveFolder(event: FormEvent) {
    event.preventDefault();
    if (!prefs) return;
    setCount(null);
    await savePrefs({ ...prefs, folder: folder.trim() });
    if (folder.trim()) setCount(await scriptsApi.folderCount());
  }

  if (!prefs) return error ? <p className="error">{error}</p> : null;

  return (
    <>
      <section aria-labelledby="script-marks">
        <h2 id="script-marks">Marks</h2>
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
          A video is marked if a script in your folder fits its name, or if looking online finds one. The page can see these marks, but
          never your scripts' names.
          {prefs.online && " With looking online on, the other videos on a page are looked up too, a few at a time."}
        </p>
        <form className="marks-folder" onSubmit={(e) => void saveFolder(e)}>
          <label htmlFor="script-folder-path">Your scripts' folder</label>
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
        <p className="note">
          A folder of <code>.funscript</code> files on this computer, looked through by name.{" "}
          {prefs.folder && count !== null && (count === 0 ? "No scripts found there. Check the folder." : `${count} ${count === 1 ? "script" : "scripts"} found.`)}
        </p>
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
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
          are yours.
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

      <section aria-labelledby="script-devices">
        <h2 id="script-devices">Devices</h2>
        <p className="note">
          Playing a script on a device in step with a video, and finding one for the video you are watching, are extensions' work: Sync
          and Script Finder. Install them under Extensions; Sync has its own settings there, with its own folder of scripts.
        </p>
      </section>
    </>
  );
}
