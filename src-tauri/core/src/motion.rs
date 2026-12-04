//! Pure: making a script from a video's motion. Frames go in small and grey; out come the
//! moments the main up-and-down movement turns, as funscript actions. See "Local script
//! making" in `docs/plans/2026-12-04-device-sync.md`.

use crate::scripts::Action;

/// Frames are this many pixels wide and high, one byte of grey each.
pub const SIZE: usize = 96;
/// Frames per second they are taken at.
pub const FPS: f64 = 24.0;

const BLOCK: usize = 12;
const BLOCKS: usize = SIZE / BLOCK;
const CELLS: usize = BLOCKS * BLOCKS;
/// How far, in pixels, a block is looked for up and down, and sideways, from one frame to the next.
const SEARCH_Y: i32 = 5;
const SEARCH_X: i32 = 1;
/// Below this mean difference from its own average a block is too plain to follow.
const MIN_TEXTURE: f32 = 6.0;
/// The window, in frames, over which the moving region is chosen.
const WINDOW: usize = 96;
/// The neighbourhood, in frames, a turn is measured against: two seconds either side.
const REACH: usize = 48;
/// Drift is what is left after taking away the average over this many frames either side.
const DRIFT: usize = 36;
/// Smaller movements than this, in pixels, are not strokes.
const MIN_STROKE: f32 = 1.5;

/// Collects the vertical movement of every block, frame by frame.
#[derive(Default)]
pub struct Motion {
    previous: Option<Vec<u8>>,
    /// Per frame after the first: each block's vertical movement, in pixels (down is
    /// positive), or NaN where the block is too plain to tell.
    shifts: Vec<[f32; CELLS]>,
}

impl Motion {
    /// Adds the next frame. Frames of the wrong size are ignored.
    pub fn push(&mut self, frame: &[u8]) {
        if frame.len() != SIZE * SIZE {
            return;
        }
        if let Some(previous) = &self.previous {
            self.shifts.push(block_shifts(previous, frame));
        }
        self.previous = Some(frame.to_vec());
    }

    pub fn frames(&self) -> usize {
        self.shifts.len() + usize::from(self.previous.is_some())
    }

    /// The script: one action at every turn of the main movement.
    pub fn script(&self) -> Vec<Action> {
        let speed = region_speed(&self.shifts);
        let position = positions(&speed);
        turns(&position)
            .into_iter()
            .map(|(frame, pos)| Action { at: ((frame + 1) as f64 * 1000.0 / FPS).round() as u64, pos })
            .collect()
    }
}

fn sad(a: &[u8], ax: usize, ay: usize, b: &[u8], bx: usize, by: usize) -> u32 {
    let mut sum = 0u32;
    for row in 0..BLOCK {
        let ra = &a[(ay + row) * SIZE + ax..][..BLOCK];
        let rb = &b[(by + row) * SIZE + bx..][..BLOCK];
        sum += ra.iter().zip(rb).map(|(x, y)| x.abs_diff(*y) as u32).sum::<u32>();
    }
    sum
}

fn texture(frame: &[u8], x0: usize, y0: usize) -> f32 {
    let pixels = || (0..BLOCK).flat_map(move |row| frame[(y0 + row) * SIZE + x0..][..BLOCK].iter().map(|p| *p as f32));
    let mean = pixels().sum::<f32>() / (BLOCK * BLOCK) as f32;
    pixels().map(|p| (p - mean).abs()).sum::<f32>() / (BLOCK * BLOCK) as f32
}

/// How far each block of `previous` moved down to reach `current`.
fn block_shifts(previous: &[u8], current: &[u8]) -> [f32; CELLS] {
    let mut out = [f32::NAN; CELLS];
    let limit = (SIZE - BLOCK) as i32;
    for by in 0..BLOCKS {
        for bx in 0..BLOCKS {
            let (x0, y0) = (bx * BLOCK, by * BLOCK);
            if texture(previous, x0, y0) < MIN_TEXTURE {
                continue;
            }
            let at = |dx: i32, dy: i32| -> Option<u32> {
                let (x, y) = (x0 as i32 + dx, y0 as i32 + dy);
                ((0..=limit).contains(&x) && (0..=limit).contains(&y))
                    .then(|| sad(previous, x0, y0, current, x as usize, y as usize))
            };
            let still = at(0, 0).unwrap_or(u32::MAX);
            let mut best = (0, 0, still);
            for dy in -SEARCH_Y..=SEARCH_Y {
                for dx in -SEARCH_X..=SEARCH_X {
                    if let Some(cost) = at(dx, dy) {
                        if cost < best.2 {
                            best = (dx, dy, cost);
                        }
                    }
                }
            }
            // Standing still wins near-ties: noise is not movement.
            if still as f32 <= best.2 as f32 * 1.03 {
                out[by * BLOCKS + bx] = 0.0;
                continue;
            }
            let (dx, dy, cost) = best;
            // Between whole pixels: the bottom of a parabola through the neighbours.
            let fine = match (at(dx, dy - 1), at(dx, dy + 1)) {
                (Some(up), Some(down)) => {
                    let (up, down, mid) = (up as f32, down as f32, cost as f32);
                    let curve = up - 2.0 * mid + down;
                    if curve > 0.0 { ((up - down) / (2.0 * curve)).clamp(-0.5, 0.5) } else { 0.0 }
                }
                _ => 0.0,
            };
            out[by * BLOCKS + bx] = dy as f32 + fine;
        }
    }
    out
}

/// The speed of the main movement in each frame: per window, the mean of the blocks that move
/// most, each turned to agree in direction with the one that moves most of all.
fn region_speed(shifts: &[[f32; CELLS]]) -> Vec<f32> {
    let mut out = Vec::with_capacity(shifts.len());
    for window in shifts.chunks(WINDOW) {
        let value = |frame: &[f32; CELLS], cell: usize| if frame[cell].is_nan() { 0.0 } else { frame[cell] };
        let energy: Vec<f32> = (0..CELLS).map(|cell| window.iter().map(|f| value(f, cell).abs()).sum()).collect();
        let (strongest, most) = energy.iter().copied().enumerate().fold((0, 0.0f32), |a, (i, e)| if e > a.1 { (i, e) } else { a });
        // Less than a stroke's worth of movement in the whole window: nothing is happening.
        if most < MIN_STROKE * 2.0 {
            out.extend(std::iter::repeat_n(0.0, window.len()));
            continue;
        }
        let chosen: Vec<(usize, f32)> = (0..CELLS)
            .filter(|&cell| energy[cell] >= most * 0.5)
            .map(|cell| {
                let agree: f32 = window.iter().map(|f| value(f, cell) * value(f, strongest)).sum();
                (cell, if agree < 0.0 { -1.0 } else { 1.0 })
            })
            .collect();
        for frame in window {
            let known: Vec<f32> = chosen.iter().filter(|(c, _)| !frame[*c].is_nan()).map(|(c, sign)| frame[*c] * sign).collect();
            out.push(if known.is_empty() { 0.0 } else { known.iter().sum::<f32>() / known.len() as f32 });
        }
    }
    out
}

fn mean_around(values: &[f32], i: usize, reach: usize) -> f32 {
    let (from, to) = (i.saturating_sub(reach), (i + reach + 1).min(values.len()));
    values[from..to].iter().sum::<f32>() / (to - from) as f32
}

/// Where the movement is, up being high: speed added up, without slow drift, lightly smoothed.
fn positions(speed: &[f32]) -> Vec<f32> {
    let mut place = 0.0f32;
    let raw: Vec<f32> = speed
        .iter()
        .map(|v| {
            place -= v;
            place
        })
        .collect();
    let steady: Vec<f32> = (0..raw.len()).map(|i| raw[i] - mean_around(&raw, i, DRIFT)).collect();
    (0..steady.len()).map(|i| mean_around(&steady, i, 1)).collect()
}

fn range_around(values: &[f32], i: usize) -> (f32, f32) {
    let (from, to) = (i.saturating_sub(REACH), (i + REACH + 1).min(values.len()));
    values[from..to].iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)))
}

/// The turns: frames where the movement reverses by enough of its local range, each with a
/// position from 0 to 100 within that range.
fn turns(position: &[f32]) -> Vec<(usize, u8)> {
    let mut found: Vec<usize> = Vec::new();
    let (mut direction, mut extreme) = (0i8, 0usize);
    for i in 1..position.len() {
        let (lo, hi) = range_around(position, i);
        let needed = ((hi - lo) * 0.3).max(MIN_STROKE);
        let (p, e) = (position[i], position[extreme]);
        match direction {
            0 if (p - position[0]).abs() > needed => {
                direction = if p > position[0] { 1 } else { -1 };
                found.push(0);
                extreme = i;
            }
            1 if p > e => extreme = i,
            1 if e - p > needed => {
                found.push(extreme);
                direction = -1;
                extreme = i;
            }
            -1 if p < e => extreme = i,
            -1 if p - e > needed => {
                found.push(extreme);
                direction = 1;
                extreme = i;
            }
            _ => {}
        }
    }
    if direction != 0 {
        found.push(extreme);
    }
    found
        .into_iter()
        .map(|i| {
            let (lo, hi) = range_around(position, i);
            let pos = if hi - lo < MIN_STROKE { 50.0 } else { (position[i] - lo) / (hi - lo) * 100.0 };
            (i, pos.round().clamp(0.0, 100.0) as u8)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Grey noise that does not repeat: something blocks can be matched on.
    fn noise(seed: u32, n: usize) -> Vec<u8> {
        let mut state = seed;
        (0..n)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 24) as u8
            })
            .collect()
    }

    /// A still background with a textured band in the middle columns, moved down by `offset`
    /// pixels (between pixels too).
    fn frame(background: &[u8], band: &[u8], offset: f32) -> Vec<u8> {
        let mut out = background.to_vec();
        let tall = SIZE * 2;
        for y in 0..SIZE {
            let from = y as f32 - offset + (SIZE / 2) as f32;
            let (row, frac) = (from.floor() as usize, from - from.floor());
            for x in 24..72 {
                let a = band[(row % tall) * SIZE + x] as f32;
                let b = band[((row + 1) % tall) * SIZE + x] as f32;
                out[y * SIZE + x] = (a + (b - a) * frac).round() as u8;
            }
        }
        out
    }

    fn smooth(texture: Vec<u8>, width: usize) -> Vec<u8> {
        // A little blur, as a camera gives: block matching wants gradients, not pure noise.
        (0..texture.len())
            .map(|i| {
                let (x, y) = (i % width, i / width);
                let mut sum = 0u32;
                let mut n = 0u32;
                for (dx, dy) in [(0i32, 0i32), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    if nx >= 0 && ny >= 0 && (nx as usize) < width && (ny as usize) < texture.len() / width {
                        sum += texture[ny as usize * width + nx as usize] as u32;
                        n += 1;
                    }
                }
                (sum / n) as u8
            })
            .collect()
    }

    #[test]
    fn a_block_that_moves_down_is_measured() {
        let background = smooth(noise(1, SIZE * SIZE), SIZE);
        let band = smooth(noise(2, SIZE * SIZE * 2), SIZE);
        let shifts = block_shifts(&frame(&background, &band, 0.0), &frame(&background, &band, 3.0));
        let middle = shifts[3 * BLOCKS + 3];
        assert!((middle - 3.0).abs() < 0.3, "the band moved 3 px down, measured {middle}");
        assert_eq!(shifts[3 * BLOCKS], 0.0, "the background stood still");
    }

    #[test]
    fn plain_blocks_are_not_guessed_at() {
        let flat = vec![128u8; SIZE * SIZE];
        assert!(block_shifts(&flat, &flat).iter().all(|s| s.is_nan()));
    }

    #[test]
    fn an_up_and_down_movement_becomes_alternating_strokes_on_its_beat() {
        let background = smooth(noise(3, SIZE * SIZE), SIZE);
        let band = smooth(noise(4, SIZE * SIZE * 2), SIZE);
        let mut motion = Motion::default();
        // Six seconds of one stroke a second, 8 px each way.
        for i in 0..(6.0 * FPS) as usize {
            let t = i as f64 / FPS;
            motion.push(&frame(&background, &band, (8.0 * (t * std::f64::consts::TAU).sin()) as f32));
        }
        let script = motion.script();
        assert!((10..=14).contains(&script.len()), "two turns a second, got {script:?}");
        let inner = &script[1..script.len() - 1];
        for pair in inner.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            assert!((a.pos > 70 && b.pos < 30) || (a.pos < 30 && b.pos > 70), "alternates fully: {script:?}");
            let gap = b.at - a.at;
            assert!((380..=620).contains(&gap), "half a second apart, got {gap} in {script:?}");
        }
        // The band is highest (offset most negative) at t = 0.75 s: the top of a stroke.
        let top = inner.iter().find(|a| a.pos > 70).unwrap();
        let phase = top.at % 1000;
        assert!((650..=850).contains(&phase), "turns at the top of the movement, got {phase} in {script:?}");
    }

    #[test]
    fn a_still_video_makes_no_strokes() {
        let background = smooth(noise(5, SIZE * SIZE), SIZE);
        let mut motion = Motion::default();
        for _ in 0..100 {
            motion.push(&background);
        }
        assert_eq!(motion.script(), [], "nothing moves");
        assert_eq!(motion.frames(), 100);
    }
}
