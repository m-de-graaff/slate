import { useEffect } from "react";
import type { Installed } from "./api";
import ExtensionFrame from "./ExtensionFrame";
import { extensionHost } from "./host";

/** True if `extension` has a page of this kind that runs on the desktop. */
export function runsHere(extension: Installed, entry: "view" | "settings" | "background"): boolean {
  const on = extension.manifest.entries[entry]?.on;
  return extension.enabled && (on === "desktop" || on === "both");
}

/**
 * Keeps the extensions of the open profile running: listens for what their pages ask, and
 * holds the background page of each one that is switched on, out of sight but laid out (see
 * `.extension-backgrounds` in the styles for why). It lives inside the browser
 * screen, so locking the app takes every extension page down with it.
 */
export default function ExtensionRuntime({ extensions }: { extensions: Installed[] }) {
  useEffect(() => {
    const onMessage = (event: MessageEvent) => extensionHost.handle(event);
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, []);

  return (
    <div className="extension-backgrounds" aria-hidden="true" inert>
      {extensions
        .filter((extension) => runsHere(extension, "background"))
        .map((extension) => (
          <ExtensionFrame key={extension.manifest.id} extension={extension} entry="background" />
        ))}
    </div>
  );
}
