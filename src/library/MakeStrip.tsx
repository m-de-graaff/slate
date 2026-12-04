import { useEffect, useRef, useState, type PointerEvent, type RefObject } from "react";
import { errorMessage } from "../api";
import { DEFAULT_TUNING, hapticsApi, type Area, type MakeStatus, type Shaped, type Tuning } from "../haptics/api";
import { posterUrl } from "./api";

const WHOLE: Area = { x: 0, y: 0, width: 1, height: 1 };
/** Smaller than this (as a share of the frame) a drag is taken as a click: the whole frame. */
const MIN_SIDE = 0.08;

type Props = {
  video: number;
  hasThumb: boolean;
  videoRef: RefObject<HTMLVideoElement | null>;
  /** The job for this video, if one is running or finished. */
  making: MakeStatus | null;
  onMake: (area: Area) => void;
  onCancel: () => void;
  /** The shaped script was attached. */
  onKept: () => void;
  onClose: () => void;
};

/**
 * Under the player: mark the part of the frame that moves, make a script from it, then shape
 * it (strength, detail, smoothness), feel it on the device, and keep it. See
 * docs/plans/2026-12-05-made-script-tuning.md.
 */
export default function MakeStrip({ video, hasThumb, videoRef, making, onMake, onCancel, onKept, onClose }: Props) {
  const [area, setArea] = useState<Area>(WHOLE);
  const [tuning, setTuning] = useState<Tuning>(DEFAULT_TUNING);
  const [shaped, setShaped] = useState<Shaped | null>(null);
  const [feeling, setFeeling] = useState(false);
  const [error, setError] = useState("");
  const [again, setAgain] = useState(false);
  const running = making?.state === "running";
  const done = making?.state === "done" && !again;

  // Each change of tuning shapes the script again; while feeling, the device plays the new one.
  useEffect(() => {
    if (!done) return;
    let cancelled = false;
    void hapticsApi
      .shape(tuning)
      .then((next) => {
        if (cancelled) return;
        setShaped(next);
        // Forgotten (the app locked since): it has to be made again.
        if (next === null) setAgain(true);
      })
      .catch(() => {});
    if (feeling) void hapticsApi.feel(tuning).catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [done, tuning, feeling]);

  // Leaving with the device on the unkept script: back to the attached one.
  const feelingRef = useRef(feeling);
  feelingRef.current = feeling;
  useEffect(
    () => () => {
      if (feelingRef.current) void hapticsApi.load(video).catch(() => {});
    },
    [video],
  );

  async function stopFeeling() {
    setFeeling(false);
    await hapticsApi.load(video).catch(() => {});
  }

  async function keep() {
    setError("");
    try {
      await hapticsApi.keep(tuning);
      setFeeling(false);
      onKept();
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  function tryAgain() {
    if (feeling) void stopFeeling();
    setShaped(null);
    setAgain(true);
  }

  function make() {
    setAgain(false);
    setShaped(null);
    onMake(area);
  }

  return (
    <section className="make-strip" aria-label="Make a script">
      {running ? (
        <div className="make-row">
          <span className="sync-text">
            Making a script from the video's motion…
            <span className="muted"> {Math.round((making?.progress ?? 0) * 100)}%</span>
          </span>
          <div className="make-progress" aria-hidden="true">
            <span style={{ width: `${Math.round((making?.progress ?? 0) * 100)}%` }} />
          </div>
          <button type="button" className="ghost small" onClick={onCancel}>
            Stop
          </button>
        </div>
      ) : done ? (
        <>
          <Graph shaped={shaped} videoRef={videoRef} />
          <div className="make-sliders">
            <Slider label="Strength" hint="How far each stroke reaches" value={tuning.strength} onChange={(strength) => setTuning((t) => ({ ...t, strength }))} />
            <Slider label="Detail" hint="Lower keeps smaller strokes" value={tuning.detail} onChange={(detail) => setTuning((t) => ({ ...t, detail }))} />
            <Slider label="Smoothness" hint="Evens out jitter" value={tuning.smoothness} onChange={(smoothness) => setTuning((t) => ({ ...t, smoothness }))} />
          </div>
          <div className="make-row">
            <span className="sync-text muted">{shaped ? `${shaped.actions} moves` : "Shaping…"}</span>
            <button
              type="button"
              className={feeling ? "filter-toggle small on" : "filter-toggle small"}
              aria-pressed={feeling}
              onClick={() => (feeling ? void stopFeeling() : setFeeling(true))}
            >
              Feel it
            </button>
            <button type="button" className="ghost small" onClick={tryAgain}>
              Try another area
            </button>
            <button type="button" className="primary small" onClick={() => void keep()} disabled={!shaped || shaped.actions < 4}>
              Use it
            </button>
          </div>
        </>
      ) : (
        <>
          <AreaPicker video={video} hasThumb={hasThumb} area={area} onChange={setArea} />
          <div className="make-row">
            <span className="sync-text muted">
              {area === WHOLE ? "Drag over the part that moves, or use the whole frame." : "Only motion inside the box is followed."}
            </span>
            {area !== WHOLE && (
              <button type="button" className="ghost small" onClick={() => setArea(WHOLE)}>
                Whole frame
              </button>
            )}
            <button type="button" className="ghost small" onClick={onClose}>
              Cancel
            </button>
            <button type="button" className="primary small" onClick={make}>
              Make
            </button>
          </div>
        </>
      )}
      {making?.state === "failed" && !running && (
        <p className="error" role="alert">
          {making.error}
        </p>
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}

function Slider({ label, hint, value, onChange }: { label: string; hint: string; value: number; onChange: (value: number) => void }) {
  return (
    <label className="make-slider" title={hint}>
      <span>{label}</span>
      <input type="range" min={0} max={100} value={Math.round(value * 100)} aria-label={label} onChange={(e) => onChange(Number(e.target.value) / 100)} />
    </label>
  );
}

/** The video's still, with a box dragged over it. */
function AreaPicker({ video, hasThumb, area, onChange }: { video: number; hasThumb: boolean; area: Area; onChange: (area: Area) => void }) {
  const start = useRef<{ x: number; y: number } | null>(null);

  function at(event: PointerEvent<HTMLDivElement>) {
    const box = event.currentTarget.getBoundingClientRect();
    if (box.width <= 0 || box.height <= 0) return null;
    const clamp = (v: number) => Math.min(1, Math.max(0, v));
    return { x: clamp((event.clientX - box.left) / box.width), y: clamp((event.clientY - box.top) / box.height) };
  }

  function drag(event: PointerEvent<HTMLDivElement>, end: boolean) {
    const from = start.current;
    const to = at(event);
    if (!from || !to) return;
    const next = { x: Math.min(from.x, to.x), y: Math.min(from.y, to.y), width: Math.abs(to.x - from.x), height: Math.abs(to.y - from.y) };
    if (end) {
      start.current = null;
      onChange(next.width < MIN_SIDE || next.height < MIN_SIDE ? WHOLE : next);
    } else {
      onChange(next);
    }
  }

  const whole = area.width >= 1 && area.height >= 1;
  return (
    <div
      className="make-area"
      onPointerDown={(event) => {
        start.current = at(event);
        event.currentTarget.setPointerCapture?.(event.pointerId);
      }}
      onPointerMove={(event) => start.current && drag(event, false)}
      onPointerUp={(event) => drag(event, true)}
    >
      {hasThumb ? <img src={posterUrl(video)} alt="" draggable={false} /> : <div className="make-area-blank">No still for this video: drag where the motion is</div>}
      {!whole && (
        <div
          className="make-area-box"
          style={{ left: `${area.x * 100}%`, top: `${area.y * 100}%`, width: `${area.width * 100}%`, height: `${area.height * 100}%` }}
        />
      )}
    </div>
  );
}

/** The shaped strokes over the video's length, with where the video is now; a click seeks. */
function Graph({ shaped, videoRef }: { shaped: Shaped | null; videoRef: RefObject<HTMLVideoElement | null> }) {
  const [at, setAt] = useState(0);
  useEffect(() => {
    const element = videoRef.current;
    if (!element) return;
    const update = () => setAt(element.duration > 0 ? element.currentTime / element.duration : 0);
    element.addEventListener("timeupdate", update);
    update();
    return () => element.removeEventListener("timeupdate", update);
  }, [videoRef]);

  const points = shaped?.graph ?? [];
  const n = Math.max(points.length - 1, 1);
  const line = points.map((p, i) => `${(i / n) * 1000},${100 - p}`).join(" ");
  return (
    <svg
      className="make-graph"
      viewBox="0 0 1000 100"
      preserveAspectRatio="none"
      role="img"
      aria-label={shaped ? `The script's strokes, ${shaped.actions} moves` : "The script's strokes"}
      onClick={(event) => {
        const element = videoRef.current;
        const box = event.currentTarget.getBoundingClientRect();
        if (!element || box.width <= 0 || !(element.duration > 0)) return;
        element.currentTime = ((event.clientX - box.left) / box.width) * element.duration;
      }}
    >
      <polyline points={line} fill="none" vectorEffect="non-scaling-stroke" />
      <line className="make-graph-head" x1={at * 1000} x2={at * 1000} y1={0} y2={100} vectorEffect="non-scaling-stroke" />
    </svg>
  );
}
