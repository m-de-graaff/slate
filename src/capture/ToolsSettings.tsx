import type { ToolsStatus } from "./api";

type Props = { tools: ToolsStatus | null };

export default function ToolsSettings({ tools }: Props) {
  return (
    <section className="tools-settings">
      <h2>Saving videos</h2>
      {tools && (
        <>
          <ul className="tool-list">
            <li>
              <span className={tools.ffmpeg ? "dot ok" : "dot missing"} aria-hidden="true" />
              ffmpeg: {tools.ffmpeg ? "found" : "not found"}
            </li>
            <li>
              <span className={tools.ytdlp ? "dot ok" : "dot missing"} aria-hidden="true" />
              yt-dlp: {tools.ytdlp ? "found" : "not found (optional)"}
            </li>
          </ul>
          <p className="note">
            The app looks in <code>{tools.folder}</code> first, then on the PATH. ffmpeg saves what a page plays; yt-dlp
            finds the video on sites where the page does not show it directly. Both connect through the app,
            and what they save is encrypted as it arrives.
          </p>
        </>
      )}
    </section>
  );
}
