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

/// The part of the frame to follow, in frame pixels (0 to `SIZE`). Blocks whose centre lies
/// inside count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl Region {
    pub const WHOLE: Region = Region { x: 0, y: 0, width: SIZE, height: SIZE };

    /// The blocks inside; the whole frame if none are (a region too small to hold a centre).
    fn cells(&self) -> Vec<usize> {
        let inside = |start: usize, length: usize, centre: usize| centre >= start && centre < start.saturating_add(length);
        let cells: Vec<usize> = (0..CELLS)
            .filter(|cell| {
                let (bx, by) = (cell % BLOCKS, cell / BLOCKS);
                inside(self.x, self.width, bx * BLOCK + BLOCK / 2) && inside(self.y, self.height, by * BLOCK + BLOCK / 2)
            })
            .collect();
        if cells.is_empty() { (0..CELLS).collect() } else { cells }
    }
}

impl Default for Region {
    fn default() -> Self {
        Region::WHOLE
    }
}

/// How a made script is shaped from the motion, adjustable after tracking.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// How far strokes reach, from 0 (all at 50) to 1 (the full local range).
    pub strength: f32,
    /// How large a reversal must be, as a share of the local range, to count as a stroke.
    pub detail: f32,
    /// Frames either side averaged when smoothing.
    pub smoothness: usize,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning { strength: 1.0, detail: 0.3, smoothness: 1 }
    }
}

/// Collects the vertical movement of every block, frame by frame.
#[derive(Default)]
pub struct Motion {
    region: Region,
    previous: Option<Vec<u8>>,
    /// Per frame after the first: each block's vertical movement, in pixels (down is
    /// positive), or NaN where the block is too plain to tell.
    shifts: Vec<[f32; CELLS]>,
}

impl Motion {
    /// Follows only what moves inside `region`.
    pub fn with_region(region: Region) -> Self {
        Motion { region, ..Motion::default() }
    }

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

    /// The speed of the main movement in each frame after the first. The slow part: keep it to
    /// shape the script again with other tuning.
    pub fn signal(&self) -> Vec<f32> {
        region_speed(&self.shifts, &self.region.cells())
    }

    /// The script with the usual tuning: one action at every turn of the main movement.
    pub fn script(&self) -> Vec<Action> {
        shape(&self.signal(), Tuning::default())
    }
}

/// The script for a motion `signal` (from [`Motion::signal`]) shaped by `tuning`. Fast.
pub fn shape(signal: &[f32], tuning: Tuning) -> Vec<Action> {
    let position = positions(signal, tuning.smoothness);
    let strength = tuning.strength.clamp(0.0, 1.0);
    turns(&position, tuning.detail.clamp(0.0, 1.0))
        .into_iter()
        .map(|(frame, pos)| Action {
            at: ((frame + 1) as f64 * 1000.0 / FPS).round() as u64,
            pos: (50.0 + (pos as f32 - 50.0) * strength).round().clamp(0.0, 100.0) as u8,
        })
        .collect()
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

/// The speed of the main movement in each frame: per window, the mean of the blocks among
/// `cells` that move most, each turned to agree in direction with the one that moves most.
fn region_speed(shifts: &[[f32; CELLS]], cells: &[usize]) -> Vec<f32> {
    let mut out = Vec::with_capacity(shifts.len());
    for window in shifts.chunks(WINDOW) {
        let value = |frame: &[f32; CELLS], cell: usize| if frame[cell].is_nan() { 0.0 } else { frame[cell] };
        let energy: Vec<f32> = (0..CELLS).map(|cell| window.iter().map(|f| value(f, cell).abs()).sum()).collect();
        let (strongest, most) =
            cells.iter().map(|&cell| (cell, energy[cell])).fold((cells[0], 0.0f32), |a, (i, e)| if e > a.1 { (i, e) } else { a });
        // Less than a stroke's worth of movement in the whole window: nothing is happening.
        if most < MIN_STROKE * 2.0 {
            out.extend(std::iter::repeat_n(0.0, window.len()));
            continue;
        }
        let chosen: Vec<(usize, f32)> = cells
            .iter()
            .copied()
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

/// Where the movement is, up being high: speed added up, without slow drift, smoothed over
/// `smoothness` frames either side.
fn positions(speed: &[f32], smoothness: usize) -> Vec<f32> {
    let mut place = 0.0f32;
    let raw: Vec<f32> = speed
        .iter()
        .map(|v| {
            place -= v;
            place
        })
        .collect();
    let steady: Vec<f32> = (0..raw.len()).map(|i| raw[i] - mean_around(&raw, i, DRIFT)).collect();
    (0..steady.len()).map(|i| mean_around(&steady, i, smoothness)).collect()
}

fn range_around(values: &[f32], i: usize) -> (f32, f32) {
    let (from, to) = (i.saturating_sub(REACH), (i + REACH + 1).min(values.len()));
    values[from..to].iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)))
}

/// The turns: frames where the movement reverses by at least `detail` of its local range, each
/// with a position from 0 to 100 within that range.
fn turns(position: &[f32], detail: f32) -> Vec<(usize, u8)> {
    let mut found: Vec<usize> = Vec::new();
    let (mut direction, mut extreme) = (0i8, 0usize);
    for i in 1..position.len() {
        let (lo, hi) = range_around(position, i);
        let needed = ((hi - lo) * detail).max(MIN_STROKE);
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

    /// Left half: `band` moved by `left`; right half: moved by `right`.
    fn halves(background: &[u8], band: &[u8], left: f32, right: f32) -> Vec<u8> {
        let (a, b) = (frame(background, band, left), frame(background, band, right));
        let mut out = background.to_vec();
        for y in 0..SIZE {
            for x in 0..SIZE {
                let i = y * SIZE + x;
                // The band in `frame` covers columns 24..72; widen each half over its side.
                let source = if x < SIZE / 2 { &a } else { &b };
                let column = if x < SIZE / 2 { 24 + x / 2 } else { 48 + (x - SIZE / 2) / 2 };
                out[i] = source[y * SIZE + column];
            }
        }
        out
    }

    fn two_movements(region: Region) -> Vec<Action> {
        let background = smooth(noise(7, SIZE * SIZE), SIZE);
        let band = smooth(noise(8, SIZE * SIZE * 2), SIZE);
        let mut motion = Motion::with_region(region);
        // Six seconds: the left half strokes once a second, 8 px; the right half once every
        // two seconds, 6 px.
        for i in 0..(6.0 * FPS) as usize {
            let t = i as f64 / FPS;
            let left = (8.0 * (t * std::f64::consts::TAU).sin()) as f32;
            let right = (6.0 * (t * std::f64::consts::PI).sin()) as f32;
            motion.push(&halves(&background, &band, left, right));
        }
        motion.script()
    }

    #[test]
    fn a_marked_region_follows_what_moves_there_not_what_moves_most() {
        let whole = two_movements(Region::WHOLE);
        assert!((10..=14).contains(&whole.len()), "the bigger, faster movement: {whole:?}");
        let right = two_movements(Region { x: SIZE / 2, y: 0, width: SIZE / 2, height: SIZE });
        assert!((4..=8).contains(&right.len()), "one turn a second on the right: {right:?}");
    }

    #[test]
    fn a_region_with_no_block_inside_means_the_whole_frame() {
        assert_eq!(Region { x: 0, y: 0, width: 2, height: 2 }.cells().len(), CELLS);
        assert_eq!(Region { x: SIZE / 2, y: 0, width: SIZE / 2, height: SIZE }.cells().len(), CELLS / 2);
    }

    #[test]
    fn tuning_reshapes_without_tracking_again() {
        let background = smooth(noise(3, SIZE * SIZE), SIZE);
        let band = smooth(noise(4, SIZE * SIZE * 2), SIZE);
        let mut motion = Motion::default();
        for i in 0..(6.0 * FPS) as usize {
            let t = i as f64 / FPS;
            // A big stroke a second, with a small wobble on top.
            let offset = 8.0 * (t * std::f64::consts::TAU).sin() + 1.5 * (t * 5.0 * std::f64::consts::TAU).sin();
            motion.push(&frame(&background, &band, offset as f32));
        }
        let signal = motion.signal();
        let usual = shape(&signal, Tuning::default());
        assert_eq!(usual, motion.script());
        let half = shape(&signal, Tuning { strength: 0.5, ..Tuning::default() });
        assert_eq!(half.len(), usual.len());
        assert!(half.iter().all(|a| (25..=75).contains(&a.pos)), "half strength stays near the middle: {half:?}");
        assert!(half.iter().any(|a| a.pos > 60), "but still moves: {half:?}");
        let coarse = shape(&signal, Tuning { detail: 0.8, ..Tuning::default() });
        let fine = shape(&signal, Tuning { detail: 0.05, ..Tuning::default() });
        assert!(coarse.len() <= usual.len() && usual.len() <= fine.len(), "{} {} {}", coarse.len(), usual.len(), fine.len());
        assert!(shape(&signal, Tuning { strength: 0.0, ..Tuning::default() }).iter().all(|a| a.pos == 50));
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
