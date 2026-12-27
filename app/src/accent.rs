//! Slow motion and a closer look at the big moment of a clip: when the footage
//! runs slower, how close the picture gets, and the sound at that pace. Nothing
//! here is about one game or about Windows; `render` does the drawing.

use crate::clip::TICKS_PER_MS;
use crate::scene::{Rect, SOUND_BLOCK};

/// How much longer footage takes in slow motion.
const SLOWER: f64 = 2.5;
/// How many times bigger the picture gets.
const CLOSER: f32 = 1.35;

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
    /// 0 to 1.
    fn at(&self, ms: f64) -> f64 {
        rise((ms - self.from) / (self.full - self.from)) - rise((ms - self.until) / (self.gone - self.until))
    }

    /// The sum of `at` over all the ms before this one.
    fn sum(&self, ms: f64) -> f64 {
        let (up, down) = (self.full - self.from, self.gone - self.until);
        up * risen((ms - self.from) / up) - down * risen((ms - self.until) / down)
    }
}

/// What happens at the big moment of a clip. By itself: nothing. All times are
/// in ticks, counted in the clip's file.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Accent {
    /// When it is. It may be outside the part of the file that's used.
    pub at: i64,
    pub slow: bool,
    pub zoom: bool,
}

const TICKS: f64 = TICKS_PER_MS as f64;

impl Accent {
    fn ms(&self, t: f64) -> f64 {
        (t - self.at as f64) / TICKS
    }

    /// When the footage at `t` shows, on a clock that runs along with it until
    /// the slow motion starts.
    fn shows(&self, t: f64) -> f64 {
        if self.slow { t + (SLOWER - 1.0) * SLOW.sum(self.ms(t)) * TICKS } else { t }
    }

    /// The other way round: the footage that shows at `t`.
    fn footage(&self, t: f64) -> f64 {
        if !self.slow {
            return t;
        }
        let most = (SLOWER - 1.0) * SLOW.sum(SLOW.gone) * TICKS;
        if self.ms(t) <= SLOW.from {
            return t;
        }
        if self.ms(t - most) >= SLOW.gone {
            return t - most;
        }
        let (mut a, mut b) = (t - most, t);
        // To well under a tick.
        for _ in 0..40 {
            let mid = (a + b) / 2.0;
            if self.shows(mid) < t { a = mid } else { b = mid }
        }
        (a + b) / 2.0
    }

    /// How long the footage between two times plays.
    pub fn length(&self, from: i64, to: i64) -> i64 {
        if self.slow { (self.shows(to as f64) - self.shows(from as f64)).round() as i64 } else { to - from }
    }

    /// The footage that shows `after` ticks of a clip that starts at `from`.
    pub fn after(&self, from: i64, after: i64) -> i64 {
        if self.slow { self.footage(self.shows(from as f64) + after as f64).round() as i64 } else { from + after }
    }

    /// Does the footage at `t` run slower?
    pub fn slows(&self, t: i64) -> bool {
        self.slow && SLOW.at(self.ms(t as f64)) > 0.0
    }

    /// How many times bigger the picture is at `t`.
    pub fn closer(&self, t: i64) -> f32 {
        if self.zoom { 1.0 + (CLOSER - 1.0) * NEAR.at(self.ms(t as f64)) as f32 } else { 1.0 }
    }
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
    /// The slow motion makes a clip this much longer. The interface says so too
    /// (SLOW_MORE in ui/reel.js).
    const MORE_MS: i64 = 2_175;

    fn ms(v: i64) -> i64 {
        v * TICKS_PER_MS
    }
    fn slow(at: i64) -> Accent {
        Accent { at: ms(at), slow: true, zoom: true }
    }

    #[test]
    fn without_it_nothing_changes() {
        let a = Accent::default();
        assert_eq!((a.length(ms(3), ms(9)), a.after(ms(3), ms(2)), a.closer(0), a.slows(0)), (ms(6), ms(5), 1.0, false));
        let z = Accent { slow: false, ..slow(5_000) };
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
        let v = heard(a, from, RATE * 3);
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
}
