import { useEffect, useRef, useState } from "react";
import { entryUrl, type Installed } from "./api";
import { extensionHost } from "./host";

type Props = {
  extension: Installed;
  entry: "view" | "settings" | "background" | "bar" | "player";
  /**
   * Grow to the height of the page inside, as a section of a longer screen does. A bar and a
   * strip in the player are as tall as the page says too, up to a limit set in the styles.
   */
  fit?: boolean;
};

/**
 * A page of an extension, in a frame that can run scripts and nothing else: no origin of its
 * own, no way to the app's window, to other frames or to the network. What it may do, it asks
 * for by message; see `host.ts`. Its files are served with the same limits in their own
 * policy, so the frame does not depend on this attribute alone.
 */
export default function ExtensionFrame({ extension, entry, fit = false }: Props) {
  const ref = useRef<HTMLIFrameElement>(null);
  const [height, setHeight] = useState<number | null>(null);
  const { manifest } = extension;
  const file = manifest.entries[entry]?.file;

  useEffect(() => {
    const frame = ref.current?.contentWindow;
    if (!frame || !file) return;
    return extensionHost.attach(frame, manifest, entry === "background", fit ? setHeight : undefined);
    // The manifest of an installed version does not change; a new version has a new hash.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [manifest.id, extension.sha256, file, entry, fit]);

  if (!file) return null;
  const background = entry === "background";
  // The bar under the toolbar and the strip in the player have their own looks; the others
  // fill the place they are given, or are a section of it when they fit their page.
  const kind = entry === "bar" || entry === "player" || background ? entry : fit ? "fit" : "";
  return (
    <iframe
      ref={ref}
      // A new version is a new page: never the old one kept alive.
      key={extension.sha256}
      className={kind ? `extension-frame ${kind}` : "extension-frame"}
      title={background ? `${manifest.name}, running` : entry === "bar" ? `${manifest.name} bar` : manifest.name}
      sandbox="allow-scripts"
      referrerPolicy="no-referrer"
      src={entryUrl(manifest.id, file)}
      style={fit && height !== null ? { height } : undefined}
      aria-hidden={background || undefined}
      tabIndex={background ? -1 : undefined}
    />
  );
}
