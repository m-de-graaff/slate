# Tuning a made script: design

Status: built, tested (unit, self-test) and checked in the preview on 2026-12-05: region and tuning in `motion`; `script_make(video, area)`, `script_shape`, `script_keep`, with unit and self-test checks. `script_feel`, and the player strip (`src/library/MakeStrip.tsx`). Closing the strip keeps the script made first: the job attaches it as it always has. Completes phase 3 of `2026-12-04-device-sync.md`, which
promised a region the user marks and a preview to adjust. Today "Make one" tracks the whole
frame and attaches the result straight away.

## The problem

Whole-frame tracking picks the blocks that move most. It goes wrong when something else moves
more than the action: a moving camera, a second person, hands. The user can see what was
meant, but has no way to say so, and no way to judge a made script before a device runs it.

## What the user does

1. In the player, **Make one** now opens a strip under the video instead of starting at once:
   - The video, paused, with a rectangle over it: "Drag over the part that moves." It starts
     as the whole frame, so pressing **Make** without dragging does what it does today.
   - **Make** starts the job; the progress shows in the same strip.
2. When it finishes, the strip shows the result before anything is attached:
   - A graph of the strokes over the video's length, with the playhead on it. Playing the
     video moves the playhead; clicking the graph seeks.
   - Three controls, each re-shaping the result instantly, without tracking again:
     - **Strength**: how far the strokes reach (scales positions around 50).
     - **Detail**: how small a reversal still counts as a stroke (`MIN_STROKE`).
     - **Smoothness**: the smoothing window.
   - **Feel it**: plays the result on the device from the current point, while the video
     plays, without attaching it.
   - **Use it** attaches it as "Made by Slate". **Try another area** goes back to step 1.
     Closing the strip throws the result away.

## How

- **Region.** `motion::Motion::with_region(x, y, w, h)` in 96×96 frame units. Only blocks
  whose centre lies inside count; the per-window "moves most" choice runs among those. The
  whole frame is the default, so today's behaviour is the same code path.
- **Two stages.** Split `Motion::script()` into:
  - `signal() -> Vec<f32>`: the per-frame vertical motion of the chosen blocks. This is the
    slow part (block matching), done once per region.
  - `shape(signal, Tuning) -> Vec<Action>`: integrate, remove drift, smooth, find turns,
    scale. Pure and fast (milliseconds for an hour of video), so the sliders call it on
    every change.
  - `Tuning { strength, detail, smoothness }`, with today's constants as the defaults.
- **Job.** The make job keeps the signal in memory once done (an hour at 24 fps is under
  100k floats). New commands:
  - `script_make(video, region)`: region added.
  - `script_shape(tuning) -> Shaped { actions, graph }`: `graph` is the positions sampled to
    at most 600 points for drawing.
  - `script_feel(on)`: plays the shaped result as the library source without attaching it.
  - `script_keep()`: attaches the current shape; `script_make_cancel` drops it.
- **Privacy.** Nothing leaves the machine; the signal is dropped on lock with the job.

## Tests

- `motion`: a synthetic clip with a big moving square outside the region and a small one
  inside; with the region, the script follows the small one.
- `shape`: higher detail gives fewer actions; strength 0.5 halves the range around 50.
- Frontend: drawing a region sends it in frame units; sliders call `script_shape`; Use it
  calls `script_keep`.
- Self-test: make from the saved clip with a region, shape, keep.

## Not in this

Tracking side-to-side motion, several regions, or cuts between scenes: each is its own step
once this exists.
