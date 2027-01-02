//! The transitions between the clips of a reel: which one goes where, how long
//! it takes, and how the sound of one clip becomes that of the next. Nothing
//! here is about one game or about Windows; `render` draws them.

use crate::scene::{SOUND_BLOCK, Stretch};

/// The looks. The numbers are the ones the shader in `render` knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The camera whips sideways, into the next clip.
    Whip = 0,
    /// The same, up or down.
    Swipe = 1,
    /// A rush forward, through one clip into the other.
    Zoom = 2,
    /// The picture turns a quarter, and lands as the next clip.
    Spin = 3,
    /// One soft burst of light.
    Flash = 4,
    /// Bands of the picture jump aside and come back as the next clip.
    Glitch = 5,
}

const KINDS: [Kind; 6] = [Kind::Whip, Kind::Zoom, Kind::Glitch, Kind::Swipe, Kind::Flash, Kind::Spin];

impl Kind {
    /// In ms. Short: they join clips, they aren't something to watch.
    fn ms(self) -> i64 {
        match self {
            Kind::Whip | Kind::Swipe | Kind::Flash => 400,
            Kind::Zoom | Kind::Spin | Kind::Glitch => 500,
        }
    }
}

/// One clip becoming the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Join {
    pub kind: Kind,
    /// How long both clips play at once, in the unit of the stretches.
    pub len: i64,
    /// Which way it moves: 1 or -1.
    pub way: f32,
}

/// Anything shorter is a plain cut.
const SHORTEST_MS: i64 = 150;
/// A transition takes up to a third of a clip, so that one at each end still
/// leaves some of it alone.
const SHARE: i64 = 3;

/// Puts a transition before each of the stretches in `at` (indices, 1 and up).
/// Both clips play during one, and that needs footage: it comes from just
/// outside the clips where the files have it, half from each, so what was
/// chosen stays clear of the transition and the video as long as it was. Where
/// a file has no more, the clip itself is used. `ends` are the ends of the
/// files; `ms` is how much of the unit goes in a millisecond.
///
/// The result has one entry for each stretch: the transition into it, if any.
/// Puts a transition before each of the stretches in `at` (default `Montage` style).
pub fn plan(stretches: &mut [Stretch], ends: &[i64], at: &[usize], ms: i64) -> Vec<Option<Join>> {
    plan_with(stretches, ends, at, ms, crate::accent::Style::Montage)
}

/// Puts a transition before each of the stretches in `at`, picking kinds and
/// durations tailored to the selected editing `style`.
pub fn plan_with(stretches: &mut [Stretch], ends: &[i64], at: &[usize], ms: i64, style: crate::accent::Style) -> Vec<Option<Join>> {
    let pool: &[Kind] = match style {
        crate::accent::Style::Clean => &[Kind::Whip, Kind::Swipe, Kind::Flash],
        crate::accent::Style::Montage => &KINDS,
        crate::accent::Style::Hype => &[Kind::Zoom, Kind::Glitch, Kind::Flash, Kind::Whip, Kind::Spin],
    };
    let len: Vec<i64> = stretches.iter().map(|s| s.to - s.from).collect();
    // The same reel gets the same transitions each time it's made.
    let mut seed = stretches.iter().fold(0x9E37_79B9_7F4A_7C15u64, |h, s| (h ^ s.from as u64).wrapping_mul(0x100_0000_01B3).rotate_left(23) ^ s.to as u64);
    let mut left: Vec<Kind> = Vec::new();
    let mut last = None;
    let mut out = vec![None; stretches.len()];
    for i in 1..stretches.len() {
        if !at.contains(&i) {
            continue;
        }
        if len[i - 1].min(len[i]) / SHARE < SHORTEST_MS * ms {
            continue;
        }
        if left.is_empty() {
            left = pool.to_vec();
        }
        // Every look once before any comes back, and never twice in a row.
        let mut n = (random(&mut seed) % left.len() as u64) as usize;
        if Some(left[n]) == last && left.len() > 1 {
            n = (n + 1) % left.len();
        }
        let kind = left.remove(n);
        last = Some(kind);
        let scaled_ms = match style {
            crate::accent::Style::Clean => kind.ms() * 3 / 4,
            crate::accent::Style::Montage => kind.ms(),
            crate::accent::Style::Hype => kind.ms() * 7 / 10,
        };
        let long = (scaled_ms * ms).min(len[i - 1] / SHARE).min(len[i] / SHARE);
        let half = long / 2;
        stretches[i - 1].to += half.min(ends[i - 1] - stretches[i - 1].to).max(0);
        stretches[i].from -= half.min(stretches[i].from).max(0);
        out[i] = Some(Join { kind, len: long, way: if random(&mut seed) % 2 == 0 { 1.0 } else { -1.0 } });
    }
    out
}

/// splitmix64.
fn random(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Mixes `b` into `a` (16-bit stereo, equally long), going from all `a` to all
/// `b` over `len` frames; the first frame given is number `at` of them. Equally
/// loud all the way.
pub fn crossfade(a: &mut [u8], b: &[u8], at: i64, len: i64) {
    for (n, (fa, fb)) in a.chunks_exact_mut(SOUND_BLOCK).zip(b.chunks_exact(SOUND_BLOCK)).enumerate() {
        let p = ((at + n as i64) as f32 / len.max(1) as f32).clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
        let (out, into) = (p.cos(), p.sin());
        for (sa, sb) in fa.chunks_exact_mut(2).zip(fb.chunks_exact(2)) {
            let v = |s: &[u8]| i16::from_le_bytes([s[0], s[1]]) as f32;
            let mixed = (v(sa) * out + v(sb) * into).round() as i16; // saturates
            sa.copy_from_slice(&mixed.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(from: i64, to: i64) -> Stretch {
        Stretch { from, to }
    }

    #[test]
    fn footage_from_outside_the_clips_is_used_first() {
        let mut v = [s(5_000, 15_000), s(8_000, 20_000)];
        let j = plan(&mut v, &[60_000, 60_000], &[1], 1);
        let join = j[1].unwrap();
        assert!(j[0].is_none() && (400..=500).contains(&join.len));
        let half = join.len / 2;
        assert_eq!((v[0].from, v[0].to), (5_000, 15_000 + half));
        assert_eq!((v[1].from, v[1].to), (8_000 - half, 20_000));
        // The video is as long as the clips.
        assert_eq!(v.iter().map(|x| x.to - x.from).sum::<i64>() - join.len, 22_000);
    }

    #[test]
    fn clips_give_up_an_edge_when_there_is_nothing_around_them() {
        let mut v = [s(0, 10_000), s(0, 10_000)];
        let j = plan(&mut v, &[10_000, 10_000], &[1], 1);
        assert!(j[1].is_some());
        assert_eq!((v[0].to, v[1].from), (10_000, 0));
    }

    #[test]
    fn short_clips_get_short_transitions_or_none() {
        let mut v = [s(0, 900), s(0, 600), s(0, 400), s(0, 9_000)];
        let j = plan(&mut v, &[900, 600, 400, 9_000], &[1, 2, 3], 1);
        assert_eq!(j[1].unwrap().len, 200);
        assert!(j[2].is_none() && j[3].is_none());
        // Only where one clip ends and another starts.
        let j = plan(&mut [s(0, 9_000), s(0, 9_000), s(0, 9_000)], &[9_000; 3], &[2], 1);
        assert!(j[1].is_none() && j[2].is_some());
    }

    #[test]
    fn every_look_is_used_before_one_returns() {
        for shift in 0..50 {
            let mut v: Vec<_> = (0..13).map(|i| s(i * 777 + shift, i * 777 + shift + 9_000)).collect();
            let again = v.clone();
            let at: Vec<usize> = (1..13).collect();
            let kinds: Vec<Kind> = plan(&mut v, &[60_000; 13], &at, 1).iter().flatten().map(|j| j.kind).collect();
            for round in kinds.chunks(6) {
                assert!(KINDS.iter().all(|k| round.contains(k)), "{kinds:?}");
            }
            assert!(kinds.windows(2).all(|w| w[0] != w[1]), "{kinds:?}");
            let twice: Vec<Kind> = plan(&mut again.clone(), &[60_000; 13], &at, 1).iter().flatten().map(|j| j.kind).collect();
            assert_eq!(kinds, twice);
        }
    }

    #[test]
    fn sound_fades_from_one_clip_to_the_other() {
        let pcm = |v: i16, n: usize| v.to_le_bytes().repeat(n * 2);
        let at = |b: &[u8], n: usize| i16::from_le_bytes([b[n * 4], b[n * 4 + 1]]);
        // In two pieces, as it is written.
        let (mut a, mut c) = (pcm(10_000, 50), pcm(10_000, 51));
        crossfade(&mut a, &pcm(0, 50), 0, 100);
        crossfade(&mut c, &pcm(0, 51), 50, 100);
        a.extend(c);
        assert_eq!((at(&a, 0), at(&a, 50), at(&a, 100)), (10_000, 7_071, 0));
        // Too loud together: as loud as it goes, not wrapped around.
        let mut a = pcm(32_000, 1);
        crossfade(&mut a, &pcm(32_000, 1), 50, 100);
        assert_eq!(at(&a, 0), i16::MAX);
    }

    #[test]
    fn plan_with_styles_adjusts_kinds_and_pacing() {
        let at: Vec<usize> = (1..10).collect();
        let mut clean_v: Vec<_> = (0..10).map(|i| s(i * 1_000, i * 1_000 + 8_000)).collect();
        let clean = plan_with(&mut clean_v, &[60_000; 10], &at, 1, crate::accent::Style::Clean);
        for j in clean.iter().flatten() {
            assert!(matches!(j.kind, Kind::Whip | Kind::Swipe | Kind::Flash), "{j:?}");
            assert!(j.len <= 300, "clean transitions should be snappy: {j:?}");
        }
        let mut hype_v: Vec<_> = (0..10).map(|i| s(i * 1_000, i * 1_000 + 8_000)).collect();
        let hype = plan_with(&mut hype_v, &[60_000; 10], &at, 1, crate::accent::Style::Hype);
        for j in hype.iter().flatten() {
            assert!(!matches!(j.kind, Kind::Swipe), "hype skips swipe: {j:?}");
            assert!(j.len <= 350, "hype transitions should be tight: {j:?}");
        }
    }
}
