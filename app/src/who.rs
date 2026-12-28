//! Tells voices apart: which of the lines heard in one sound were said by the
//! same person. A small model turns a voice into a row of numbers that lie
//! close together for one person; those are never kept.
//!
//! The model is WeSpeaker's ResNet34, downloaded with the captions for friends.
//! It comes before the words: hearing several people as one costs whole
//! sentences.

use std::f32::consts::PI;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use ort::session::Session;
use ort::value::Tensor;

use crate::voice::RATE;

const MODEL: &str = "voices.onnx";
const FROM: &str = "https://huggingface.co/csukuangfj/speaker-embedding-models/resolve/7829dca2f727a909e19d85983779c16db91a8f98/wespeaker_en_voxceleb_resnet34_LM.onnx";
pub const SIZE: u64 = 26_530_589;
const SHA256: &str = "ce2c5db3fb2c438f1d58de35577c951bc27ea0d41ef74968de4a480a1a59e39b";

pub fn file(dir: &Path) -> PathBuf {
    dir.join(MODEL)
}

pub fn ready(dir: &Path) -> bool {
    std::fs::metadata(file(dir)).is_ok_and(|m| m.len() == SIZE)
}

pub fn remove(dir: &Path) {
    let _ = std::fs::remove_file(file(dir));
}

/// Downloads the model, once. `progress` gets 0..1.
pub fn fetch(dir: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    if ready(dir) { Ok(()) } else { crate::speech::download(FROM, &file(dir), SIZE, SHA256, progress, cancel) }
}

/// What the model gets: how loud each of 80 bands is, every 10 ms.
const BANDS: usize = 80;
const FRAME: usize = RATE / 40;
const STEP: usize = RATE / 100;
const FFT: usize = 512;

/// In place, `re` and `im` as long as a power of two.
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
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        len *= 2;
    }
}

/// As Kaldi makes them, which the model learned with, less their mean.
fn bands(sound: &[f32]) -> Vec<f32> {
    let mel = |hz: f32| 1127.0 * (1.0 + hz / 700.0).ln();
    let (low, high) = (mel(20.0), mel(RATE as f32 / 2.0));
    let wide = (high - low) / (BANDS + 1) as f32;
    let weights: Vec<Vec<(usize, f32)>> = (0..BANDS)
        .map(|b| {
            let left = low + b as f32 * wide;
            let bins = (0..FFT / 2).filter_map(|i| {
                let m = (mel(i as f32 * RATE as f32 / FFT as f32) - left) / wide;
                (m > 0.0 && m < 2.0).then_some((i, if m <= 1.0 { m } else { 2.0 - m }))
            });
            bins.collect()
        })
        .collect();
    let window: Vec<f32> = (0..FRAME).map(|i| (0.5 - 0.5 * (2.0 * PI * i as f32 / (FRAME - 1) as f32).cos()).powf(0.85)).collect();
    let n = if sound.len() < FRAME { 0 } else { (sound.len() - FRAME) / STEP + 1 };
    let mut out = Vec::with_capacity(n * BANDS);
    for f in 0..n {
        let mut x: Vec<f32> = sound[f * STEP..][..FRAME].iter().map(|s| s * 32_768.0).collect();
        let mean = x.iter().sum::<f32>() / FRAME as f32;
        x.iter_mut().for_each(|s| *s -= mean);
        for i in (1..FRAME).rev() {
            x[i] -= 0.97 * x[i - 1];
        }
        x[0] -= 0.97 * x[0];
        x.iter_mut().zip(&window).for_each(|(s, w)| *s *= w);
        x.resize(FFT, 0.0);
        let mut im = vec![0.0; FFT];
        fft(&mut x, &mut im);
        out.extend(weights.iter().map(|w| w.iter().map(|(i, k)| (x[*i] * x[*i] + im[*i] * im[*i]) * k).sum::<f32>().max(f32::EPSILON).ln()));
    }
    for b in 0..BANDS {
        let mean = out.iter().skip(b).step_by(BANDS).sum::<f32>() / n.max(1) as f32;
        out.iter_mut().skip(b).step_by(BANDS).for_each(|v| *v -= mean);
    }
    out
}

/// A voice shorter than this says too little about whose it is.
const SHORT: usize = RATE / 2;
/// More than this of one line adds nothing.
const LONG: usize = 6 * RATE;
/// Sound below this at the ends of a line isn't the voice.
const SILENT: f32 = 0.004;

pub struct Voices(Session);

/// A voice as numbers, of length 1.
pub type Print = Vec<f32>;

impl Voices {
    /// `runtime` is the folder ONNX Runtime is in (see `netread`).
    pub fn open(dir: &Path, runtime: &Path) -> Result<Self> {
        Ok(Self(crate::netread::on_the_processor(runtime, &file(dir))?))
    }

    /// Whose voice it is. None if there's too little of it.
    pub fn print(&mut self, sound: &[f32]) -> Result<Option<Print>> {
        let loud = |x: &f32| x.abs() > SILENT;
        let (Some(a), Some(b)) = (sound.iter().position(loud), sound.iter().rposition(loud)) else { return Ok(None) };
        let sound = &sound[a..=b];
        if sound.len() < SHORT {
            return Ok(None);
        }
        let v = bands(&sound[..sound.len().min(LONG)]);
        let e = |e: ort::Error| anyhow!("telling voices apart: {e}");
        let x = Tensor::from_array(([1, v.len() / BANDS, BANDS], v)).map_err(e)?;
        let out = self.0.run(ort::inputs![x]).map_err(e)?;
        let (_, v) = out[0].try_extract_tensor::<f32>().map_err(e)?;
        let len = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(f32::EPSILON);
        Ok(Some(v.iter().map(|x| x / len).collect()))
    }
}

/// Voices at least this alike, on average, are one person's.
const ALIKE: f32 = 0.2;

/// Which of them are the same person, numbered as they come. None stays None.
pub fn group(prints: &[Option<Print>]) -> Vec<Option<usize>> {
    let mut groups: Vec<Vec<usize>> = (0..prints.len()).filter(|i| prints[*i].is_some()).map(|i| vec![i]).collect();
    let like = |a: usize, b: usize| prints[a].iter().flatten().zip(prints[b].iter().flatten()).map(|(x, y)| x * y).sum::<f32>();
    // How alike two groups are: the mean over all their pairs, kept up to date.
    let mut all: Vec<Vec<f32>> = groups.iter().map(|a| groups.iter().map(|b| like(a[0], b[0])).collect()).collect();
    loop {
        let pairs = (0..groups.len()).flat_map(|a| (0..a).map(move |b| (a, b)));
        let Some((a, b)) = pairs.max_by(|x, y| all[x.0][x.1].total_cmp(&all[y.0][y.1])).filter(|(a, b)| all[*a][*b] >= ALIKE) else { break };
        let (na, nb) = (groups[a].len() as f32, groups[b].len() as f32);
        for c in 0..groups.len() {
            let v = (all[a][c] * na + all[b][c] * nb) / (na + nb);
            (all[b][c], all[c][b]) = (v, v);
        }
        all.remove(a);
        all.iter_mut().for_each(|r| {
            r.remove(a);
        });
        let gone = groups.remove(a);
        groups[b].extend(gone);
    }
    groups.sort_by_key(|g| g.iter().min().copied());
    let mut out = vec![None; prints.len()];
    for (n, g) in groups.iter().enumerate() {
        g.iter().for_each(|i| out[*i] = Some(n));
    }
    out
}

/// Levels are taken this often.
const TICK: usize = RATE / 50;
/// A dip this long between two pieces of talk can be one person giving way to
/// the next.
const DIP: usize = RATE / 5;
/// A longer piece is cut where it's quietest: people don't always wait.
const PIECE: usize = RATE * 2;
/// Too short to tell: the same person as in a piece this close by.
const NEAR: usize = RATE * 3 / 2;

/// The pieces of talk to tell apart, each most likely by one person. `talk` is
/// where somebody talks at all.
fn pieces(sound: &[f32], talk: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for &(from, to) in talk {
        let level: Vec<f32> = sound[from..to.min(sound.len())].chunks(TICK).map(|c| (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt()).collect();
        // What it's like between words: a hum, or nothing at all.
        let mut sorted = level.clone();
        sorted.sort_by(f32::total_cmp);
        let Some(loud) = sorted.get(sorted.len() * 9 / 10) else { continue };
        let floor = (sorted[sorted.len() / 10] * 2.0).min(loud * 0.25).max(SILENT / 2.0);
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for i in (0..level.len()).filter(|i| level[*i] > floor) {
            match runs.last_mut().filter(|r| (i - r.1) * TICK < DIP) {
                Some(r) => r.1 = i + 1,
                None => runs.push((i, i + 1)),
            }
        }
        while let Some((a, b)) = runs.pop() {
            if (b - a) * TICK <= PIECE {
                out.push((from + a * TICK, (from + b * TICK).min(sound.len())));
                continue;
            }
            // Not close to an end: neither side may be too short to tell.
            let edge = PIECE / TICK * 2 / 5;
            let quiet = |i: usize| level[i - 1] + level[i] + level[i + 1];
            let cut = (a + edge..b - edge).min_by(|x, y| quiet(*x).total_cmp(&quiet(*y))).unwrap_or(a.midpoint(b));
            runs.extend([(a, cut), (cut, b)]);
        }
    }
    out.sort_unstable();
    out
}

/// Where each person talks, in samples. `talk` is where anyone does, and `print`
/// tells whose voice a piece is.
pub fn split(sound: &[f32], talk: &[(usize, usize)], mut print: impl FnMut(&[f32]) -> Result<Option<Print>>) -> Result<Vec<Vec<(usize, usize)>>> {
    let all = pieces(sound, talk);
    let who = group(&all.iter().map(|(a, b)| print(&sound[*a..*b])).collect::<Result<Vec<_>>>()?);
    let mut out: Vec<Vec<(usize, usize)>> = vec![Vec::new(); who.iter().flatten().max().map_or(1, |m| m + 1)];
    for (i, &(from, to)) in all.iter().enumerate() {
        let apart = |j: usize| all[j].0.saturating_sub(to) + from.saturating_sub(all[j].1);
        let near = || (0..all.len()).filter(|j| who[*j].is_some() && apart(*j) < NEAR).min_by_key(|j| apart(*j)).and_then(|j| who[j]);
        let mine = &mut out[who[i].or_else(near).unwrap_or(0)];
        // One go, if nobody else came in between.
        let alone = i > 0 && mine.last().is_some_and(|l| l.1 == all[i - 1].1 && from - l.1 < RATE);
        match mine.last_mut().filter(|_| alone) {
            Some(l) => l.1 = to,
            None => mine.push((from, to)),
        }
    }
    out.retain(|p| !p.is_empty());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f32, y: f32) -> Option<Print> {
        let l = (x * x + y * y).sqrt();
        Some(vec![x / l, y / l])
    }

    #[test]
    fn the_same_voice_is_one_person() {
        let all = [p(1.0, 0.1), p(-0.2, 1.0), None, p(1.0, -0.1), p(-0.1, 1.0)];
        assert_eq!(group(&all), [Some(0), Some(1), None, Some(0), Some(1)]);
        assert!(group(&[]).is_empty());
        assert_eq!(group(&[None]), [None]);
    }

    #[test]
    fn everyone_gets_their_own_talk() {
        // Two people, by how loud they are: a word, an answer after a dip, one
        // right on top of its end, a mumble, and one much later.
        let mut s = vec![0f32; RATE * 12];
        let mut say = |from: f32, to: f32, loud: f32| (((from * RATE as f32) as usize)..((to * RATE as f32) as usize)).for_each(|i| s[i] = if i % 2 == 0 { loud } else { -loud });
        say(1.0, 2.0, 0.1);
        say(2.3, 3.5, 0.3);
        say(3.54, 5.0, 0.1);
        say(5.3, 5.5, 0.1);
        say(9.0, 10.0, 0.3);
        let print = |p: &[f32]| Ok(if p.len() < SHORT { None } else if p[p.len() / 2].abs() > 0.2 { p_(0.0) } else { p_(1.0) });
        let by = split(&s, &[(RATE / 2, RATE * 6), (RATE * 8, RATE * 11)], print).unwrap();
        let secs: Vec<Vec<(f32, f32)>> = by.iter().map(|v| v.iter().map(|(a, b)| ((*a as f32 / RATE as f32 * 10.0).round() / 10.0, (*b as f32 / RATE as f32 * 10.0).round() / 10.0)).collect()).collect();
        assert_eq!(secs, [vec![(1.0, 2.0), (3.5, 5.5)], vec![(2.3, 3.5), (9.0, 10.0)]]);
        assert!(split(&s, &[], print).unwrap().is_empty());
        // Nobody can be told apart: it's one person.
        assert_eq!(split(&s, &[(0, s.len())], |_| Ok(None)).unwrap().len(), 1);
    }

    fn p_(x: f32) -> Option<Print> {
        p(x, 1.0 - x)
    }

    #[test]
    fn a_tone_lies_in_its_band() {
        let s: Vec<f32> = (0..RATE).map(|i| if i < RATE / 2 { 0.0 } else { (2.0 * PI * 1_000.0 * i as f32 / RATE as f32).sin() * 0.3 }).collect();
        let b = bands(&s);
        assert_eq!(b.len() / BANDS, 98);
        let last = &b[97 * BANDS..];
        let most = (0..BANDS).max_by(|x, y| last[*x].total_cmp(&last[*y])).unwrap();
        // 1000 Hz is at mel 1000, of 2840 in 81 steps.
        assert!((26..=29).contains(&most), "{most}");
    }
}
