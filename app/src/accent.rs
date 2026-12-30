//! Slow motion and a closer look at the big moments of a clip: when the footage
//! runs slower, how close the picture gets, how effects are mixed across any
//! eliminations, and the sound at that pace. Nothing here is about one game or
//! about Windows; `render` does the drawing.

use crate::clip::TICKS_PER_MS;
use crate::scene::{Rect, SOUND_BLOCK};

/// How much longer footage takes in slow motion.
const SLOWER: f64 = 2.5;
/// How many times bigger the picture gets.
const CLOSER: f32 = 1.35;

/// How much footage plays after the last elim of the video before it ends.
pub const FINALE_TAIL_MS: i64 = 900;
/// Video and audio fade-to-black length at the end of a video ending on an elim.
pub const FADE_OUT_MS: i64 = 1_000;

/// Minimum time between two accented elims inside one clip.
const HIT_GAP_MS: i64 = 2_600;
/// Minimum time between two slow-motion hits inside one clip.
const SLOW_GAP_MS: i64 = 4_500;
/// Keep hits away from the very edges of a clip.
const EDGE_START_MS: i64 = 300;
const EDGE_END_MS: i64 = 200;

/// Smart reel splicing keeps this much footage after an action burst before
/// cutting out idle dead air, and this much before the next action burst.
pub const SPLICE_POST_MS: i64 = 1_500;
pub const SPLICE_PRE_MS: i64 = 2_200;
/// Minimum idle middle time removed to justify inserting a splice transition.
pub const SPLICE_MIN_CUT_MS: i64 = 2_500;
/// Minimum sub-segment duration so `transition::plan` always gets full transitions.
pub const SPLICE_MIN_SEG_MS: i64 = 2_000;

/// One kept sub-segment of a clip after smart splicing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpliceSegment {
    pub from_ms: i64,
    pub to_ms: i64,
    pub elims_ms: Vec<i64>,
}

/// Splits a clip around idle middle gaps between eliminations so long dead
/// stretches are cut out with transitions in a reel. Returns a single segment
/// unchanged when there is nothing worth cutting.
pub fn splice_clip(clip: &ClipInput) -> Vec<SpliceSegment> {
    let mut elims: Vec<i64> = clip.elims_ms.iter().copied().filter(|&t| t > clip.from_ms && t < clip.to_ms).collect();
    elims.sort_unstable();
    elims.dedup();
    if elims.len() < 2 || clip.to_ms - clip.from_ms < SPLICE_MIN_SEG_MS * 2 + SPLICE_MIN_CUT_MS {
        return vec![SpliceSegment { from_ms: clip.from_ms, to_ms: clip.to_ms, elims_ms: elims }];
    }
    let mut out = Vec::new();
    let mut seg_start = clip.from_ms;
    let mut seg_elims = vec![elims[0]];
    for &next in &elims[1..] {
        let prev = *seg_elims.last().unwrap();
        let cut_out = (prev + SPLICE_POST_MS).max(seg_start + SPLICE_MIN_SEG_MS);
        let cut_in = (next - SPLICE_PRE_MS).min(clip.to_ms - SPLICE_MIN_SEG_MS);
        if cut_in - cut_out >= SPLICE_MIN_CUT_MS && cut_out < next && cut_in > prev {
            out.push(SpliceSegment { from_ms: seg_start, to_ms: cut_out, elims_ms: std::mem::take(&mut seg_elims) });
            seg_start = cut_in;
            seg_elims.push(next);
        } else {
            seg_elims.push(next);
        }
    }
    out.push(SpliceSegment { from_ms: seg_start, to_ms: clip.to_ms, elims_ms: seg_elims });
    out
}

/// Something that comes up, stays for a while and goes away: in ms from the
/// moment.
struct Hump {
    from: f64,
    full: f64,
    until: f64,
    gone: f64,
}

/// The moment is known from the kill feed, which is read a little after the
/// elim: 0.2 s mostly, 0.6 s when it's hard to read. So most of it is before.
const SLOW: Hump = Hump { from: -1200.0, full: -900.0, until: 200.0, gone: 600.0 };
const NEAR: Hump = Hump { from: -1200.0, full: -700.0, until: 300.0, gone: 800.0 };

/// Slow, fast, slow, from 0 to 1.
fn rise(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The sum of `rise` from 0 to `x`.
fn risen(x: f64) -> f64 {
    let c = x.clamp(0.0, 1.0);
    c * c * c * (1.0 - c / 2.0) + (x - 1.0).max(0.0)
}

impl Hump {
    /// 0 to 1. When `stay` is true it stays at 1 instead of coming back down.
    fn at(&self, ms: f64, stay: bool) -> f64 {
        let up = rise((ms - self.from) / (self.full - self.from));
        if stay { up } else { up - rise((ms - self.until) / (self.gone - self.until)) }
    }

    /// The sum of `at` over all the ms before this one.
    fn sum(&self, ms: f64, stay: bool) -> f64 {
        let (up, down) = (self.full - self.from, self.gone - self.until);
        let rising = up * risen((ms - self.from) / up);
        if stay { rising } else { rising - down * risen((ms - self.until) / down) }
    }
}

/// One moment inside a clip that gets slow motion, a closer look, or both.
/// Times are in ticks, counted in the clip's file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    /// When it is. It may be outside the part of the file that's used.
    pub at: i64,
    pub slow: bool,
    pub zoom: bool,
    /// Stays slow and close through the end of the clip (last elim of the video).
    pub stay: bool,
}

/// What happens at the accented moments of a clip. By itself: nothing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Accent {
    pub hits: Vec<Hit>,
}

const TICKS: f64 = TICKS_PER_MS as f64;

impl Accent {
    /// A single accent hit that rises and falls back.
    pub fn one(at: i64, slow: bool, zoom: bool) -> Self {
        Self { hits: vec![Hit { at, slow, zoom, stay: false }] }
    }

    /// Does any hit run in slow motion?
    pub fn has_slow(&self) -> bool {
        self.hits.iter().any(|h| h.slow)
    }

    /// When the footage at `t` shows, on a clock that runs along with it until
    /// slow motion starts.
    fn shows(&self, t: f64) -> f64 {
        let extra: f64 = self.hits.iter().filter(|h| h.slow).map(|h| SLOW.sum((t - h.at as f64) / TICKS, h.stay)).sum();
        t + (SLOWER - 1.0) * extra * TICKS
    }

    /// The other way round: the footage that shows at `t`.
    fn footage(&self, t: f64) -> f64 {
        if !self.has_slow() || self.shows(t) <= t {
            return t;
        }
        let (mut a, mut b, mut step) = (t, t, TICKS * 1000.0);
        while self.shows(a) > t {
            b = a;
            a -= step;
            step *= 2.0;
        }
        // To well under a tick.
        for _ in 0..50 {
            let mid = (a + b) / 2.0;
            if self.shows(mid) < t { a = mid } else { b = mid }
        }
        (a + b) / 2.0
    }

    /// How long the footage between two times plays.
    pub fn length(&self, from: i64, to: i64) -> i64 {
        if self.has_slow() { (self.shows(to as f64) - self.shows(from as f64)).round() as i64 } else { to - from }
    }

    /// The footage that shows `after` ticks of a clip that starts at `from`.
    pub fn after(&self, from: i64, after: i64) -> i64 {
        if self.has_slow() { self.footage(self.shows(from as f64) + after as f64).round() as i64 } else { from + after }
    }

    /// Does the footage at `t` run slower?
    pub fn slows(&self, t: i64) -> bool {
        self.hits.iter().any(|h| h.slow && SLOW.at((t as f64 - h.at as f64) / TICKS, h.stay) > 0.0)
    }

    /// How many times bigger the picture is at `t`.
    pub fn closer(&self, t: i64) -> f32 {
        self.hits
            .iter()
            .filter(|h| h.zoom)
            .map(|h| 1.0 + (CLOSER - 1.0) * NEAR.at((t as f64 - h.at as f64) / TICKS, h.stay) as f32)
            .fold(1.0f32, f32::max)
    }
}

/// One clip passed into the interchangeable effects planner. Times are on the
/// clip's own clock, in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipInput {
    pub from_ms: i64,
    pub to_ms: i64,
    pub elims_ms: Vec<i64>,
}

/// One planned hit on a clip's clock, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlannedHit {
    pub at_ms: i64,
    pub slow: bool,
    pub zoom: bool,
    pub stay: bool,
}

/// Planned effects across all clips of a reel or single clip.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// One list of planned hits per clip (on that clip's clock, in ms).
    pub hits: Vec<Vec<PlannedHit>>,
    /// If the last clip has a finale elim, the trimmed `to_ms` for that last clip.
    pub last_to_ms: Option<i64>,
    /// Fade-to-black duration at the end of the video (`FADE_OUT_MS` when ending on the last elim, else 0).
    pub fade_out_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Zoom,
    Slow,
    Both,
}

const LOOKS: [Look; 3] = [Look::Zoom, Look::Slow, Look::Both];

/// splitmix64, matching `transition.rs`.
fn random(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Deterministically plans interchangeable zoom, slow-motion, and combined hits
/// across any well-spaced eliminations in `clips`. When the last clip contains
/// an elimination, it ends on that elimination with slow+zoom staying through
/// a fade to black.
pub fn plan(clips: &[ClipInput]) -> Plan {
    if clips.is_empty() {
        return Plan::default();
    }
    let mut seed = clips.iter().fold(0x9E37_79B9_7F4A_7C15u64, |h, c| {
        let h = (h ^ c.from_ms as u64).wrapping_mul(0x100_0000_01B3).rotate_left(23) ^ c.to_ms as u64;
        c.elims_ms.iter().fold(h, |h, &t| (h ^ t as u64).wrapping_mul(0x100_0000_01B3).rotate_left(17))
    });

    let last_idx = clips.len() - 1;
    let last = &clips[last_idx];
    let finale_at = last
        .elims_ms
        .iter()
        .copied()
        .filter(|&t| t >= last.from_ms + EDGE_START_MS && t < last.to_ms)
        .max();
    let (last_to_ms, fade_out_ms) = match finale_at {
        Some(f) => {
            let trimmed = last.to_ms.min(f + FINALE_TAIL_MS).max(last.from_ms + 1_000).min(last.to_ms);
            (Some(trimmed), FADE_OUT_MS)
        }
        None => (None, 0),
    };

    let mut left: Vec<Look> = Vec::new();
    let mut last_look: Option<Look> = None;
    let mut hits = Vec::with_capacity(clips.len());

    for (ci, c) in clips.iter().enumerate() {
        let end_ms = if ci == last_idx { last_to_ms.unwrap_or(c.to_ms) } else { c.to_ms };
        let max_ms = if ci == last_idx {
            finale_at.map_or(end_ms - EDGE_END_MS, |f| f - HIT_GAP_MS)
        } else {
            end_ms - EDGE_END_MS
        };

        let mut candidates: Vec<i64> = c
            .elims_ms
            .iter()
            .copied()
            .filter(|&t| t >= c.from_ms + EDGE_START_MS && t <= max_ms)
            .collect();
        candidates.sort_unstable();
        candidates.dedup();

        let mut kept: Vec<i64> = Vec::new();
        for t in candidates {
            if kept.last().is_none_or(|&prev| t - prev >= HIT_GAP_MS) {
                kept.push(t);
            }
        }

        let mut clip_hits = Vec::new();
        let mut last_slow_ms: Option<i64> = None;
        for at_ms in kept {
            let near_prev_slow = last_slow_ms.is_some_and(|prev| at_ms - prev < SLOW_GAP_MS);
            let near_finale = ci == last_idx && finale_at.is_some_and(|f| f - at_ms < SLOW_GAP_MS);
            let look = if near_prev_slow || near_finale {
                Look::Zoom
            } else {
                if left.is_empty() {
                    left = LOOKS.to_vec();
                }
                let mut n = (random(&mut seed) % left.len() as u64) as usize;
                if Some(left[n]) == last_look && left.len() > 1 {
                    n = (n + 1) % left.len();
                }
                let picked = left.remove(n);
                last_look = Some(picked);
                picked
            };
            let (slow, zoom) = match look {
                Look::Zoom => (false, true),
                Look::Slow => (true, false),
                Look::Both => (true, true),
            };
            if slow {
                last_slow_ms = Some(at_ms);
            }
            clip_hits.push(PlannedHit { at_ms, slow, zoom, stay: false });
        }

        if ci == last_idx {
            if let Some(f) = finale_at {
                clip_hits.push(PlannedHit { at_ms: f, slow: true, zoom: true, stay: true });
            }
        }
        hits.push(clip_hits);
    }

    Plan { hits, last_to_ms, fade_out_ms }
}

/// When the frames of a video are drawn while the footage is slower: at a steady
/// pace, whatever part of a frame each picture of the footage lasts.
pub struct Steady {
    /// How long a frame of the video is.
    one: i64,
    next: Option<i64>,
}

impl Steady {
    pub fn new(one: i64) -> Self {
        Self { one: one.max(1), next: None }
    }

    /// Resets the frame clock (for instance across a transition).
    pub fn reset(&mut self) {
        self.next = None;
    }

    /// When to draw the picture that shows from `t` for `dur`, and for how long
    /// each time. At its own pace it's once; slower, as often as it takes, which
    /// is not at all when the video has fewer frames than the footage.
    pub fn draw(&mut self, t: i64, dur: i64, slow: bool) -> Vec<(i64, i64)> {
        if !slow {
            self.next = None;
            return vec![(t, dur)];
        }
        let (mut at, mut out) = (self.next.unwrap_or(t), Vec::new());
        // Each frame shows what there is in the middle of it.
        while at + self.one / 2 < t + dur {
            out.push((at, self.one));
            at += self.one;
        }
        self.next = Some(at);
        out
    }
}

/// The piece `crop` of the recording, `by` times bigger around the middle of
/// the recording, where the crosshair is. A piece without the middle in it (the
/// kill feed, the health bar) stays as it is.
pub fn nearer(crop: &Rect, by: f32) -> Rect {
    let inside = |from: f32, size: f32| from < 0.5 && from + size > 0.5;
    if by <= 1.0 || !inside(crop.x, crop.w) || !inside(crop.y, crop.h) {
        return *crop;
    }
    Rect { x: 0.5 - (0.5 - crop.x) / by, y: 0.5 - (0.5 - crop.y) / by, w: crop.w / by, h: crop.h / by }
}

/// The sound of a clip at the pace of its picture: lower while it's slower, as
/// with a tape. 16-bit stereo.
pub struct Slowed {
    accent: Accent,
    /// Where the clip starts in its file, and how many ticks a frame of sound is.
    from: i64,
    tick: f64,
    /// Frames handed out so far.
    at: i64,
    /// The clip's own sound from frame `held_at` on.
    held: Vec<[i16; 2]>,
    held_at: i64,
}

impl Slowed {
    pub fn new(accent: Accent, from: i64, rate: i64) -> Self {
        Self { accent, from, tick: TICKS * 1000.0 / rate as f64, at: 0, held: Vec::new(), held_at: 0 }
    }

    /// Where in the clip's own sound the frame `n` of the slowed one is.
    fn place(&self, n: i64) -> f64 {
        (self.accent.footage(self.accent.shows(self.from as f64) + n as f64 * self.tick) - self.from as f64) / self.tick
    }

    /// The next `n` frames. `read` gives the next so many of the clip's own.
    pub fn take<E>(&mut self, n: i64, mut read: impl FnMut(i64) -> Result<Vec<u8>, E>) -> Result<Vec<u8>, E> {
        if n <= 0 {
            return Ok(Vec::new());
        }
        // Each frame is worked out from the two on either side of it.
        let end = self.place(self.at + n - 1).floor() as i64 + 3;
        let have = self.held_at + self.held.len() as i64;
        if end > have {
            let v = |b: &[u8]| i16::from_le_bytes([b[0], b[1]]);
            self.held.extend(read(end - have)?.chunks_exact(SOUND_BLOCK).map(|f| [v(f), v(&f[2..])]));
        }
        let mut out = Vec::with_capacity(n as usize * SOUND_BLOCK);
        let own = |i: i64, side: usize| self.held.get((i - self.held_at).max(0) as usize).map_or(0.0, |f| f[side] as f64);
        for k in self.at..self.at + n {
            let p = self.place(k);
            // Off by less than can be heard: exactly that frame.
            let (i, x) = if (p - p.round()).abs() < 1e-3 { (p.round() as i64, 0.0) } else { (p.floor() as i64, p.fract()) };
            for side in 0..2 {
                let [a, b, c, d] = [i - 1, i, i + 1, i + 2].map(|i| own(i, side));
                // A smooth curve through b and c (Catmull-Rom).
                let v = b + 0.5 * x * (c - a + x * (2.0 * a - 5.0 * b + 4.0 * c - d + x * (3.0 * (b - c) + d - a)));
                out.extend((v.round() as i16).to_le_bytes());
            }
        }
        self.at += n;
        let done = (self.place(self.at).floor() as i64 - 1 - self.held_at).clamp(0, self.held.len() as i64);
        self.held.drain(..done as usize);
        self.held_at += done;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: i64 = 48_000;
    /// A single slow-motion hit makes a clip this much longer.
    const MORE_MS: i64 = 2_175;

    fn ms(v: i64) -> i64 {
        v * TICKS_PER_MS
    }
    fn slow(at: i64) -> Accent {
        Accent::one(ms(at), true, true)
    }

    #[test]
    fn without_it_nothing_changes() {
        let a = Accent::default();
        assert_eq!((a.length(ms(3), ms(9)), a.after(ms(3), ms(2)), a.closer(0), a.slows(0)), (ms(6), ms(5), 1.0, false));
        let z = Accent::one(ms(5_000), false, true);
        assert_eq!((z.length(0, ms(9_000)), z.closer(ms(5_000)), z.closer(ms(1_000)), z.closer(ms(6_000))), (ms(9_000), CLOSER, 1.0, 1.0));
    }

    #[test]
    fn only_the_moment_is_slower() {
        let a = slow(8_000);
        assert_eq!(a.length(0, ms(12_000)), ms(12_000 + MORE_MS));
        // Before and after it the footage plays as it is.
        assert_eq!(a.length(0, ms(6_800)), ms(6_800));
        assert_eq!(a.length(ms(8_600), ms(12_000)), ms(3_400));
        assert_eq!(a.length(ms(7_300), ms(8_100)), ms(2_000));
        // Cut in two anywhere, it's as long.
        for cut in [6_900, 7_500, 8_050, 8_400] {
            assert!((a.length(0, ms(cut)) + a.length(ms(cut), ms(12_000)) - ms(12_000 + MORE_MS)).abs() <= 2);
        }
        // A moment outside the clip.
        assert_eq!(slow(60_000).length(0, ms(9_000)), ms(9_000));
        assert_eq!(slow(-5_000).length(0, ms(9_000)), ms(9_000));
        assert!(a.slows(ms(7_500)) && !a.slows(ms(6_000)) && !a.slows(ms(9_000)));
    }

    #[test]
    fn multiple_hits_add_up_and_stay_reversible() {
        let a = Accent {
            hits: vec![
                Hit { at: ms(3_000), slow: true, zoom: true, stay: false },
                Hit { at: ms(8_000), slow: false, zoom: true, stay: false },
                Hit { at: ms(12_000), slow: true, zoom: false, stay: false },
            ],
        };
        assert_eq!(a.length(0, ms(16_000)), ms(16_000 + 2 * MORE_MS));
        assert!((a.closer(ms(3_000)) - CLOSER).abs() < 1e-5);
        assert!((a.closer(ms(8_000)) - CLOSER).abs() < 1e-5);
        assert_eq!(a.closer(ms(12_000)), 1.0);
        assert!(a.slows(ms(3_000)) && !a.slows(ms(8_000)) && a.slows(ms(12_000)));
        for t in (0..16_000).step_by(97) {
            assert!((a.after(0, a.length(0, ms(t))) - ms(t)).abs() <= 2, "{t}");
        }
        let v = heard(a, 0, RATE * 4);
        assert_eq!(v.len() as i64, RATE * 4);
    }

    #[test]
    fn finale_hit_stays_slow_and_close() {
        let a = Accent { hits: vec![Hit { at: ms(5_000), slow: true, zoom: true, stay: true }] };
        assert!(a.slows(ms(6_500)) && a.slows(ms(9_000)));
        assert!((a.closer(ms(5_000)) - CLOSER).abs() < 1e-5);
        assert!((a.closer(ms(6_500)) - CLOSER).abs() < 1e-5);
        assert!((a.closer(ms(9_000)) - CLOSER).abs() < 1e-5);
        // Before -1.2s is untouched.
        assert_eq!(a.length(0, ms(3_800)), ms(3_800));
        assert_eq!(a.closer(ms(3_000)), 1.0);
        // After -0.9s everything runs at SLOWER (2.5x).
        assert_eq!(a.length(ms(4_200), ms(6_200)), ms(5_000));
        for t in (0..8_000).step_by(73) {
            assert!((a.after(0, a.length(0, ms(t))) - ms(t)).abs() <= 2, "{t}");
        }
        let v = heard(a.clone(), ms(3_000), RATE * 4);
        for n in (0..RATE * 4).step_by(1_201) {
            let t = n * ms(1_000) / RATE;
            let want = (a.after(ms(3_000), t) - ms(3_000)) as f64 * RATE as f64 / ms(1_000) as f64 / 4.0;
            assert!((v[n as usize] as f64 - want).abs() <= 1.5, "frame {n}: {} for {want}", v[n as usize]);
        }
    }

    #[test]
    fn the_footage_on_screen_is_found_again() {
        for from in [0, 5_000, 7_700] {
            let a = slow(8_000);
            for t in (from..12_000).step_by(37) {
                assert!((a.after(ms(from), a.length(ms(from), ms(t))) - ms(t)).abs() <= 2, "{from} {t}");
            }
        }
    }

    #[test]
    fn slow_frames_come_at_a_steady_pace() {
        // Footage and video at 30 or 60 fps, a tick more or less.
        for (footage, video) in [(333_333, 333_333), (333_334, 333_333), (166_667, 166_667), (166_666, 166_667), (333_333, 166_667), (166_667, 333_333)] {
            let (a, mut steady) = (slow(2_000), Steady::new(video));
            let mut at = Vec::new();
            for i in 0..ms(4_000) / footage {
                let (t, end) = (a.length(0, i * footage), a.length(0, (i + 1) * footage));
                at.extend(steady.draw(t, end - t, a.slows((i * 2 + 1) * footage / 2)).iter().map(|f| f.0));
            }
            let gaps: Vec<i64> = at.windows(2).map(|w| w[1] - w[0]).collect();
            let usual = video.max(footage);
            assert!(gaps.iter().all(|g| *g >= video.min(footage) * 45 / 100 && *g <= usual * 16 / 10), "{footage} {video}: {gaps:?}");
            // Only where it starts and ends may one be a little off.
            let odd = gaps.iter().filter(|g| (**g - video).abs() > 10 && (**g - footage).abs() > 10).count();
            assert!(odd <= 2, "{footage} {video}: {odd} of {gaps:?}");
        }
    }

    #[test]
    fn it_gets_closer_around_the_crosshair() {
        assert_eq!(nearer(&Rect::FULL, 2.0), Rect { x: 0.25, y: 0.25, w: 0.5, h: 0.5 });
        assert_eq!(nearer(&Rect::FULL, 1.0), Rect::FULL);
        let feed = Rect { x: 0.7, y: 0.0, w: 0.3, h: 0.2 };
        assert_eq!(nearer(&feed, 1.4), feed);
        // Whatever the piece, it stays inside it.
        let tall = Rect { x: 0.3, y: 0.0, w: 0.32, h: 1.0 };
        let n = nearer(&tall, 1.3);
        assert!(n.x > tall.x && n.x + n.w < tall.x + tall.w && ((0.5 - n.x) / n.w - (0.5 - tall.x) / tall.w).abs() < 1e-5, "{n:?}");
    }

    /// `n` frames, in pieces as `render` asks for them, of a sound that is its
    /// own clock: the value goes up by one every four frames.
    fn heard(a: Accent, from: i64, n: i64) -> Vec<i16> {
        let mut s = Slowed::new(a, from, RATE);
        let (mut next, mut out) = (0i64, Vec::new());
        let mut left = n;
        while left > 0 {
            let k = left.min(4_801);
            let pcm = s.take(k, |n| {
                let v: Vec<u8> = (next..next + n).flat_map(|i| ((i / 4 % 30_000) as i16).to_le_bytes().repeat(2)).collect();
                next += n;
                Ok::<_, ()>(v)
            });
            out.extend(pcm.unwrap().chunks_exact(4).map(|f| i16::from_le_bytes([f[0], f[1]])));
            left -= k;
        }
        out
    }

    #[test]
    fn sound_keeps_up_with_the_picture() {
        let (a, from) = (slow(1_500), ms(250));
        let v = heard(a.clone(), from, RATE * 3);
        assert_eq!(v.len() as i64, RATE * 3);
        for n in (0..RATE * 3).step_by(997) {
            let t = n * ms(1_000) / RATE;
            let want = (a.after(from, t) - from) as f64 * RATE as f64 / ms(1_000) as f64 / 4.0;
            assert!((v[n as usize] as f64 - want).abs() <= 1.5, "frame {n}: {} for {want}", v[n as usize]);
        }
    }

    #[test]
    fn sound_away_from_the_moment_is_untouched() {
        let v = heard(slow(1_500), 0, RATE * 5);
        let own = |i: i64| (i / 4 % 30_000) as i16;
        for i in 0..RATE * 3 / 10 {
            assert_eq!(v[i as usize], own(i));
        }
        let more = MORE_MS * RATE / 1_000;
        for i in RATE * 21 / 10..RATE * 28 / 10 {
            assert_eq!(v[(i + more) as usize], own(i), "{i}");
        }
    }

    #[test]
    fn plan_handles_single_multi_and_empty_last_clip() {
        assert_eq!(plan(&[]), Plan::default());

        // Single clip with one elim: becomes the finale and trims tail + fades out.
        let one = plan(&[ClipInput { from_ms: 0, to_ms: 12_000, elims_ms: vec![8_000] }]);
        assert_eq!(one.last_to_ms, Some(8_000 + FINALE_TAIL_MS));
        assert_eq!(one.fade_out_ms, FADE_OUT_MS);
        assert_eq!(one.hits, vec![vec![PlannedHit { at_ms: 8_000, slow: true, zoom: true, stay: true }]]);

        // Single clip with 3 spaced elims (including two close enough to force zoom on the second).
        let single_multi = plan(&[ClipInput { from_ms: 0, to_ms: 20_000, elims_ms: vec![2_000, 3_000, 5_000, 12_000, 15_000] }]);
        assert_eq!(single_multi.last_to_ms, Some(15_000 + FINALE_TAIL_MS));
        assert_eq!(single_multi.fade_out_ms, FADE_OUT_MS);
        let h = &single_multi.hits[0];
        // 3_000 is within HIT_GAP_MS of 2_000 so dropped; 12_000 is within SLOW_GAP_MS of finale 15_000 so zoom-only.
        assert_eq!(h.iter().map(|x| x.at_ms).collect::<Vec<_>>(), vec![2_000, 5_000, 12_000, 15_000]);
        assert_eq!((h[2].slow, h[2].zoom, h[2].stay), (false, true, false));
        assert_eq!((h[3].slow, h[3].zoom, h[3].stay), (true, true, true));

        // Multi-clip reel: deterministic, mixed looks, never identical back-to-back from the bag.
        let clips = vec![
            ClipInput { from_ms: 0, to_ms: 15_000, elims_ms: vec![2_000, 7_000, 12_000] },
            ClipInput { from_ms: 0, to_ms: 15_000, elims_ms: vec![3_000, 8_000, 13_000] },
            ClipInput { from_ms: 0, to_ms: 12_000, elims_ms: vec![2_000, 8_000] },
        ];
        let p1 = plan(&clips);
        let p2 = plan(&clips);
        assert_eq!(p1, p2);
        assert_eq!(p1.last_to_ms, Some(8_000 + FINALE_TAIL_MS));
        assert_eq!(p1.fade_out_ms, FADE_OUT_MS);
        let bag_looks: Vec<(bool, bool)> = p1.hits[..2].iter().flatten().map(|x| (x.slow, x.zoom)).collect();
        assert!(bag_looks.windows(2).all(|w| w[0] != w[1]), "{bag_looks:?}");
        assert!(bag_looks.contains(&(true, false)) && bag_looks.contains(&(false, true)) && bag_looks.contains(&(true, true)), "{bag_looks:?}");

        // Last clip with no elims: no trim, no fade, earlier clips still accented.
        let no_end = plan(&[
            ClipInput { from_ms: 0, to_ms: 10_000, elims_ms: vec![4_000] },
            ClipInput { from_ms: 0, to_ms: 8_000, elims_ms: vec![] },
        ]);
        assert_eq!(no_end.last_to_ms, None);
        assert_eq!(no_end.fade_out_ms, 0);
        assert_eq!(no_end.hits[0].len(), 1);
        assert!(!no_end.hits[0][0].stay);
        assert!(no_end.hits[1].is_empty());
    }

    #[test]
    fn splice_clip_cuts_idle_gaps_and_leaves_tight_clips_alone() {
        // 0 or 1 elims: untouched.
        let empty = ClipInput { from_ms: 0, to_ms: 20_000, elims_ms: vec![] };
        assert_eq!(splice_clip(&empty), vec![SpliceSegment { from_ms: 0, to_ms: 20_000, elims_ms: vec![] }]);
        let one = ClipInput { from_ms: 0, to_ms: 20_000, elims_ms: vec![10_000] };
        assert_eq!(splice_clip(&one), vec![SpliceSegment { from_ms: 0, to_ms: 20_000, elims_ms: vec![10_000] }]);

        // Tight double elim (5s apart): untouched.
        let tight = ClipInput { from_ms: 0, to_ms: 12_000, elims_ms: vec![3_000, 8_000] };
        assert_eq!(splice_clip(&tight), vec![SpliceSegment { from_ms: 0, to_ms: 12_000, elims_ms: vec![3_000, 8_000] }]);

        // Long 30s clip with 18s dead gap between elims: spliced cleanly into two segments.
        let gapped = ClipInput { from_ms: 1_000, to_ms: 31_000, elims_ms: vec![4_000, 22_000] };
        let segs = splice_clip(&gapped);
        assert_eq!(segs.len(), 2, "{segs:?}");
        assert_eq!(segs[0], SpliceSegment { from_ms: 1_000, to_ms: 5_500, elims_ms: vec![4_000] });
        assert_eq!(segs[1], SpliceSegment { from_ms: 19_800, to_ms: 31_000, elims_ms: vec![22_000] });

        // Composes cleanly with plan(): finale trim + fade on last segment, mixed hit on first.
        let inputs: Vec<ClipInput> = segs.iter().map(|s| ClipInput { from_ms: s.from_ms, to_ms: s.to_ms, elims_ms: s.elims_ms.clone() }).collect();
        let p = plan(&inputs);
        assert_eq!(p.last_to_ms, Some(22_000 + FINALE_TAIL_MS));
        assert_eq!(p.fade_out_ms, FADE_OUT_MS);
        assert_eq!(p.hits.len(), 2);
        assert_eq!(p.hits[0].len(), 1);
        assert_eq!(p.hits[1][0].stay, true);

        // Multiple bursts preserve every elim, stay non-overlapping, and keep min segment length.
        let multi = ClipInput { from_ms: 0, to_ms: 40_000, elims_ms: vec![1_000, 3_000, 15_000, 30_000, 33_000] };
        let segs = splice_clip(&multi);
        assert_eq!(segs.len(), 3, "{segs:?}");
        for s in &segs {
            assert!(s.to_ms - s.from_ms >= SPLICE_MIN_SEG_MS, "{s:?}");
            for &t in &s.elims_ms {
                assert!(t > s.from_ms && t < s.to_ms, "{t} not in {s:?}");
            }
        }
        for w in segs.windows(2) {
            assert!(w[0].to_ms < w[1].from_ms, "{w:?}");
        }
        let all_elims: Vec<i64> = segs.iter().flat_map(|s| s.elims_ms.iter().copied()).collect();
        assert_eq!(all_elims, vec![1_000, 3_000, 15_000, 30_000, 33_000]);
    }
}
