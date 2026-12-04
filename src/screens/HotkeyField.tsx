import { useEffect, useRef, useState } from "react";
import { api } from "../api";

type Props = {
  id: string;
  value: string;
  onChange: (value: string) => void;
};

const MODIFIER_CODES = /^(Control|Shift|Alt|Meta|OS)(Left|Right)?$/;

/** The name the backend reads for a key, from `KeyboardEvent.code`. */
export function keyName(code: string): string {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit\d$/.test(code)) return code.slice(5);
  return code;
}

/** Keys that are fine as a panic key on their own; anything else would take over typing. */
function standsAlone(key: string): boolean {
  return /^F\d{1,2}$/.test(key) || ["Pause", "ScrollLock", "Insert", "PrintScreen"].includes(key);
}

type Held = { ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean };

function modifiers(event: Held): string[] {
  const parts: string[] = [];
  if (event.ctrlKey) parts.push("Ctrl");
  if (event.altKey) parts.push("Alt");
  if (event.shiftKey) parts.push("Shift");
  if (event.metaKey) parts.push("Super");
  return parts;
}

/** How a part of a combination is shown. */
function label(part: string): string {
  if (part === "Mouse4") return "Mouse 4 (back)";
  if (part === "Mouse5") return "Mouse 5 (forward)";
  if (part === "Mouse3") return "Middle click";
  if (part === "Super") return "Win";
  return part;
}

/**
 * The panic key, chosen by pressing it: click, then press a combination such as Ctrl+Shift+3,
 * or a side mouse button. Escape cancels.
 */
export default function HotkeyField({ id, value, onChange }: Props) {
  const [recording, setRecording] = useState(false);
  const [held, setHeld] = useState<string[]>([]);
  const [hint, setHint] = useState("");
  const button = useRef<HTMLButtonElement>(null);
  const change = useRef(onChange);
  change.current = onChange;

  useEffect(() => {
    if (!recording) return;
    void api.setHotkeyPaused(true).catch(() => {});

    const finish = (combo: string | null) => {
      if (combo) change.current(combo);
      setRecording(false);
      setHeld([]);
    };

    const onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      const mods = modifiers(event);
      if (MODIFIER_CODES.test(event.code)) {
        setHeld(mods);
        return;
      }
      if (event.code === "Escape" && mods.length === 0) {
        finish(null);
        return;
      }
      const key = keyName(event.code);
      if (!key) return;
      if (mods.length === 0 && !standsAlone(key)) {
        setHint(`${label(key)} on its own would stop it being typed. Hold Ctrl, Alt or Shift with it.`);
        return;
      }
      setHint("");
      finish([...mods, key].join("+"));
    };
    const onKeyUp = (event: KeyboardEvent) => setHeld(modifiers(event));
    const onMouseDown = (event: MouseEvent) => {
      const mods = modifiers(event);
      const name = event.button === 3 ? "Mouse4" : event.button === 4 ? "Mouse5" : event.button === 1 ? "Mouse3" : null;
      if (name === null) {
        // An ordinary click elsewhere gives up; one on the field itself is left to it.
        if (event.button === 0 && event.target !== button.current && !button.current?.contains(event.target as Node)) finish(null);
        return;
      }
      event.preventDefault();
      if (name === "Mouse3" && mods.length === 0) {
        setHint("Middle click on its own is used too often. Hold Ctrl, Alt or Shift with it.");
        return;
      }
      setHint("");
      finish([...mods, name].join("+"));
    };
    // Side buttons also mean back and forward; that must not happen while choosing.
    const swallow = (event: MouseEvent) => {
      if (event.button === 3 || event.button === 4) event.preventDefault();
    };

    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("mousedown", onMouseDown, true);
    window.addEventListener("mouseup", swallow, true);
    window.addEventListener("auxclick", swallow, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("mousedown", onMouseDown, true);
      window.removeEventListener("mouseup", swallow, true);
      window.removeEventListener("auxclick", swallow, true);
      void api.setHotkeyPaused(false).catch(() => {});
    };
  }, [recording]);

  const parts = recording ? held : value.split("+").filter(Boolean);

  return (
    <>
      <button
        ref={button}
        id={id}
        type="button"
        className={`hotkey-field${recording ? " recording" : ""}`}
        aria-label={recording ? "Panic key: press a key or mouse button" : `Panic key: ${parts.map(label).join(" + ")}. Click to change`}
        onClick={() => {
          setHint("");
          setRecording((now) => !now);
        }}
        onBlur={() => setRecording(false)}
      >
        <span className="hotkey-keys">
          {parts.map((part, i) => (
            <kbd key={`${part}-${i}`}>{label(part)}</kbd>
          ))}
          {recording && <span className="hotkey-prompt">{held.length ? "…" : "Press a key or mouse button"}</span>}
        </span>
        <span className="hotkey-action">{recording ? "Esc to cancel" : "Change"}</span>
      </button>
      {hint && <p className="note">{hint}</p>}
    </>
  );
}
