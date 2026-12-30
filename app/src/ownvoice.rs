//! The player's voice by itself, next to the recordings, for captions, and if
//! the player wants that what friends say on Discord, in a folder of its own. In a
//! recording it's one with the game, whose commentators talk all the time, and
//! with everyone on voice chat.
//!
//! <recordings_dir>/voice/<epoch ms>.voice     a minute each, from that time on.
//! <recordings_dir>/friends/<epoch ms>.voice   the same, of Discord.
//!
//! In it, one after the other: when a piece starts (epoch ms, 8 bytes), how many
//! samples it has (4 bytes), and those (16-bit, 16 kHz, one channel). Silence
//! isn't kept, which is most of a match; an empty file is a minute without a word. The files go when the footage of their
//! match goes.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::voice::{RATE, Thinner};

/// Whose voices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    Own,
    Friends,
}

const BOTH: [Whose; 2] = [Whose::Own, Whose::Friends];

impl Whose {
    fn folder(self, root: &Path) -> PathBuf {
        root.join(match self {
            Self::Own => "voice",
            Self::Friends => "friends",
        })
    }
}

const SLOT_MS: i64 = 60_000;
/// Written this much at a time.
const PIECE: usize = RATE;
/// Nothing in a piece is louder than this: silence (-54 dBFS).
const SILENT: f32 = 0.002;
/// A jump longer than this in the times of packets is a break.
const GAP_MS: i64 = 40;
/// Files newer than this may belong to a match that isn't saved yet.
const FRESH_MS: i64 = 3_600_000;

fn slot(root: &Path, whose: Whose, ms: i64) -> PathBuf {
    whose.folder(root).join(format!("{}.voice", ms.div_euclid(SLOT_MS) * SLOT_MS))
}

/// Every file there is, with when it starts.
fn slots(root: &Path, whose: Whose) -> Vec<(i64, PathBuf)> {
    let all = fs::read_dir(whose.folder(root)).into_iter().flatten().flatten().map(|e| e.path());
    all.filter(|p| p.extension().is_some_and(|e| e == "voice")).filter_map(|p| Some((p.file_stem()?.to_str()?.parse().ok()?, p))).collect()
}

/// Writes voices down as they come in.
pub struct Keeper {
    whose: Whose,
    thinner: Thinner,
    held: Vec<f32>,
    /// When `held` starts, and when the next packet should.
    held_ms: i64,
    next_ms: Option<f64>,
    failed: bool,
}

impl Keeper {
    pub fn new(whose: Whose) -> Self {
        Self { whose, thinner: Thinner::new(), held: Vec::new(), held_ms: 0, next_ms: None, failed: false }
    }

    /// Frames, at the recording's rate, from `ms` on.
    pub fn put(&mut self, root: &Path, ms: i64, frames: &[[i16; 2]]) {
        if self.next_ms.is_none_or(|n| (ms - n as i64).abs() > GAP_MS) {
            self.finish(root);
            self.held_ms = ms;
            self.next_ms = Some(ms as f64);
        }
        *self.next_ms.get_or_insert(0.0) += frames.len() as f64 * 1000.0 / crate::encoder::AUDIO_RATE as f64;
        self.thinner.put(frames, &mut self.held);
        while self.held.len() >= PIECE {
            let rest = self.held.split_off(PIECE);
            let piece = std::mem::replace(&mut self.held, rest);
            self.write(root, &piece);
            self.held_ms += (PIECE * 1000 / RATE) as i64;
        }
        // Clocks drift apart by a hair: stay with the packets'.
        if let Some(n) = self.next_ms.as_mut() {
            let off = ms as f64 + frames.len() as f64 * 1000.0 / crate::encoder::AUDIO_RATE as f64 - *n;
            if off.abs() > 10.0 {
                *n += off;
                self.held_ms += off as i64;
            }
        }
    }

    /// The microphone stopped, or nobody needs it any more.
    pub fn finish(&mut self, root: &Path) {
        let rest = std::mem::take(&mut self.held);
        self.write(root, &rest);
        self.thinner = Thinner::new();
        self.next_ms = None;
    }

    fn write(&mut self, root: &Path, sound: &[f32]) {
        if sound.is_empty() {
            return;
        }
        // Without anything in it, a file still says that nobody talked.
        let mut b = Vec::new();
        if sound.iter().any(|x| x.abs() >= SILENT) {
            b.reserve(12 + sound.len() * 2);
            b.extend(self.held_ms.to_le_bytes());
            b.extend((sound.len() as u32).to_le_bytes());
            b.extend(sound.iter().flat_map(|x| ((x * 32_767.0).round().clamp(-32_768.0, 32_767.0) as i16).to_le_bytes()));
        }
        let path = slot(root, self.whose, self.held_ms);
        let res = fs::create_dir_all(self.whose.folder(root)).and_then(|()| fs::OpenOptions::new().create(true).append(true).open(&path)).and_then(|mut f| f.write_all(&b));
        match res {
            Ok(()) => self.failed = false,
            // Once, not every second.
            Err(e) if !self.failed => {
                log::warn!("keeping the voice: {e}");
                self.failed = true;
            }
            Err(_) => {}
        }
    }
}

/// The voice between two moments, at `RATE`, with silence where nothing was
/// said. None when it wasn't kept then: no file starts within `around`.
pub fn read(root: &Path, whose: Whose, (from, to): (i64, i64), around: (i64, i64)) -> Option<Vec<f32>> {
    let all = slots(root, whose);
    all.iter().find(|(at, _)| *at + SLOT_MS > around.0 && *at < around.1)?;
    let mut out = vec![0f32; ((to - from).max(0) as usize) * RATE / 1000];
    // A piece can start at the end of the file before.
    for (_, p) in all.iter().filter(|(at, _)| *at + SLOT_MS + 2_000 > from && *at < to) {
        let bytes = fs::read(p).unwrap_or_default();
        let mut b = &bytes[..];
        // A crash can leave half a piece at the end.
        while let Some((head, rest)) = b.split_at_checked(12) {
            let at = i64::from_le_bytes(head[..8].try_into().unwrap());
            let n = u32::from_le_bytes(head[8..].try_into().unwrap()) as usize;
            let Some((pcm, rest)) = rest.split_at_checked(n.saturating_mul(2)) else { break };
            let start = (at - from) * RATE as i64 / 1000;
            for (i, s) in pcm.chunks_exact(2).enumerate() {
                let k = start + i as i64;
                if k >= 0 && (k as usize) < out.len() {
                    out[k as usize] = i16::from_le_bytes([s[0], s[1]]) as f32 / 32_768.0;
                }
            }
            b = rest;
        }
    }
    Some(out)
}

/// Bytes used.
pub fn bytes(root: &Path) -> u64 {
    BOTH.iter().flat_map(|w| slots(root, *w)).filter_map(|(_, p)| fs::metadata(p).ok()).map(|m| m.len()).sum()
}

/// Deletes what lies in one of `spans` as a whole: footage that just went.
pub fn clear(root: &Path, spans: &[(i64, i64)]) {
    for (at, p) in BOTH.iter().flat_map(|w| slots(root, *w)) {
        if covered((at, at + SLOT_MS), spans) {
            let _ = fs::remove_file(p);
        }
    }
}

/// Deletes what no footage goes with, `spans` being all of that.
pub fn prune(root: &Path, spans: &[(i64, i64)], now: i64) {
    for (at, p) in BOTH.iter().flat_map(|w| slots(root, *w)) {
        if now - at > FRESH_MS && !spans.iter().any(|(a, b)| *a < at + SLOT_MS + 1_000 && *b > at) {
            let _ = fs::remove_file(p);
        }
    }
}

/// Is all of it in the spans together, with at most a second between them?
fn covered((from, to): (i64, i64), spans: &[(i64, i64)]) -> bool {
    let mut spans = spans.to_vec();
    spans.sort_unstable();
    let mut at = from;
    for (a, b) in spans {
        if a <= at + 1_000 {
            at = at.max(b);
        }
    }
    at >= to
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoder::AUDIO_RATE;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vshub-ownvoice-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    /// 10 ms packets of a tone, or of silence.
    fn talk(k: &mut Keeper, root: &Path, from: i64, ms: i64, loud: f32) {
        let n = AUDIO_RATE as usize / 100;
        for i in 0..ms / 10 {
            let f: Vec<[i16; 2]> = (0..n).map(|j| [(((i as usize * n + j) as f32 * 0.05).sin() * loud * 32_767.0) as i16; 2]).collect();
            k.put(root, from + i * 10, &f);
        }
    }

    #[test]
    fn what_was_said_is_found_where_it_was_said() {
        let root = dir("said");
        let t0 = 1_700_000_020_000; // 20 s before a new file
        let mut k = Keeper::new(Whose::Own);
        talk(&mut k, &root, t0, 15_000, 0.0);
        talk(&mut k, &root, t0 + 15_000, 10_000, 0.3);
        talk(&mut k, &root, t0 + 25_000, 5_000, 0.0);
        k.finish(&root);
        assert_eq!(slots(&root, Whose::Own).len(), 2);
        // Silence takes no room.
        assert!(bytes(&root) < 12 * 2 * RATE as u64, "{}", bytes(&root));
        let v = read(&root, Whose::Own, (t0 + 10_000, t0 + 30_000), (t0, t0 + 30_000)).unwrap();
        assert_eq!(v.len(), 20 * RATE);
        let loud = |s: usize| v[s * RATE + RATE / 4..(s + 1) * RATE - RATE / 4].iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!([0, 3, 16, 19].iter().all(|s| loud(*s) < 0.01) && (6..14).all(|s| loud(s) > 0.25));
        // Nothing was said here, but it would have been heard; and here not.
        assert!(read(&root, Whose::Own, (t0, t0 + 5_000), (t0, t0 + 30_000)).unwrap().iter().all(|x| *x == 0.0));
        assert!(read(&root, Whose::Own, (t0 - 900_000, t0 - 800_000), (t0 - 900_000, t0 - 800_000)).is_none());
        // A match without a word was still listened to.
        talk(&mut k, &root, t0 + 3_600_000, 3_000, 0.0);
        k.finish(&root);
        let at = (t0 + 3_600_000, t0 + 3_603_000);
        assert!(read(&root, Whose::Own, at, at).unwrap().iter().all(|x| *x == 0.0));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn half_a_piece_at_the_end_is_left_out() {
        let root = dir("half");
        let mut k = Keeper::new(Whose::Own);
        talk(&mut k, &root, 60_000, 3_000, 0.3);
        k.finish(&root);
        let p = slot(&root, Whose::Own, 60_000);
        let b = fs::read(&p).unwrap();
        fs::write(&p, &b[..b.len() - 100]).unwrap();
        let v = read(&root, Whose::Own, (60_000, 64_000), (60_000, 64_000)).unwrap();
        assert!(v[RATE / 2].abs() + v[RATE / 2 + 5].abs() > 0.01);
        assert!(v[RATE * 7 / 2..].iter().all(|x| *x == 0.0));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_break_and_a_clock_that_drifts() {
        let root = dir("drift");
        let mut k = Keeper::new(Whose::Own);
        talk(&mut k, &root, 0, 2_000, 0.3);
        talk(&mut k, &root, 5_000, 1_000, 0.3);
        // Every packet comes a little later than its length says.
        let n = AUDIO_RATE as usize / 100;
        for i in 0..2_000i64 {
            k.put(&root, 20_000 + i * 10 + i / 50, &vec![[if i >= 1_500 { 9_000 } else { 0 }; 2]; n]);
        }
        k.finish(&root);
        let v = read(&root, Whose::Own, (0, 45_000), (0, 45_000)).unwrap();
        let first = |from: usize| v[from..].iter().position(|x| x.abs() > 0.1).unwrap() + from;
        assert!(v[RATE * 3..RATE * 49 / 10].iter().all(|x| *x == 0.0));
        assert!(first(RATE * 3).abs_diff(RATE * 5) < RATE / 20);
        // Said 15.03 s after the start by the packets' clock.
        assert!(first(RATE * 20).abs_diff(RATE * 35 + RATE * 30 / 1000) < RATE / 25, "{}", first(RATE * 20) as f32 / RATE as f32);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn it_goes_with_its_footage() {
        let root = dir("goes");
        fs::create_dir_all(Whose::Own.folder(&root)).unwrap();
        let minutes = [0, 1, 2, 3, 10];
        let left = |root: &Path| { let mut v: Vec<i64> = slots(root, Whose::Own).iter().map(|s| s.0 / SLOT_MS).collect(); v.sort(); v };
        for m in minutes {
            fs::write(slot(&root, Whose::Own, m * SLOT_MS), b"x").unwrap();
        }
        fs::write(Whose::Own.folder(&root).join("notes.txt"), b"mine").unwrap();
        // Two files of footage, up to the middle of the third minute.
        clear(&root, &[(90_000, 170_000), (0, 90_000)]);
        assert_eq!(left(&root), [2, 3, 10]);
        // Minutes 3 to 5 still have footage; 10 is too new to say.
        prune(&root, &[(185_000, 300_000)], 10 * SLOT_MS + 1_000);
        assert_eq!(left(&root), [2, 3, 10]);
        prune(&root, &[(185_000, 300_000)], 5 * SLOT_MS + FRESH_MS);
        assert_eq!(left(&root), [3, 10]);
        assert!(Whose::Own.folder(&root).join("notes.txt").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
