//! Hears when the player laughs or shouts, from the microphone alone, before
//! it's mixed with the game (pure logic; the thread is in `ears`). Nothing in
//! it is about one game, and no sound is kept: only when it happened.
//!
//! Every half second the last second of the voice goes through a small model
//! (YAMNet, see `tools/voice_model.py`) that tells laughter, shouting and talk
//! from a keyboard, a cough or the game coming out of the speakers. Shouting is
//! told by loudness too, against how loud this player usually talks.

use std::collections::VecDeque;
use std::f32::consts::PI;

use serde::{Deserialize, Serialize};

use crate::encoder::AUDIO_RATE;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReactionKind {
    Laugh,
    Shout,
}

/// The player laughing or shouting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reaction {
    pub kind: ReactionKind,
    pub start_ms: i64,
    pub end_ms: i64,
    /// How clear or loud it was, 0 to 1.
    pub strength: f32,
}

/// What the model hears in a window, each 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Heard {
    pub talk: f32,
    pub shout: f32,
    pub laugh: f32,
}

// ------------------------------------------------------------- the model

/// The model's sample rate.
pub const RATE: usize = 16_000;
/// Samples in the window it hears.
pub const WINDOW: usize = 15_600;
const HOP: usize = 7_680;
const FRAMES: usize = 96;
const FRAME: usize = 400;
const FRAME_STEP: usize = 160;
const FFT: usize = 512;
const BANDS: usize = 64;
const SOUNDS: usize = 20;

/// Each pair of layers: the step of the first, the channels out of the second.
const LAYERS: [(usize, usize); 13] =
    [(1, 64), (2, 128), (1, 128), (2, 256), (1, 256), (2, 512), (1, 512), (1, 512), (1, 512), (1, 512), (1, 512), (2, 1024), (1, 1024)];

struct Layer {
    /// One row of output channels after another.
    w: Vec<f32>,
    bias: Vec<f32>,
}

pub struct Model {
    first: Layer,
    pairs: Vec<(Layer, Layer)>,
    last: Layer,
    hann: Vec<f32>,
    /// For each band, its first FFT bin and the weights from there on.
    mel: Vec<(usize, Vec<f32>)>,
}

/// A picture `h` high and `w` wide with `c` channels a pixel.
struct Map {
    h: usize,
    w: usize,
    c: usize,
    v: Vec<f32>,
}

fn relu(row: &mut [f32], bias: &[f32]) {
    for (x, b) in row.iter_mut().zip(bias) {
        *x = (*x + b).max(0.0);
    }
}

/// Calls `f(output pixel, input pixel, kernel cell)` for each 3x3 neighbour
/// inside the picture. Padded as the model was trained: with step 2, only
/// after the end (the sizes are even).
fn neighbours(h: usize, w: usize, step: usize, mut f: impl FnMut(usize, usize, usize)) -> (usize, usize) {
    let (oh, ow, before) = (h / step, w / step, if step == 1 { 1 } else { 0 });
    for y in 0..oh {
        for x in 0..ow {
            for k in 0..9 {
                let (iy, ix) = ((y * step + k / 3).wrapping_sub(before), (x * step + k % 3).wrapping_sub(before));
                if iy < h && ix < w {
                    f(y * ow + x, iy * w + ix, k);
                }
            }
        }
    }
    (oh, ow)
}

impl Model {
    pub fn load() -> Self {
        let mut data = &include_bytes!("../assets/voice.bin")[4..];
        let mut take = |n: usize| {
            let (a, b) = data.split_at(n);
            data = b;
            a
        };
        let mut layer = |rows: usize, out: usize| {
            let mut floats = || take(out * 4).chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect::<Vec<_>>();
            let (scale, bias) = (floats(), floats());
            let w = take(rows * out).iter().enumerate().map(|(i, &q)| q as i8 as f32 * scale[i % out]).collect();
            Layer { w, bias }
        };
        let first = layer(9, 32);
        let mut c = 32;
        let pairs = LAYERS
            .iter()
            .map(|&(_, out)| {
                let pair = (layer(9, c), layer(c, out));
                c = out;
                pair
            })
            .collect();
        let last = layer(c, SOUNDS);
        let hann = (0..FRAME).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / FRAME as f32).cos()).collect();
        Self { first, pairs, last, hann, mel: mel_bands() }
    }

    /// What's in `WINDOW` samples at 16 kHz.
    pub fn hear(&self, sound: &[f32]) -> Heard {
        let s = self.sounds(sound);
        let most = |r: std::ops::Range<usize>| s[r].iter().copied().fold(0.0, f32::max);
        // In the model's order: speech and a child's; shout, bellow, whoop,
        // yell, children shouting, screaming; laughter in six kinds.
        Heard { talk: most(0..2), shout: most(6..12), laugh: most(13..19) }
    }

    fn sounds(&self, sound: &[f32]) -> Vec<f32> {
        let mut m = Map { h: FRAMES, w: BANDS, c: 1, v: self.spectrum(sound) };
        let mut v = vec![0.0; m.h / 2 * (m.w / 2) * 32];
        let (h, w) = neighbours(m.h, m.w, 2, |o, i, k| {
            for (x, w) in v[o * 32..][..32].iter_mut().zip(&self.first.w[k * 32..][..32]) {
                *x += m.v[i] * w;
            }
        });
        v.chunks_exact_mut(32).for_each(|p| relu(p, &self.first.bias));
        m = Map { h, w, c: 32, v };
        for ((each, across), (step, out)) in self.pairs.iter().zip(LAYERS) {
            let c = m.c;
            let mut v = vec![0.0; m.h / step * (m.w / step) * c];
            let (h, w) = neighbours(m.h, m.w, step, |o, i, k| {
                for ((x, a), w) in v[o * c..][..c].iter_mut().zip(&m.v[i * c..][..c]).zip(&each.w[k * c..][..c]) {
                    *x += a * w;
                }
            });
            v.chunks_exact_mut(c).for_each(|p| relu(p, &each.bias));
            let mut n = vec![0.0; h * w * out];
            for (to, from) in n.chunks_exact_mut(out).zip(v.chunks_exact(c)) {
                // Most are zero after the step before.
                for (a, w) in from.iter().zip(across.w.chunks_exact(out)).filter(|(a, _)| **a != 0.0) {
                    for (x, w) in to.iter_mut().zip(w) {
                        *x += a * w;
                    }
                }
                relu(to, &across.bias);
            }
            m = Map { h, w, c: out, v: n };
        }
        let mut out = self.last.bias.clone();
        for (k, w) in self.last.w.chunks_exact(SOUNDS).enumerate() {
            let mean = m.v.iter().skip(k).step_by(m.c).sum::<f32>() / (m.h * m.w) as f32;
            for (x, w) in out.iter_mut().zip(w) {
                *x += mean * w;
            }
        }
        out.iter().map(|x| 1.0 / (1.0 + (-x).exp())).collect()
    }

    /// How strong each band is in each frame, as logarithms.
    fn spectrum(&self, sound: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(FRAMES * BANDS);
        for f in 0..FRAMES {
            let (mut re, mut im) = ([0.0f32; FFT], [0.0f32; FFT]);
            for (i, h) in self.hann.iter().enumerate() {
                re[i] = sound.get(f * FRAME_STEP + i).copied().unwrap_or(0.0) * h;
            }
            fft(&mut re, &mut im);
            for (first, w) in &self.mel {
                let e: f32 = w.iter().enumerate().map(|(k, w)| w * re[first + k].hypot(im[first + k])).sum();
                out.push((e + 0.001).ln());
            }
        }
        out
    }
}

fn mel_bands() -> Vec<(usize, Vec<f32>)> {
    let mel = |hz: f32| 1127.0 * (1.0 + hz / 700.0).ln();
    let (lo, hi) = (mel(125.0), mel(7500.0));
    let edge = |i: usize| lo + (hi - lo) * i as f32 / (BANDS + 1) as f32;
    (0..BANDS)
        .map(|b| {
            let (l, c, r) = (edge(b), edge(b + 1), edge(b + 2));
            let at = |k: usize| {
                let m = mel(k as f32 * RATE as f32 / FFT as f32);
                ((m - l) / (c - l)).min((r - m) / (r - c)).max(0.0)
            };
            let first = (1..=FFT / 2).find(|&k| at(k) > 0.0).unwrap_or(1);
            (first, (first..=FFT / 2).map(at).take_while(|w| *w > 0.0).collect())
        })
        .collect()
}

/// In place, for a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        for k in 0..len / 2 {
            let (s, c) = (-2.0 * PI * k as f32 / len as f32).sin_cos();
            for a in (k..n).step_by(len) {
                let b = a + len / 2;
                let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                re[a] += x;
                im[a] += y;
            }
        }
        len *= 2;
    }
}

// ---------------------------------------------------------- the listening

/// Quieter than this is nobody talking (dBFS).
const QUIET: f32 = -55.0;
/// The model gets a quiet microphone at this level, raised by at most so much.
const HEAR_AT: f32 = -20.0;
const MOST_RAISE: f32 = 30.0;
/// This sure it's laughter, once; or less sure, twice in a row.
const LAUGH: f32 = 0.3;
const MAYBE_LAUGH: f32 = 0.2;
/// It's a voice at all.
const VOICE: f32 = 0.3;
/// This far above the player's usual voice it's shouting (dB), or less far
/// when it also sounds like it.
const LOUD: f32 = 10.0;
const LOUDER: f32 = 6.0;
const LIKE_SHOUT: f32 = 0.15;
/// Sounds like shouting whatever the level.
const SURE_SHOUT: f32 = 0.5;
/// Windows with talk (two a second) before the usual level is known, and how
/// many of the latest ones it's the middle of.
const KNOWN_AFTER: usize = 12;
const USUAL_OF: usize = 300;
/// Laughing or shouting again within this is still the same one.
const SAME: i64 = 3_000;
const LONGEST: i64 = 20_000;
/// Sound missing for longer than this starts over.
const GAP: i64 = 300;

/// 48 kHz to the model's 16 kHz, one channel, with what 16 kHz can't hold
/// filtered out first.
pub struct Thinner {
    taps: Vec<f32>,
    held: Vec<f32>,
}

const THIN: usize = AUDIO_RATE as usize / RATE;

impl Default for Thinner {
    fn default() -> Self {
        Self::new()
    }
}

impl Thinner {
    pub fn new() -> Self {
        const N: usize = 48;
        let cut = 7_200.0 / AUDIO_RATE as f32;
        let mut taps: Vec<f32> = (0..N)
            .map(|i| {
                let x = i as f32 - (N - 1) as f32 / 2.0;
                (2.0 * PI * cut * x).sin() / (PI * x) * (0.54 - 0.46 * (2.0 * PI * i as f32 / (N - 1) as f32).cos())
            })
            .collect();
        let sum: f32 = taps.iter().sum();
        taps.iter_mut().for_each(|t| *t /= sum);
        Self { held: vec![0.0; N], taps }
    }

    pub fn put(&mut self, frames: &[[i16; 2]], out: &mut Vec<f32>) {
        self.held.extend(frames.iter().map(|f| (f[0] as f32 + f[1] as f32) / 65_536.0));
        let n = self.taps.len();
        let mut i = 0;
        while i + n <= self.held.len() {
            out.push(self.held[i..i + n].iter().zip(&self.taps).map(|(a, b)| a * b).sum());
            i += THIN;
        }
        self.held.drain(..i.min(self.held.len()));
    }
}

/// How loud it is for a third of a second or more, in dBFS: longer than a key
/// or a knock on the desk.
fn level(sound: &[f32]) -> f32 {
    let mut tenths: Vec<f32> = sound.chunks_exact(RATE / 10).map(|c| c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).collect();
    tenths.sort_by(|a, b| b.total_cmp(a));
    10.0 * tenths.get(2).copied().unwrap_or(0.0).max(1e-12).log10()
}

/// Sound that is this loud, as loud as the model is used to.
fn raised(sound: &[f32], level: f32) -> Vec<f32> {
    let by = 10f32.powf((HEAR_AT - level).clamp(0.0, MOST_RAISE) / 20.0);
    sound.iter().map(|x| x * by).collect()
}

/// It's talk, or shouting that may have words in it. Less sure than `VOICE`: a
/// word that's left out can't be put back by whoever reads it.
const WORDS: f32 = 0.15;

/// The stretches of `sound` (at `RATE`) with somebody talking, in samples.
pub fn talk(sound: &[f32], mut model: impl FnMut(&[f32]) -> Heard) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while at < sound.len() {
        let mut w = sound[at..sound.len().min(at + WINDOW)].to_vec();
        w.resize(WINDOW, 0.0);
        let level = level(&w);
        let h = if level < QUIET { Heard::default() } else { model(&raised(&w, level)) };
        if h.talk.max(h.shout) >= WORDS {
            let end = sound.len().min(at + WINDOW);
            match out.last_mut().filter(|l| l.1 >= at) {
                Some(l) => l.1 = end,
                None => out.push((at, end)),
            }
        }
        at += HOP;
    }
    out
}

/// One that may still go on.
struct Open {
    start_ms: i64,
    end_ms: i64,
    /// Windows with each, and the clearest of them.
    laughs: (u32, f32),
    shouts: (u32, f32),
}

impl Open {
    fn done(self) -> Option<Reaction> {
        let laugh = self.laughs.1 >= LAUGH || self.laughs.0 >= 2;
        let (kind, strength) = match (laugh, self.shouts.0 > 0) {
            (true, true) if self.shouts.0 > self.laughs.0 => (ReactionKind::Shout, self.shouts.1),
            (true, _) => (ReactionKind::Laugh, self.laughs.1),
            (false, true) => (ReactionKind::Shout, self.shouts.1),
            (false, false) => return None,
        };
        Some(Reaction { kind, start_ms: self.start_ms, end_ms: self.end_ms, strength })
    }
}

/// Listens to a microphone as it comes in.
pub struct Listener<M> {
    model: M,
    thinner: Thinner,
    sound: Vec<f32>,
    /// When `sound` starts, and when the next packet should.
    start_ms: f64,
    next_ms: Option<f64>,
    /// How loud the latest windows with talk were.
    usual: VecDeque<f32>,
    open: Option<Open>,
}

impl<M: FnMut(&[f32]) -> Heard> Listener<M> {
    /// `model` says what's in `WINDOW` samples (see `Model::hear`).
    pub fn new(model: M) -> Self {
        Self { model, thinner: Thinner::new(), sound: Vec::new(), start_ms: 0.0, next_ms: None, usual: VecDeque::new(), open: None }
    }

    /// The microphone from `t_ms` on, at the recording's rate and before any
    /// change of volume. Gives back what has ended by now.
    pub fn put(&mut self, t_ms: i64, frames: &[[i16; 2]]) -> Vec<Reaction> {
        let mut out = Vec::new();
        if self.next_ms.is_none_or(|n| (t_ms as f64 - n).abs() > GAP as f64) {
            out.extend(self.finish());
            self.start_ms = t_ms as f64;
            self.next_ms = Some(t_ms as f64);
        }
        *self.next_ms.get_or_insert(0.0) += frames.len() as f64 * 1000.0 / AUDIO_RATE as f64;
        self.thinner.put(frames, &mut self.sound);
        while self.sound.len() >= WINDOW {
            out.extend(self.window());
            self.sound.drain(..HOP);
            self.start_ms += HOP as f64 * 1000.0 / RATE as f64;
        }
        out
    }

    /// The microphone stopped: whatever was going on has ended.
    pub fn finish(&mut self) -> Option<Reaction> {
        self.thinner = Thinner::new();
        self.sound.clear();
        self.next_ms = None;
        self.open.take().and_then(Open::done)
    }

    /// How loud this player usually talks, once known.
    pub fn usual(&self) -> Option<f32> {
        if self.usual.len() < KNOWN_AFTER {
            return None;
        }
        let mut v: Vec<f32> = self.usual.iter().copied().collect();
        v.sort_by(f32::total_cmp);
        Some(v[v.len() / 2])
    }

    fn window(&mut self) -> Option<Reaction> {
        let from = self.start_ms as i64;
        let to = from + (WINDOW * 1000 / RATE) as i64;
        let sound = &self.sound[..WINDOW];
        let level = level(sound);
        let h = if level < QUIET { Heard::default() } else { (self.model)(&raised(sound, level)) };
        let over = self.usual().map_or(0.0, |u| level - u);
        let voice = h.talk.max(h.shout).max(h.laugh) >= VOICE;
        let laugh = h.laugh >= MAYBE_LAUGH;
        let shout = h.shout >= SURE_SHOUT || (over >= LOUDER && h.shout >= LIKE_SHOUT) || (over >= LOUD && voice);
        if voice && !laugh {
            self.usual.push_back(level);
            if self.usual.len() > USUAL_OF {
                self.usual.pop_front();
            }
        }
        let ended = self.open.as_ref().is_some_and(|o| from - o.end_ms > SAME || to - o.start_ms > LONGEST);
        let done = if ended { self.open.take().and_then(Open::done) } else { None };
        if laugh || shout {
            let o = self.open.get_or_insert(Open { start_ms: from, end_ms: to, laughs: (0, 0.0), shouts: (0, 0.0) });
            o.end_ms = to;
            if laugh {
                o.laughs = (o.laughs.0 + 1, o.laughs.1.max(h.laugh));
            } else {
                o.shouts = (o.shouts.0 + 1, o.shouts.1.max(h.shout).max(over / 20.0).min(1.0));
            }
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F0: f64 = 220.0;
    /// What the original model, unrounded, makes of `syllables`: its first 20
    /// sounds, before they're squeezed into 0 to 1.
    const YAMNET: [f32; SOUNDS] = [-3.16, -5.63, -6.51, -7.13, -16.63, -7.60, -6.39, -8.56, -6.71, -10.21, -18.41, -4.81, -16.16, -6.15, -14.11, -10.35, -9.04, -12.70, -9.81, -8.07];

    /// Syllables sung on "eh".
    fn syllables() -> Vec<f32> {
        let mut phase = 0.0f64;
        (0..WINDOW)
            .map(|i| {
                let p = (i as f64 / RATE as f64 * 4.5).fract();
                phase += std::f64::consts::TAU * F0 * (1.2 - 0.2 * p) / RATE as f64;
                let loud = if p < 0.6 { (std::f64::consts::PI * p / 0.6).sin() * 0.1 } else { 0.0 };
                let formant = |f: f64| [(550.0, 250.0, 1.0), (1900.0, 400.0, 0.5), (2600.0, 400.0, 0.3)].iter().map(|(at, wide, a): &(f64, f64, f64)| a * (-((f - at) / wide).powi(2)).exp()).sum::<f64>();
                ((1..17).map(|k| (k as f64 * phase).sin() * formant(k as f64 * F0)).sum::<f64>() * loud) as f32
            })
            .collect()
    }

    #[test]
    fn finds_where_somebody_talks() {
        let talking = |s: &[f32]| Heard { talk: if s.iter().any(|x| x.abs() > 0.1) { 0.9 } else { 0.0 }, ..Heard::default() };
        let mut sound = vec![0.0f32; RATE * 10];
        assert!(talk(&sound, talking).is_empty());
        sound[RATE * 4..RATE * 6].iter_mut().enumerate().for_each(|(i, x)| *x = (i as f32 * 0.3).sin() * 0.05);
        let found = talk(&sound, talking);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].0 <= RATE * 4 && found[0].0 >= RATE * 3 && found[0].1 >= RATE * 6 && found[0].1 <= RATE * 7, "{found:?}");
        // To the very end, and for less than a window.
        let short: Vec<f32> = sound[RATE * 5..RATE * 5 + RATE / 2].to_vec();
        assert_eq!(talk(&short, talking), [(0, RATE / 2)]);
    }

    #[test]
    fn hears_what_the_original_model_hears() {
        let got = Model::load().sounds(&syllables());
        for (i, (a, b)) in got.iter().zip(YAMNET).enumerate() {
            let a = (a / (1.0 - a)).ln();
            assert!((a - b).abs() < 1.0, "sound {i}: {a} instead of {b}");
        }
    }

    #[test]
    fn silence_is_nothing() {
        let h = Model::load().hear(&[0.0; WINDOW]);
        assert!(h.talk < 0.1 && h.shout < 0.1 && h.laugh < 0.1, "{h:?}");
    }

    #[test]
    fn thins_out_without_folding_high_sounds_down() {
        let tone = |hz: f32| {
            let frames: Vec<[i16; 2]> = (0..48_000).map(|i| [((2.0 * PI * hz * i as f32 / 48_000.0).sin() * 16_384.0) as i16; 2]).collect();
            let (mut t, mut out) = (Thinner::new(), Vec::new());
            // In uneven pieces, as a device delivers them.
            frames.chunks(441).for_each(|c| t.put(c, &mut out));
            assert!((out.len() as i64 - 16_000).abs() <= 1, "{}", out.len());
            level(&out[1_000..])
        };
        assert!((tone(1_000.0) - -9.0).abs() < 0.3, "{}", tone(1_000.0));
        assert!(tone(11_000.0) < -45.0, "{}", tone(11_000.0));
    }

    const TALK: Heard = Heard { talk: 0.9, shout: 0.0, laugh: 0.0 };
    const LAUGHTER: Heard = Heard { talk: 0.1, shout: 0.0, laugh: 0.8 };
    const KEYS: Heard = Heard { talk: 0.02, shout: 0.01, laugh: 0.0 };

    /// Plays seconds of (dBFS, what the model says of it) one after another.
    fn hear(parts: &[(f32, Heard)]) -> (Vec<Reaction>, Option<f32>) {
        let mut all = Vec::new();
        let heard = std::cell::RefCell::new(VecDeque::new());
        let mut l = Listener::new(|_: &[f32]| heard.borrow_mut().pop_front().unwrap());
        for (s, (db, h)) in parts.iter().enumerate() {
            let a = 10f32.powf(db / 20.0) * std::f32::consts::SQRT_2 * 32_768.0;
            for p in 0..100 {
                heard.borrow_mut().clear();
                heard.borrow_mut().push_back(*h);
                let frames: Vec<[i16; 2]> = (0..480).map(|i| [((2.0 * PI * 500.0 * i as f32 / 48_000.0).sin() * a) as i16; 2]).collect();
                all.extend(l.put(1_000_000 + s as i64 * 1_000 + p * 10, &frames));
            }
        }
        all.extend(l.finish());
        (all, l.usual())
    }
    fn secs(n: usize, db: f32, h: Heard) -> Vec<(f32, Heard)> {
        vec![(db, h); n]
    }

    #[test]
    fn laughing_is_one_reaction_with_its_times() {
        let (r, usual) = hear(&[secs(20, -30.0, TALK), secs(4, -30.0, LAUGHTER), secs(2, -30.0, TALK), secs(2, -30.0, LAUGHTER), secs(10, -30.0, TALK)].concat());
        assert!((usual.unwrap() - -30.0).abs() < 0.5, "{usual:?}");
        assert_eq!(r.len(), 1, "{r:?}");
        assert_eq!(r[0].kind, ReactionKind::Laugh);
        assert!((r[0].start_ms - 1_019_500).abs() <= 600 && (r[0].end_ms - 1_028_300).abs() <= 600, "{r:?}");
        assert_eq!(r[0].strength, 0.8);
    }

    #[test]
    fn a_maybe_laugh_counts_only_twice() {
        let maybe = Heard { laugh: 0.25, ..KEYS };
        let mut o = Open { start_ms: 0, end_ms: 975, laughs: (1, maybe.laugh), shouts: (0, 0.0) };
        assert!(Open { ..o }.done().is_none());
        o.laughs.0 = 2;
        assert_eq!(o.done().unwrap().kind, ReactionKind::Laugh);
    }

    #[test]
    fn shouting_is_louder_than_this_player_talks() {
        let with = |usual, loud, h| hear(&[secs(20, usual, TALK), secs(2, loud, h), secs(5, usual, TALK)].concat()).0;
        assert_eq!(with(-40.0, -25.0, TALK).iter().map(|r| r.kind).collect::<Vec<_>>(), [ReactionKind::Shout]);
        // Someone who's always that loud, a little louder, and a desk being hit.
        assert!(with(-25.0, -25.0, TALK).is_empty());
        assert!(with(-40.0, -34.0, TALK).is_empty());
        assert!(hear(&[secs(20, -40.0, TALK), secs(5, -10.0, KEYS)].concat()).0.is_empty());
        // Louder and it sounds like shouting.
        assert_eq!(with(-40.0, -33.0, Heard { shout: 0.2, ..TALK }).len(), 1);
    }

    #[test]
    fn a_knock_while_talking_is_not_a_shout() {
        let mut sound = vec![0.01f32; WINDOW];
        sound[5_000..8_000].fill(0.5);
        assert!((level(&sound) - -40.0).abs() < 0.1, "{}", level(&sound));
    }

    #[test]
    fn loud_means_nothing_until_the_usual_voice_is_known() {
        assert!(hear(&[secs(2, -40.0, TALK), secs(2, -15.0, TALK)].concat()).0.is_empty());
        assert_eq!(hear(&secs(2, -15.0, Heard { shout: 0.7, ..TALK })).0.len(), 1);
    }

    #[test]
    fn a_quiet_microphone_never_reaches_the_model() {
        assert!(hear(&secs(10, -70.0, LAUGHTER)).0.is_empty());
    }

    #[test]
    fn a_long_one_is_cut_and_a_gap_ends_it() {
        let (r, _) = hear(&secs(45, -30.0, LAUGHTER));
        assert_eq!(r.len(), 3, "{r:?}");
        assert!(r.iter().all(|r| r.end_ms - r.start_ms <= LONGEST), "{r:?}");
        let mut l = Listener::new(|_: &[f32]| LAUGHTER);
        let second = vec![[8_000i16, 8_000]; 48_000];
        assert!(l.put(0, &second).is_empty() && l.put(1_000, &second).is_empty());
        // The microphone was away for a while.
        assert_eq!(l.put(60_000, &second).len(), 1);
    }
}
