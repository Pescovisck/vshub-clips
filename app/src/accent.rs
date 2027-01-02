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

/// Typical lag between an elimination occurring on screen and the kill feed
/// row being read (~3 Hz OCR poll + UI fade-in). During 2.5x slow motion,
/// 350 ms of footage is 875 ms of playback time.
pub const ELIM_LAG_MS: i64 = 350;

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

/// Curated editing style preset that coordinates effect mix, transition pacing,
/// beat-sync reach, and visual impact intensity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    Clean,
    #[default]
    Montage,
    Hype,
}

/// Visual impact accent offsets for a single frame (peaks right on the actual
/// elimination frame, accounting for `ELIM_LAG_MS`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Impact {
    pub shake_x: f32,
    pub shake_y: f32,
    pub split: f32,
    pub flash: f32,
    pub punch_zoom: f32,
}

impl Impact {
    pub const NONE: Self = Self { shake_x: 0.0, shake_y: 0.0, split: 0.0, flash: 0.0, punch_zoom: 1.0 };
}

impl Default for Impact {
    fn default() -> Self {
        Self::NONE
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
    /// Visual impact intensity on the elimination frame (0 = off, 1..=100).
    pub impact: u8,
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
        Self { hits: vec![Hit { at, slow, zoom, stay: false, impact: 0 }] }
    }

    /// Computes micro screen-shake, RGB split, kill-flash/vignette pop, and
    /// punch zoom at footage timestamp `t` (in ticks).
    pub fn impact_at(&self, t: i64) -> Impact {
        let mut out = Impact::NONE;
        for h in &self.hits {
            if h.impact == 0 {
                continue;
            }
            let ms = (t - h.at) as f64 / TICKS + ELIM_LAG_MS as f64;
            if !(-30.0..=260.0).contains(&ms) {
                continue;
            }
            let attack = if ms < 0.0 { rise((ms + 30.0) / 30.0) } else { 1.0 };
            let decay = if ms > 0.0 { (-ms / 85.0).exp() * (1.0 - rise((ms - 210.0) / 50.0)) } else { 1.0 };
            let env = (attack * decay) as f32;
            let s = (h.impact.min(100) as f32) / 100.0;
            out.shake_x = (out.shake_x + 0.009 * env * s * (ms * 0.21).sin() as f32).clamp(-0.015, 0.015);
            out.shake_y = (out.shake_y + 0.006 * env * s * (ms * 0.34 + 1.1).cos() as f32).clamp(-0.012, 0.012);
            out.split = out.split.max(0.0085 * env * s);
            out.flash = out.flash.max(env * env * s);
            out.punch_zoom = out.punch_zoom.max(1.0 + 0.045 * env * s);
        }
        out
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
    pub impact: u8,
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
const HYPE_LOOKS: [Look; 4] = [Look::Both, Look::Zoom, Look::Slow, Look::Both];

/// splitmix64, matching `transition.rs`.
fn random(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Deterministically plans interchangeable zoom, slow-motion, combined hits,
/// and optional visual impacts using the default `Montage` style.
pub fn plan(clips: &[ClipInput]) -> Plan {
    plan_with(clips, Style::Montage, false)
}

/// Deterministically plans effects across well-spaced eliminations in `clips`
/// according to the selected editing `style` and `impacts` flag.
pub fn plan_with(clips: &[ClipInput], style: Style, impacts: bool) -> Plan {
    if clips.is_empty() {
        return Plan::default();
    }
    let (hit_gap, slow_gap, bag_src): (i64, i64, &[Look]) = match style {
        Style::Clean => (2_800, i64::MAX, &[Look::Zoom]),
        Style::Montage => (HIT_GAP_MS, SLOW_GAP_MS, &LOOKS),
        Style::Hype => (1_800, 3_600, &HYPE_LOOKS),
    };
    let impact_lvl = if !impacts {
        0
    } else {
        match style {
            Style::Clean => 45,
            Style::Montage => 60,
            Style::Hype => 100,
        }
    };
    // Seed only from elimination timestamps so adjusting clip cut points during
    // beat sync never flips Zoom/Slow/Both assignments.
    let mut seed = clips.iter().fold(0x9E37_79B9_7F4A_7C15u64, |h, c| {
        let h = h.wrapping_mul(0x100_0000_01B3).rotate_left(19) ^ (c.elims_ms.len() as u64);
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
            finale_at.map_or(end_ms - EDGE_END_MS, |f| f - hit_gap)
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
            if kept.last().is_none_or(|&prev| t - prev >= hit_gap) {
                kept.push(t);
            }
        }

        let mut clip_hits = Vec::new();
        let mut last_slow_ms: Option<i64> = None;
        for at_ms in kept {
            let near_prev_slow = last_slow_ms.is_some_and(|prev| at_ms - prev < slow_gap);
            let near_finale = ci == last_idx && finale_at.is_some_and(|f| f - at_ms < slow_gap);
            let look = if style == Style::Clean || near_prev_slow || near_finale {
                Look::Zoom
            } else {
                if left.is_empty() {
                    left = bag_src.to_vec();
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
            clip_hits.push(PlannedHit { at_ms, slow, zoom, stay: false, impact: impact_lvl });
        }

        if ci == last_idx {
            if let Some(f) = finale_at {
                clip_hits.push(PlannedHit { at_ms: f, slow: style != Style::Clean, zoom: true, stay: true, impact: impact_lvl });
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

/// One clip considered when reordering a reel to match music beat gaps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReorderClip {
    pub dur_ms: i64,
    pub elim_offset_ms: Option<i64>,
    pub lead_trim_ms: i64,
    pub lead_ext_ms: i64,
}

/// Greedily orders clips so each clip's elimination lands on an upcoming beat
/// gap with minimal trimming. Keeps the last clip pinned as the finale when it
/// contains an elimination.
pub fn order_for_hits(clips: &[ReorderClip], hits_ms: &[i64], join_ms: i64) -> Vec<usize> {
    let n = clips.len();
    if n <= 2 || hits_ms.is_empty() {
        return (0..n).collect();
    }
    let finale = clips.last().is_some_and(|c| c.elim_offset_ms.is_some()).then_some(n - 1);
    let pool_len = finale.unwrap_or(n);
    let mut used = vec![false; n];
    let mut order = Vec::with_capacity(n);
    let mut t = 0i64;
    let mut last_hit_ms = i64::MIN / 2;

    while order.len() < pool_len {
        let mut best: Option<((u8, i64, i64, usize), usize, Option<i64>, i64)> = None;
        for idx in 0..pool_len {
            if used[idx] {
                continue;
            }
            let c = &clips[idx];
            let (key, hit, next_t) = if let Some(off) = c.elim_offset_ms {
                let nat = t + off;
                let lo = -(c.lead_trim_ms + 1_500);
                let hi = c.lead_ext_ms + 1_500;
                if let Some(&h) = hits_ms
                    .iter()
                    .filter(|&&h| h >= last_hit_ms + MIN_SEG_SYNC && h - nat >= lo && h - nat <= hi)
                    .min_by_key(|&&h| (h, (h - nat).abs()))
                {
                    let delta = (h - nat).clamp(-c.lead_trim_ms, c.lead_ext_ms);
                    let eff_dur = (c.dur_ms + delta).max(MIN_SEG_SYNC);
                    ((0u8, h, (h - nat).abs(), idx), Some(h), t + eff_dur - join_ms)
                } else {
                    ((1u8, i64::MAX, i64::MAX, idx), None, t + c.dur_ms - join_ms)
                }
            } else {
                ((1u8, i64::MAX, i64::MAX, idx), None, t + c.dur_ms - join_ms)
            };
            if best.is_none_or(|b| key < b.0) {
                best = Some((key, idx, hit, next_t));
            }
        }
        let (_, chosen, hit, next_t) = best.unwrap();
        used[chosen] = true;
        order.push(chosen);
        if let Some(h) = hit {
            last_hit_ms = h;
        }
        t = next_t;
    }

    if let Some(f) = finale {
        order.push(f);
    }
    order
}

/// One segment fed into beat-sync alignment (times in ms on the clip's clock).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncClip {
    pub from_ms: i64,
    pub to_ms: i64,
    pub min_from_ms: i64,
    /// Latest `from_ms` allowed (protects earlier elims and keeps slow-mo lead inside the segment).
    pub max_from_ms: i64,
    /// Earliest `to_ms` allowed (keeps slow-mo tail inside the segment).
    pub min_to_ms: i64,
    pub max_to_ms: i64,
    /// The primary elimination timestamp to align with a music hit, if any.
    pub elim_ms: Option<i64>,
    /// Extra playback time added before `elim_ms` (e.g., slow motion).
    pub pre_elim_extra_ms: i64,
    /// Total extra playback time added across this segment (e.g., slow motion).
    pub total_extra_ms: i64,
}

pub const MIN_LEAD_SYNC: i64 = 1_200;
pub const MAX_LEAD_SYNC: i64 = 6_000;
pub const MIN_TAIL_SYNC: i64 = 700;
pub const MAX_TAIL_SYNC: i64 = 4_000;
pub const MIN_SEG_SYNC: i64 = 2_000;

/// Shifts clip cut points within available footage bounds so each clip's
/// primary elimination lands on the closest music hit in `hits_ms` (default `Montage` reach).
pub fn align_to_hits(clips: &mut [SyncClip], hits_ms: &[i64], join_ms: i64) {
    align_to_hits_with(clips, hits_ms, join_ms, Style::Montage);
}

/// Shifts clip cut points using style-tuned lead/tail beat-sync reach.
pub fn align_to_hits_with(clips: &mut [SyncClip], hits_ms: &[i64], join_ms: i64, style: Style) {
    if clips.is_empty() || hits_ms.is_empty() {
        return;
    }
    let (max_lead, max_tail) = match style {
        Style::Clean => (3_500, 2_500),
        Style::Montage => (MAX_LEAD_SYNC, MAX_TAIL_SYNC),
        Style::Hype => (8_000, 5_500),
    };
    let half = join_ms / 2;
    let net_join = |prev: &SyncClip, cur: &SyncClip| -> i64 {
        let ext_r = (prev.max_to_ms - prev.to_ms).max(0).min(half);
        let ext_l = (cur.from_ms - cur.min_from_ms).max(0).min(half);
        (join_ms - ext_r - ext_l).max(0)
    };
    let mut t_prev_end = 0i64;
    let mut last_hit_ms = i64::MIN / 2;

    for i in 0..clips.len() {
        let t_start = if i > 0 { t_prev_end - net_join(&clips[i - 1], &clips[i]) } else { 0 };
        if let Some(e) = clips[i].elim_ms {
            let cur_len = (clips[i].to_ms - clips[i].from_ms).max(0);
            let max_trim_for_len = (cur_len - MIN_SEG_SYNC).max(0);
            let lead_trim = (clips[i].max_from_ms - clips[i].from_ms).max(0).min(max_trim_for_len);
            let lead_ext = (clips[i].from_ms - (e - max_lead).max(clips[i].min_from_ms)).max(0);

            let (tail_trim, tail_ext) = if i > 0 {
                let prev = &clips[i - 1];
                let prev_floor = prev.min_to_ms.max(prev.from_ms + MIN_SEG_SYNC);
                let prev_ceil = prev
                    .elim_ms
                    .map(|pe| pe + max_tail)
                    .unwrap_or(prev.to_ms + 2_500)
                    .min(prev.max_to_ms);
                ((prev.to_ms - prev_floor).max(0), (prev_ceil - prev.to_ms).max(0))
            } else {
                (0, 0)
            };

            let nat = t_start + (e - clips[i].from_ms) + clips[i].pre_elim_extra_ms;
            let min_delta = -(lead_trim + tail_trim);
            let max_delta = lead_ext + tail_ext;

            if let Some(&hit) = hits_ms
                .iter()
                .filter(|&&h| h >= last_hit_ms + MIN_SEG_SYNC && h - nat >= min_delta && h - nat <= max_delta)
                .min_by_key(|&&h| (h - nat).abs())
            {
                let delta = hit - nat;
                if delta > 0 {
                    let a = delta.min(lead_ext);
                    clips[i].from_ms -= a;
                    let rem = (delta - a).min(tail_ext);
                    if rem > 0 && i > 0 {
                        clips[i - 1].to_ms += rem;
                        t_prev_end += rem;
                    }
                } else if delta < 0 {
                    let a = (-delta).min(lead_trim);
                    clips[i].from_ms += a;
                    let rem = (-delta - a).min(tail_trim);
                    if rem > 0 && i > 0 {
                        clips[i - 1].to_ms -= rem;
                        t_prev_end -= rem;
                    }
                }
                last_hit_ms = hit;
            }
        }
        let t_actual = if i > 0 { t_prev_end - net_join(&clips[i - 1], &clips[i]) } else { 0 };
        let seg_len = (clips[i].to_ms - clips[i].from_ms).max(0) + clips[i].total_extra_ms;
        t_prev_end = t_actual + seg_len;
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
                Hit { at: ms(3_000), slow: true, zoom: true, stay: false, impact: 0 },
                Hit { at: ms(8_000), slow: false, zoom: true, stay: false, impact: 0 },
                Hit { at: ms(12_000), slow: true, zoom: false, stay: false, impact: 0 },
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
        let a = Accent { hits: vec![Hit { at: ms(5_000), slow: true, zoom: true, stay: true, impact: 0 }] };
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
        assert_eq!(one.hits, vec![vec![PlannedHit { at_ms: 8_000, slow: true, zoom: true, stay: true, impact: 0 }]]);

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

    #[test]
    fn align_to_hits_snaps_elims_to_beats_within_footage_bounds() {
        let mut clips = vec![
            SyncClip { from_ms: 10_000, to_ms: 16_000, min_from_ms: 5_000, max_from_ms: 12_800, min_to_ms: 14_700, max_to_ms: 25_000, elim_ms: Some(14_000), pre_elim_extra_ms: 0, total_extra_ms: 0 },
            SyncClip { from_ms: 20_000, to_ms: 26_000, min_from_ms: 15_000, max_from_ms: 22_800, min_to_ms: 24_700, max_to_ms: 35_000, elim_ms: Some(24_000), pre_elim_extra_ms: 0, total_extra_ms: 0 },
        ];
        // Natural elims are at 4_000 and 10_000; hits at 5_000 and 11_500.
        align_to_hits(&mut clips, &[5_000, 11_500], 0);
        assert_eq!(clips[0].from_ms, 9_000);
        let elim0 = clips[0].elim_ms.unwrap() - clips[0].from_ms;
        let t1 = clips[0].to_ms - clips[0].from_ms;
        let elim1 = t1 + (clips[1].elim_ms.unwrap() - clips[1].from_ms);
        assert_eq!(elim0, 5_000);
        assert_eq!(elim1, 11_500);
        assert!(clips[0].from_ms >= clips[0].min_from_ms && clips[0].to_ms <= clips[0].max_to_ms);
        assert!(clips[1].from_ms >= clips[1].min_from_ms && clips[1].to_ms <= clips[1].max_to_ms);
    }

    #[test]
    fn align_to_hits_accounts_for_slow_motion_and_transitions() {
        // Case 1: surrounding footage headroom exists -> net_join == 0 (transition::plan extends into headroom).
        let mut with_headroom = vec![
            SyncClip { from_ms: 5_000, to_ms: 10_000, min_from_ms: 0, max_from_ms: 6_800, min_to_ms: 8_700, max_to_ms: 15_000, elim_ms: Some(8_000), pre_elim_extra_ms: 500, total_extra_ms: 1_000 },
            SyncClip { from_ms: 20_000, to_ms: 25_000, min_from_ms: 15_000, max_from_ms: 21_800, min_to_ms: 23_700, max_to_ms: 30_000, elim_ms: Some(23_000), pre_elim_extra_ms: 0, total_extra_ms: 0 },
        ];
        // Natural elim0 = 3_000 + 500 = 3_500. Hit at 3_000 shifts clip0.from_ms to 5_500.
        // Clip0 plays (4_500 + 1_000) = 5_500 (net_join = 0). Natural elim1 = 5_500 + 3_000 = 8_500.
        align_to_hits(&mut with_headroom, &[3_000, 8_500], 450);
        let e0 = (with_headroom[0].elim_ms.unwrap() - with_headroom[0].from_ms) + with_headroom[0].pre_elim_extra_ms;
        let t1 = (with_headroom[0].to_ms - with_headroom[0].from_ms) + with_headroom[0].total_extra_ms;
        let e1 = t1 + (with_headroom[1].elim_ms.unwrap() - with_headroom[1].from_ms) + with_headroom[1].pre_elim_extra_ms;
        assert_eq!(e0, 3_000);
        assert_eq!(e1, 8_500);
        assert_eq!(with_headroom[1].from_ms, 20_000);

        // Case 2: file boundary (no headroom) -> net_join == 450.
        let mut at_boundary = vec![
            SyncClip { from_ms: 5_000, to_ms: 10_000, min_from_ms: 5_000, max_from_ms: 6_800, min_to_ms: 8_700, max_to_ms: 10_000, elim_ms: Some(8_000), pre_elim_extra_ms: 500, total_extra_ms: 1_000 },
            SyncClip { from_ms: 20_000, to_ms: 25_000, min_from_ms: 20_000, max_from_ms: 21_800, min_to_ms: 23_700, max_to_ms: 25_000, elim_ms: Some(23_000), pre_elim_extra_ms: 0, total_extra_ms: 0 },
        ];
        // Natural elim0 = 3_500 -> shift clip0.from_ms to 5_500 (hit 3_000).
        // Clip0 plays (4_500 + 1_000) - 450 = 5_050. Natural elim1 = 5_050 + 3_000 = 8_050.
        align_to_hits(&mut at_boundary, &[3_000, 8_050], 450);
        let be0 = (at_boundary[0].elim_ms.unwrap() - at_boundary[0].from_ms) + at_boundary[0].pre_elim_extra_ms;
        let bt1 = (at_boundary[0].to_ms - at_boundary[0].from_ms) + at_boundary[0].total_extra_ms - 450;
        let be1 = bt1 + (at_boundary[1].elim_ms.unwrap() - at_boundary[1].from_ms) + at_boundary[1].pre_elim_extra_ms;
        assert_eq!(be0, 3_000);
        assert_eq!(be1, 8_050);
    }

    #[test]
    fn plan_looks_are_invariant_to_cut_point_shifts() {
        let a = plan(&[
            ClipInput { from_ms: 1_000, to_ms: 12_000, elims_ms: vec![4_000, 9_000] },
            ClipInput { from_ms: 2_000, to_ms: 14_000, elims_ms: vec![6_000, 11_000] },
        ]);
        let b = plan(&[
            ClipInput { from_ms: 2_200, to_ms: 12_800, elims_ms: vec![4_000, 9_000] },
            ClipInput { from_ms: 3_100, to_ms: 15_000, elims_ms: vec![6_000, 11_000] },
        ]);
        assert_eq!(a.hits, b.hits);
    }

    #[test]
    fn align_to_hits_never_trims_earlier_elim_in_multi_elim_segment() {
        // Earlier elim at 4_000 protects max_from_ms = 2_800 (4_000 - 1_200).
        // Primary elim is at 9_000; hit at 3_000 would want to trim from_ms to 6_000 if unprotected.
        let mut clips = vec![SyncClip {
            from_ms: 1_000,
            to_ms: 12_000,
            min_from_ms: 0,
            max_from_ms: 2_800,
            min_to_ms: 9_700,
            max_to_ms: 15_000,
            elim_ms: Some(9_000),
            pre_elim_extra_ms: 0,
            total_extra_ms: 0,
        }];
        align_to_hits(&mut clips, &[3_000, 6_200], 0);
        assert!(clips[0].from_ms <= 2_800, "trimmed past earlier elim: {}", clips[0].from_ms);
        assert_eq!(clips[0].elim_ms.unwrap() - clips[0].from_ms, 6_200);
    }

    #[test]
    fn order_for_hits_slots_short_and_long_clips_into_matching_beat_gaps() {
        let clips = vec![
            ReorderClip { dur_ms: 8_000, elim_offset_ms: Some(6_000), lead_trim_ms: 500, lead_ext_ms: 500 },
            ReorderClip { dur_ms: 4_000, elim_offset_ms: Some(2_500), lead_trim_ms: 500, lead_ext_ms: 500 },
            ReorderClip { dur_ms: 6_000, elim_offset_ms: Some(4_500), lead_trim_ms: 500, lead_ext_ms: 500 },
            ReorderClip { dur_ms: 5_000, elim_offset_ms: Some(3_500), lead_trim_ms: 500, lead_ext_ms: 500 },
        ];
        let order = order_for_hits(&clips, &[2_500, 8_500, 14_500, 19_000], 0);
        assert_eq!(order, vec![1, 2, 0, 3]);
    }

    #[test]
    fn order_for_hits_preserves_order_when_no_hits_or_short_list() {
        let clips = vec![
            ReorderClip { dur_ms: 8_000, elim_offset_ms: Some(6_000), lead_trim_ms: 500, lead_ext_ms: 500 },
            ReorderClip { dur_ms: 4_000, elim_offset_ms: Some(2_500), lead_trim_ms: 500, lead_ext_ms: 500 },
        ];
        assert_eq!(order_for_hits(&clips, &[2_500, 8_500], 0), vec![0, 1]);
        let three = vec![
            ReorderClip { dur_ms: 8_000, elim_offset_ms: Some(6_000), lead_trim_ms: 500, lead_ext_ms: 500 },
            ReorderClip { dur_ms: 4_000, elim_offset_ms: Some(2_500), lead_trim_ms: 500, lead_ext_ms: 500 },
            ReorderClip { dur_ms: 6_000, elim_offset_ms: Some(4_500), lead_trim_ms: 500, lead_ext_ms: 500 },
        ];
        assert_eq!(order_for_hits(&three, &[], 0), vec![0, 1, 2]);
    }

    #[test]
    fn impact_at_peaks_on_actual_kill_and_decays_to_zero() {
        let a = Accent { hits: vec![Hit { at: ms(5_000), slow: false, zoom: true, stay: false, impact: 100 }] };
        let kill = ms(5_000 - ELIM_LAG_MS);
        assert_eq!(a.impact_at(kill - ms(100)), Impact::NONE);
        assert_eq!(a.impact_at(kill + ms(350)), Impact::NONE);
        let peak = a.impact_at(kill);
        assert!(peak.flash > 0.9 && peak.split > 0.008 && peak.punch_zoom > 1.04, "{peak:?}");
        let late = a.impact_at(kill + ms(120));
        assert!(late.flash < peak.flash && late.split < peak.split && late.punch_zoom < peak.punch_zoom, "{late:?} vs {peak:?}");
    }

    #[test]
    fn plan_with_styles_differentiate_clean_montage_and_hype() {
        let clips = vec![
            ClipInput { from_ms: 0, to_ms: 15_000, elims_ms: vec![2_000, 4_000, 8_000, 12_000] },
            ClipInput { from_ms: 0, to_ms: 12_000, elims_ms: vec![3_000, 9_000] },
        ];
        let clean = plan_with(&clips, Style::Clean, false);
        assert!(clean.hits.iter().flatten().all(|h| !h.slow && h.impact == 0));
        let clean_imp = plan_with(&clips, Style::Clean, true);
        assert!(clean_imp.hits.iter().flatten().all(|h| h.impact == 45));

        let montage = plan_with(&clips, Style::Montage, true);
        assert!(montage.hits.iter().flatten().all(|h| h.impact == 60));
        assert!(montage.hits.iter().flatten().any(|h| h.slow));

        let hype = plan_with(&clips, Style::Hype, true);
        assert!(hype.hits.iter().flatten().all(|h| h.impact == 100));
        // Hype allows tighter 1.8 s spacing so it keeps both 2_000 and 4_000.
        assert!(hype.hits[0].len() > clean.hits[0].len());
    }

    #[test]
    fn align_to_hits_with_hype_reaches_farther_beats_than_clean() {
        let base = SyncClip {
            from_ms: 10_000,
            to_ms: 16_000,
            min_from_ms: 0,
            max_from_ms: 12_800,
            min_to_ms: 14_700,
            max_to_ms: 25_000,
            elim_ms: Some(14_000),
            pre_elim_extra_ms: 0,
            total_extra_ms: 0,
        };
        // Natural elim is 4_000; hit at 7_500 requires 7_500 ms lead (> Clean's 3_500 cap, <= Hype's 8_000 cap).
        let mut clean = vec![base.clone()];
        align_to_hits_with(&mut clean, &[7_500], 0, Style::Clean);
        assert_eq!(clean[0].from_ms, 10_000);

        let mut hype = vec![base];
        align_to_hits_with(&mut hype, &[7_500], 0, Style::Hype);
        assert_eq!(hype[0].from_ms, 6_500);
        assert_eq!(hype[0].elim_ms.unwrap() - hype[0].from_ms, 7_500);
    }
}
