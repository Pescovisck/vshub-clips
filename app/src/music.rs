//! Music under a reel: the songs that come with the app and those in the
//! player's music folder, reading OGG files, how loud music and game are next to each other, and mixing the two. Nothing here is about
//! one game; `render` reads the files and writes the result.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::audio_mix::{MicConverter, SampleFormat};
use crate::scene::SOUND_BLOCK;

/// The music folder inside the recordings folder, and the one next to the app.
/// What's in them is what the reel offers, however it got there.
pub const FOLDER: &str = "music";

/// What the app's window can play, and Windows or `ogg` can read.
const KINDS: [&str; 6] = ["mp3", "m4a", "aac", "wav", "flac", "ogg"];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Song {
    pub path: PathBuf,
    pub name: String,
    /// What it sounds like, for the songs that come with the app.
    pub mood: Option<String>,
}

fn song(path: PathBuf) -> Song {
    Song { name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), path, mood: None }
}

fn is_music(p: &Path) -> bool {
    p.extension().is_some_and(|x| KINDS.iter().any(|k| x.eq_ignore_ascii_case(k)))
}

/// Every song in the music folder of `root`, by name.
pub fn list(root: &Path) -> Vec<Song> {
    let files = std::fs::read_dir(root.join(FOLDER)).into_iter().flatten().flatten().map(|e| e.path());
    let mut out: Vec<Song> = files.filter(|p| is_music(p) && p.is_file()).map(song).collect();
    out.sort_by_key(|s| (s.name.to_lowercase(), s.path.clone()));
    out
}

/// User-saved beat/drop markers keyed by song filename, persisted across reels.
const BEATS_FILE: &str = "beats.json";

/// Loads saved beat markers from `<root>/music/beats.json`.
pub fn load_beats(root: &Path) -> BTreeMap<String, Vec<i64>> {
    let Ok(bytes) = std::fs::read(root.join(FOLDER).join(BEATS_FILE)) else {
        return BTreeMap::new();
    };
    let Ok(raw) = serde_json::from_slice::<BTreeMap<String, Vec<i64>>>(&bytes) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (k, mut v) in raw {
        v.retain(|&t| t >= 0);
        v.sort_unstable();
        v.dedup();
        if !v.is_empty() {
            out.insert(k, v);
        }
    }
    out
}

/// Saves (or removes when empty) beat markers for `song_name` in `<root>/music/beats.json`.
pub fn save_beats(root: &Path, song_name: &str, hits_ms: &[i64]) -> Result<()> {
    let key = song_name.rsplit(['/', '\\', ':']).next().unwrap_or_default().trim();
    if key.is_empty() {
        bail!("That isn't a song.");
    }
    let mut map = load_beats(root);
    let mut clean: Vec<i64> = hits_ms.iter().copied().filter(|&t| t >= 0).collect();
    clean.sort_unstable();
    clean.dedup();
    if clean.is_empty() {
        map.remove(key);
    } else {
        map.insert(key.to_string(), clean);
    }
    let dir = root.join(FOLDER);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(BEATS_FILE);
    let data = serde_json::to_vec_pretty(&map)?;
    let tmp = dir.join(format!("{BEATS_FILE}.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, &data).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
        return Ok(());
    }
    let _ = std::fs::remove_file(&tmp);
    std::fs::write(&path, &data).context("Couldn't save beats")
}

/// Computes `bins` normalized waveform peak bars (0..=255) from 48 kHz 16-bit
/// stereo PCM using a blend of RMS and peak amplitude per bucket.
pub fn waveform_peaks(pcm: &[u8], bins: usize) -> Vec<u8> {
    if bins == 0 {
        return Vec::new();
    }
    let total_frames = pcm.len() / SOUND_BLOCK;
    if total_frames == 0 {
        return vec![0; bins];
    }
    let mut scores = Vec::with_capacity(bins);
    let mut max_score = 0.0f32;
    for b in 0..bins {
        let start = b * total_frames / bins;
        let end = ((b + 1) * total_frames / bins).max(start + 1).min(total_frames);
        let count = (end - start).max(1);
        let mut sum_sq = 0.0f64;
        let mut peak = 0.0f32;
        for f in pcm[start * SOUND_BLOCK..end * SOUND_BLOCK].chunks_exact(SOUND_BLOCK) {
            let m = 0.5 * (sample(&f[0..2]) + sample(&f[2..4]));
            sum_sq += (m * m) as f64;
            let a = m.abs();
            if a > peak {
                peak = a;
            }
        }
        let rms = (sum_sq / count as f64).sqrt() as f32;
        let score = 0.6 * rms + 0.4 * peak;
        if score > max_score {
            max_score = score;
        }
        scores.push(score);
    }
    if max_score < 1e-5 {
        return vec![0; bins];
    }
    scores.into_iter().map(|s| ((s / max_score) * 255.0).round().clamp(0.0, 255.0) as u8).collect()
}

/// The list of the songs that come with the app, in the folder with them.
const MOODS: &str = "moods.json";

#[derive(Deserialize)]
struct Mood {
    mood: String,
    songs: Vec<String>,
}

/// The songs that come with the app, in the order of their list. A file that
/// isn't on it stays out: updates don't delete what an older version brought.
pub fn built_in(root: &Path) -> Vec<Song> {
    let dir = root.join(FOLDER);
    let moods = std::fs::read(dir.join(MOODS)).map_err(anyhow::Error::from).and_then(|b| Ok(serde_json::from_slice::<Vec<Mood>>(&b)?));
    let moods = moods.unwrap_or_else(|e| {
        log::warn!("the app's own songs can't be listed: {e:#}");
        Vec::new()
    });
    let all = moods.iter().flat_map(|m| m.songs.iter().map(|s| Song { mood: Some(m.mood.clone()), ..song(dir.join(s)) }));
    all.filter(|s| is_music(&s.path) && s.path.is_file()).collect()
}

/// `path` if it's a song in the music folder, as the interface names the file.
pub fn checked(root: &Path, path: &Path) -> Result<PathBuf> {
    let dir = root.join(FOLDER);
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { bail!("That isn't a song.") };
    let same = matches!((parent.canonicalize(), dir.canonicalize()), (Ok(a), Ok(b)) if a == b);
    if !same || !is_music(path) || !path.is_file() {
        bail!("The song isn't in the music folder anymore. Pick another one.");
    }
    Ok(dir.join(name))
}

/// Puts a copy of a song in the folder, once `playable` says it's one. The
/// same song again is the one that's there already.
pub fn add(root: &Path, name: &str, bytes: &[u8], playable: impl FnOnce(&Path) -> Result<()>) -> Result<Song> {
    // Only the name: never a way to another folder.
    let name = name.rsplit(['/', '\\', ':']).next().unwrap_or_default();
    let name: String = name.chars().filter(|c| !c.is_control() && !"<>\"|?*".contains(*c)).collect();
    let name = name.trim_matches([' ', '.']);
    if !is_music(Path::new(name)) {
        bail!("That kind of file can't be used. Pick an MP3, M4A, AAC, WAV, FLAC or OGG file.");
    }
    let dir = root.join(FOLDER);
    std::fs::create_dir_all(&dir)?;
    let there = dir.join(name);
    if there.metadata().is_ok_and(|m| m.len() == bytes.len() as u64) && std::fs::read(&there).is_ok_and(|b| b == bytes) {
        return Ok(song(there));
    }
    // It keeps its extension while it's checked: Windows goes by that too.
    let tmp = std::env::temp_dir().join(format!("vshub-music-{}-{name}", std::process::id()));
    let res = std::fs::write(&tmp, bytes).context("Couldn't copy the song").and_then(|()| playable(&tmp)).and_then(|()| {
        let to = crate::export::unique_path(&dir, name);
        std::fs::copy(&tmp, &to).context("Couldn't copy the song")?;
        Ok(song(to))
    });
    let _ = std::fs::remove_file(&tmp);
    res
}

// ------------------------------------------------------------- OGG

/// OGG files keep their exact length, so a loop starts over right on the beat.
pub fn is_ogg(path: &Path) -> bool {
    path.extension().is_some_and(|x| x.eq_ignore_ascii_case("ogg"))
}

/// An OGG file from the frame `from`, up to `frames` of it, as 48 kHz 16-bit
/// stereo. Windows only reads these with an extension from its store.
pub fn ogg(path: &Path, from: usize, frames: usize, cancel: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    let file = std::io::BufReader::new(std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?);
    let mut r = lewton::inside_ogg::OggStreamReader::new(file).context("not an OGG song")?;
    let mut convert = MicConverter::new(SampleFormat::I16, r.ident_hdr.audio_channels as usize, r.ident_hdr.audio_sample_rate);
    let (mut out, mut at) = (Vec::new(), 0);
    // A second more than asked for: where the song ends is only known then.
    while out.len() < (frames + RATE) * SOUND_BLOCK {
        if cancel() {
            bail!(crate::render::CANCELLED);
        }
        let Some(packet) = r.read_dec_packet_itl().context("the OGG song is damaged")? else {
            // The last packet is filled up; the file says how much of it counts.
            if let Some(end) = r.get_last_absgp() {
                let end = (end as u128 * RATE as u128 / r.ident_hdr.audio_sample_rate.max(1) as u128) as usize;
                out.truncate(end.saturating_sub(from) * SOUND_BLOCK);
            }
            break;
        };
        let bytes: Vec<u8> = packet.iter().flat_map(|s| s.to_le_bytes()).collect();
        for f in convert.convert(&bytes) {
            if at >= from {
                out.extend(f.iter().flat_map(|s| s.to_le_bytes()));
            }
            at += 1;
        }
    }
    out.truncate(frames * SOUND_BLOCK);
    Ok(out)
}

/// One additional song in a playlist track.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SongEntry {
    pub path: PathBuf,
    #[serde(default)]
    pub from_ms: i64,
    /// Optional custom beat/drop timestamps (in ms from the start of the file).
    #[serde(default)]
    pub hits_ms: Vec<i64>,
}

/// The music a video is made with.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Track {
    pub path: PathBuf,
    /// Where in the song it starts.
    #[serde(default)]
    pub from_ms: i64,
    /// 0: only the game. 0.5: both equally loud. 1: only the music.
    pub balance: f32,
    /// Optional additional songs played in order after `path`.
    #[serde(default)]
    pub extra: Vec<SongEntry>,
    /// Optional custom beat/drop timestamps (in ms from the start of `path`).
    #[serde(default)]
    pub hits_ms: Vec<i64>,
    /// Splice the final song so its natural outro lands on the end of the video.
    #[serde(default)]
    pub match_end: bool,
    /// Align clip cuts so eliminations land on music hits (custom or auto-detected).
    #[serde(default)]
    pub sync_beats: bool,
    /// Reorder reel clips (keeping the finale last) to better match beat gaps.
    #[serde(default)]
    pub reorder_clips: bool,
}

impl Track {
    /// Every song in playback order (the primary song followed by `extra`).
    pub fn entries(&self) -> Vec<SongEntry> {
        let mut out = Vec::with_capacity(1 + self.extra.len());
        out.push(SongEntry { path: self.path.clone(), from_ms: self.from_ms, hits_ms: self.hits_ms.clone() });
        out.extend(self.extra.iter().cloned());
        out
    }
}

// ------------------------------------------------------------- loudness

/// How loud something sounds, in LUFS (ITU-R BS.1770, in steps of 0.4 s that
/// don't overlap): quiet stretches don't count, and bass counts for less.
/// Takes 48 kHz 16-bit stereo, in pieces.
#[derive(Default)]
pub struct Loudness {
    /// The last two inputs and outputs of both filters, for left and right.
    held: [[[f64; 4]; 2]; 2],
    sum: f64,
    n: usize,
    blocks: Vec<f64>,
}

const BLOCK_FRAMES: usize = 19_200;
/// b0, b1, b2, a1, a2 at 48 kHz: a lift of the highs, then a low cut.
const FILTERS: [[f64; 5]; 2] = [
    [1.53512485958697, -2.69169618940638, 1.19839281085285, -1.69065929318241, 0.73248077421585],
    [1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621],
];

fn lufs(power: f64) -> f64 {
    -0.691 + 10.0 * power.max(1e-12).log10()
}

impl Loudness {
    pub fn put(&mut self, pcm: &[u8]) {
        for f in pcm.chunks_exact(SOUND_BLOCK) {
            for (side, s) in f.chunks_exact(2).enumerate() {
                let mut x = i16::from_le_bytes([s[0], s[1]]) as f64 / 32768.0;
                for (h, [b0, b1, b2, a1, a2]) in self.held[side].iter_mut().zip(FILTERS) {
                    let y = b0 * x + b1 * h[0] + b2 * h[1] - a1 * h[2] - a2 * h[3];
                    *h = [x, h[0], y, h[2]];
                    x = y;
                }
                self.sum += x * x;
            }
            self.n += 1;
            if self.n == BLOCK_FRAMES {
                self.blocks.push(self.sum / BLOCK_FRAMES as f64);
                (self.sum, self.n) = (0.0, 0);
            }
        }
    }

    /// None for silence.
    pub fn get(&self) -> Option<f32> {
        let mean = |over: f64| {
            let v: Vec<f64> = self.blocks.iter().copied().filter(|b| lufs(*b) > over).collect();
            (!v.is_empty()).then(|| lufs(v.iter().sum::<f64>() / v.len() as f64))
        };
        mean(mean(-70.0)? - 10.0).map(|l| l as f32)
    }
}

// ------------------------------------------------------------- mixing

/// The game counts as this loud when it's silent, and never as quieter or
/// louder than the two after it: music follows the game only so far.
const GAME_UNKNOWN: f32 = -18.0;
const GAME_QUIET: f32 = -26.0;
const GAME_LOUD: f32 = -14.0;
/// Music on its own: what the video sites play things back at.
const ALONE: f32 = -14.0;
/// Quiet songs are made at most this many times louder.
const MOST: f32 = 4.0;

/// What the game's and the music's sound are multiplied by. The louder side of
/// the balance stays as loud as it is in the middle, the other one goes away.
pub fn gains(balance: f32, game: Option<f32>, music: Option<f32>) -> (f32, f32) {
    let b = if balance.is_finite() { balance.clamp(0.0, 1.0) } else { 0.5 };
    let (sin, cos) = (b * std::f32::consts::FRAC_PI_2).sin_cos();
    let side = |v: f32| if v < 1e-6 { 0.0 } else { (v * std::f32::consts::SQRT_2).min(1.0) };
    let like = game.unwrap_or(GAME_UNKNOWN).clamp(GAME_QUIET, GAME_LOUD);
    let target = like + (ALONE - like) * (b * 2.0 - 1.0).max(0.0);
    let lift = music.map_or(1.0, |m| 10f32.powf((target - m) / 20.0).min(MOST));
    (side(cos), side(sin) * lift)
}

const RATE: usize = 48_000;
/// Music comes in quickly and leaves slowly.
const FADE_IN: usize = RATE * 3 / 10;
const FADE_OUT: usize = RATE * 2;
/// Where a song starts over: just enough not to click. Less for one that
/// `is_ogg`, as those are made to loop.
pub const SEAM: usize = RATE / 100;
pub const SEAM_LOOP: usize = RATE / 1000;
/// Smooth crossfade between distinct songs in a playlist.
pub const CROSSFADE: usize = RATE * 3 / 2;
/// Anything below this (-45 dB) at either end of a song is silence. MP3 and AAC
/// put a little noise there, which would bring the beat in late.
const SILENCE: i16 = 184;

fn sample(b: &[u8]) -> f32 {
    i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0
}

fn fade(frame: &mut [u8], by: f32) {
    for s in frame.chunks_exact_mut(2) {
        let v = (sample(s) * by * 32768.0) as i16;
        s.copy_from_slice(&v.to_le_bytes());
    }
}

/// Cuts the silence off the start, and off the end if the song `ended` there.
/// Returns the number of leading silence frames removed.
pub fn trim_count(pcm: &mut Vec<u8>, ended: bool) -> usize {
    let heard = |f: &[u8]| f.chunks_exact(2).any(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() >= SILENCE as u16);
    if ended {
        let end = pcm.chunks_exact(SOUND_BLOCK).rposition(heard).map_or(0, |n| n + 1);
        pcm.truncate(end * SOUND_BLOCK);
    }
    let start = pcm.chunks_exact(SOUND_BLOCK).position(heard).unwrap_or(pcm.len() / SOUND_BLOCK);
    pcm.drain(..start * SOUND_BLOCK);
    start
}

/// Cuts the silence off the start, and off the end if the song `ended` there.
pub fn trim(pcm: &mut Vec<u8>, ended: bool) {
    let _ = trim_count(pcm, ended);
}

/// Makes `pcm` last for `frames`: `again`, the song from its start, follows as
/// often as it takes, faded over `seam` frames on both sides. Nothing in
/// `again` leaves it as it is.
pub fn lengthen(pcm: &mut Vec<u8>, again: &[u8], frames: usize, seam: usize) {
    let size = frames * SOUND_BLOCK;
    while pcm.len() < size && !again.is_empty() {
        let n = pcm.len() / SOUND_BLOCK;
        for (i, f) in pcm.chunks_exact_mut(SOUND_BLOCK).skip(n.saturating_sub(seam)).enumerate() {
            fade(f, 1.0 - (i + 1) as f32 / seam.min(n) as f32);
        }
        let from = pcm.len();
        pcm.extend_from_slice(&again[..again.len().min(size - from)]);
        for (i, f) in pcm[from..].chunks_exact_mut(SOUND_BLOCK).take(seam).enumerate() {
            fade(f, i as f32 / seam as f32);
        }
    }
    pcm.truncate(size);
}

/// Appends `next` onto `pcm` with an equal-power crossfade of up to `fade_frames`
/// (clamped to half of each buffer so short clips stay safe).
pub fn join_songs(pcm: &mut Vec<u8>, next: &[u8], fade_frames: usize) {
    if pcm.is_empty() {
        pcm.extend_from_slice(next);
        return;
    }
    if next.is_empty() {
        return;
    }
    let a_frames = pcm.len() / SOUND_BLOCK;
    let b_frames = next.len() / SOUND_BLOCK;
    let ov = fade_frames.min(a_frames / 2).min(b_frames / 2);
    if ov > 0 {
        let a_off = (a_frames - ov) * SOUND_BLOCK;
        let denom = ov.max(1) as f32;
        for i in 0..ov {
            let t = (i + 1) as f32 / (denom + 1.0);
            let ang = t * std::f32::consts::FRAC_PI_2;
            let (ca, sb) = (ang.cos(), ang.sin());
            let af = &mut pcm[a_off + i * SOUND_BLOCK..a_off + (i + 1) * SOUND_BLOCK];
            let bf = &next[i * SOUND_BLOCK..(i + 1) * SOUND_BLOCK];
            for c in 0..2 {
                let a = sample(&af[c * 2..c * 2 + 2]);
                let b = sample(&bf[c * 2..c * 2 + 2]);
                let v = (soft(a * ca + b * sb) * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
                af[c * 2..c * 2 + 2].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    pcm.extend_from_slice(&next[ov * SOUND_BLOCK..]);
}

/// Levels a decoded song buffer toward `target_lufs` so playlist tracks sit
/// at consistent volume before crossfading together.
pub fn level_to(pcm: &mut [u8], target_lufs: f32) {
    let mut l = Loudness::default();
    l.put(pcm);
    let Some(cur) = l.get() else { return };
    let gain = 10f32.powf((target_lufs - cur) / 20.0).clamp(0.25, 4.0);
    if (gain - 1.0).abs() < 0.02 {
        return;
    }
    for f in pcm.chunks_exact_mut(SOUND_BLOCK) {
        for c in 0..2 {
            let s = &mut f[c * 2..c * 2 + 2];
            let v = (soft(sample(s) * gain) * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
            s.copy_from_slice(&v.to_le_bytes());
        }
    }
}

/// Music as long as the video, ready to go under it.
pub struct Mix {
    pcm: Vec<u8>,
    /// Frames in the video.
    total: usize,
    game: f32,
    music: f32,
    fade_out_frames: usize,
}

/// Tiny anti-click fade when a song's real ending already lines up with the video.
pub const NATURAL_END_FADE: usize = RATE / 50;

impl Mix {
    pub fn new(pcm: Vec<u8>, total: usize, (game, music): (f32, f32)) -> Self {
        Self::with_ending(pcm, total, (game, music), false)
    }

    pub fn with_ending(pcm: Vec<u8>, total: usize, (game, music): (f32, f32), natural_end: bool) -> Self {
        Self { pcm, total, game, music, fade_out_frames: if natural_end { NATURAL_END_FADE } else { FADE_OUT } }
    }

    /// Mixes the music into the game's sound, which starts at frame `at` of
    /// the video.
    pub fn under(&self, sound: &mut [u8], at: usize) {
        let out = self.fade_out_frames.min(self.total / 4).max(1);
        for (n, f) in sound.chunks_exact_mut(SOUND_BLOCK).enumerate() {
            let t = at + n;
            let edge = (t as f32 / FADE_IN as f32).min(self.total.saturating_sub(t) as f32 / out as f32).min(1.0);
            let song = self.pcm.get(t * SOUND_BLOCK..(t + 1) * SOUND_BLOCK);
            for c in 0..2 {
                let s = &mut f[c * 2..c * 2 + 2];
                let m = song.map_or(0.0, |m| sample(&m[c * 2..]) * self.music * edge);
                let v = (soft(sample(s) * self.game + m) * 32767.0).round() as i16;
                s.copy_from_slice(&v.to_le_bytes());
            }
        }
    }
}

/// Hop size for beat/energy envelope analysis: 20 ms at 48 kHz.
const HOP: usize = RATE / 50;

#[cfg(test)]
fn hop_rms(pcm: &[u8], start_frame: usize, num_frames: usize) -> f32 {
    if num_frames == 0 {
        return 0.0;
    }
    let mut sum = 0.0f64;
    let end = (start_frame + num_frames).min(pcm.len() / SOUND_BLOCK);
    let actual = end.saturating_sub(start_frame);
    if actual == 0 {
        return 0.0;
    }
    for f in pcm[start_frame * SOUND_BLOCK..end * SOUND_BLOCK].chunks_exact(SOUND_BLOCK) {
        let l = sample(&f[0..2]) as f64;
        let r = sample(&f[2..4]) as f64;
        let m = 0.5 * (l + r);
        sum += m * m;
    }
    (sum / actual as f64).sqrt() as f32
}

/// Splices the middle out of `pcm` so the song's real outro lands cleanly on
/// `target_frames` instead of cutting mid-track with a fade-out. Scores a
/// 12%–38% outro sweep using 4-band log-compressed spectral similarity,
/// beat-onset alignment, and a vocal-gap penalty; returns `false` if no
/// clean splice exists so the caller can fall back to a smooth fade-out.
pub fn fit_ending(pcm: &mut Vec<u8>, target_frames: usize) -> bool {
    let total_frames = pcm.len() / SOUND_BLOCK;
    if target_frames < RATE * 10 {
        return false;
    }
    let min_tail = (target_frames * 12 / 100).max(RATE * 5);
    let max_tail = (target_frames * 38 / 100).min(RATE * 28).min(total_frames / 2);
    if min_tail >= max_tail {
        return false;
    }
    let head_min = target_frames.saturating_sub(max_tail).max(RATE * 4);
    let cf = (RATE * 3 / 4).min(head_min / 3).min(min_tail / 3).max(SEAM);
    if total_frames <= target_frames + cf + RATE {
        return false;
    }

    let num_hops = total_frames / HOP;
    let cf_hops = (cf / HOP).max(1);
    if num_hops <= cf_hops + 2 {
        return false;
    }

    // 3 one-pole low-pass filters at ~180 Hz, ~800 Hz, ~3200 Hz (48 kHz SR).
    let alpha0 = 1.0 - (-std::f32::consts::TAU * 180.0 / RATE as f32).exp();
    let alpha1 = 1.0 - (-std::f32::consts::TAU * 800.0 / RATE as f32).exp();
    let alpha2 = 1.0 - (-std::f32::consts::TAU * 3200.0 / RATE as f32).exp();
    let (mut lp0, mut lp1, mut lp2) = (0.0f32, 0.0f32, 0.0f32);
    let mut bands = Vec::with_capacity(num_hops);
    let mut full_log = Vec::with_capacity(num_hops);

    for h in 0..num_hops {
        let off = h * HOP * SOUND_BLOCK;
        let (mut s0, mut s1, mut s2, mut s3, mut sf) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for f in pcm[off..off + HOP * SOUND_BLOCK].chunks_exact(SOUND_BLOCK) {
            let m = 0.5 * (sample(&f[0..2]) + sample(&f[2..4]));
            lp0 += alpha0 * (m - lp0);
            lp1 += alpha1 * (m - lp1);
            lp2 += alpha2 * (m - lp2);
            let b0 = lp0;
            let b1 = lp1 - lp0;
            let b2 = lp2 - lp1;
            let b3 = m - lp2;
            s0 += (b0 * b0) as f64;
            s1 += (b1 * b1) as f64;
            s2 += (b2 * b2) as f64;
            s3 += (b3 * b3) as f64;
            sf += (m * m) as f64;
        }
        let inv = 1.0 / HOP as f64;
        let log_rms = |s: f64| (1.0 + 25.0 * (s * inv).sqrt() as f32).ln();
        bands.push([log_rms(s0), log_rms(s1), log_rms(s2), log_rms(s3)]);
        full_log.push(log_rms(sf));
    }

    let mut nov = vec![0.0f32; num_hops];
    let mut nov_sum = 0.0f32;
    for i in 1..num_hops {
        let d = (full_log[i] - full_log[i - 1]).max(0.0);
        nov[i] = d;
        nov_sum += d;
    }
    let nov_mean = nov_sum / num_hops as f32;
    let nov_var = nov.iter().map(|&x| (x - nov_mean) * (x - nov_mean)).sum::<f32>() / num_hops as f32;
    let onset_thresh = (nov_mean + 0.8 * nov_var.sqrt()).max(0.08);

    let min_edge = (RATE * 4).max(cf);
    let mid_a = cf_hops / 3;
    let mid_b = (cf_hops * 2 / 3).max(mid_a + 1);
    let mid_n = (mid_b - mid_a) as f32;
    let inv_hops = 1.0 / cf_hops as f32;

    let score_tail = |tail_frames: usize| -> Option<(f32, f32, usize, usize)> {
        let ti = total_frames.checked_sub(tail_frames)?;
        let hi = (target_frames + cf).checked_sub(tail_frames)?;
        if hi < min_edge || ti <= hi || hi < cf {
            return None;
        }
        let ha_hop = (hi - cf) / HOP;
        let tb_hop = ti / HOP;
        if ha_hop + cf_hops > num_hops || tb_hop + cf_hops > num_hops {
            return None;
        }
        let (mut spec_err, mut nov_err, mut lock_bonus, mut vocal_mid) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for k in 0..cf_hops {
            let ba = bands[ha_hop + k];
            let bb = bands[tb_hop + k];
            spec_err += 1.3 * (ba[0] - bb[0]).abs()
                + 1.2 * (ba[1] - bb[1]).abs()
                + 1.1 * (ba[2] - bb[2]).abs()
                + 0.7 * (ba[3] - bb[3]).abs();
            let na = nov[ha_hop + k];
            let nb = nov[tb_hop + k];
            nov_err += (na - nb).abs();
            if na > onset_thresh && nb > onset_thresh {
                lock_bonus += 2.0 * na.min(nb);
            }
            if k >= mid_a && k < mid_b {
                vocal_mid += 0.5 * (ba[2] + bb[2]);
            }
        }
        let norm_spec = spec_err * inv_hops;
        let score = norm_spec + 0.6 * (nov_err * inv_hops) - (lock_bonus * inv_hops) + 0.15 * (vocal_mid / mid_n);
        Some((score, norm_spec, hi, ti))
    };

    let mut best: Option<(f32, f32, usize, usize, usize)> = None;
    let coarse_step = (2 * HOP).max(1);
    let mut tf = min_tail;
    while tf <= max_tail {
        if let Some((sc, ns, h, t)) = score_tail(tf) {
            if best.is_none_or(|b| sc < b.0) {
                best = Some((sc, ns, h, t, tf));
            }
        }
        tf += coarse_step;
    }

    if let Some((_, _, _, _, center_tf)) = best {
        let fine_lo = center_tf.saturating_sub(4 * HOP).max(min_tail);
        let fine_hi = (center_tf + 4 * HOP).min(max_tail);
        let mut ftf = fine_lo;
        while ftf <= fine_hi {
            if let Some((sc, ns, h, t)) = score_tail(ftf) {
                if best.is_none_or(|b| sc < b.0) {
                    best = Some((sc, ns, h, t, ftf));
                }
            }
            ftf += HOP;
        }
    }

    let Some((_, best_norm_spec, best_head, best_tail, _)) = best else {
        return false;
    };
    if !best_norm_spec.is_finite() || best_norm_spec > 1.35 {
        return false;
    }

    let mut out = pcm[..best_head * SOUND_BLOCK].to_vec();
    join_songs(&mut out, &pcm[best_tail * SOUND_BLOCK..], cf);
    out.truncate(target_frames * SOUND_BLOCK);
    if out.len() != target_frames * SOUND_BLOCK {
        return false;
    }
    *pcm = out;
    true
}

/// Hop size for beat-tracking / tempo analysis: 10 ms at 48 kHz (100 Hz envelope).
const BEAT_HOP: usize = RATE / 100;

/// Tempo-tracked beat grid extracted from decoded 48 kHz stereo PCM.
#[derive(Debug, Clone, PartialEq)]
pub struct BeatGrid {
    /// Estimated tempo in BPM (`None` when no steady rhythmic pulse is detected).
    pub bpm: Option<f32>,
    /// Detected beat (quarter-note) timestamps in ms, locked to drum transients.
    pub beats_ms: Vec<i64>,
    /// Best 4-beat phase index (`0..4`) corresponding to Beat 1 (downbeats).
    pub downbeat_phase: usize,
}

fn onset_envelopes(pcm: &[u8]) -> (Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>, f32) {
    let num_hops = (pcm.len() / SOUND_BLOCK) / BEAT_HOP;
    if num_hops < 8 {
        return (Vec::new(), Vec::new(), Vec::new(), Vec::new(), 0.0);
    }
    let alpha_lo = 1.0 - (-std::f32::consts::TAU * 130.0 / RATE as f32).exp();
    let alpha_mid = 1.0 - (-std::f32::consts::TAU * 500.0 / RATE as f32).exp();
    let alpha_hi = 1.0 - (-std::f32::consts::TAU * 2_800.0 / RATE as f32).exp();
    let (mut lp_a, mut lp_b, mut lp_mid, mut lp_hi) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);

    let mut e_kick = Vec::with_capacity(num_hops);
    let mut e_mid = Vec::with_capacity(num_hops);
    let mut e_hi = Vec::with_capacity(num_hops);
    let mut full_rms = Vec::with_capacity(num_hops);
    let mut peak_rms = 0.0f32;
    let inv = 1.0 / BEAT_HOP as f64;

    for h in 0..num_hops {
        let off = h * BEAT_HOP * SOUND_BLOCK;
        let (mut sk, mut sm, mut sh, mut sf) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for f in pcm[off..off + BEAT_HOP * SOUND_BLOCK].chunks_exact(SOUND_BLOCK) {
            let m = 0.5 * (sample(&f[0..2]) + sample(&f[2..4]));
            lp_a += alpha_lo * (m - lp_a);
            lp_b += alpha_lo * (lp_a - lp_b);
            lp_mid += alpha_mid * (m - lp_mid);
            lp_hi += alpha_hi * (m - lp_hi);
            let k = lp_b;
            let md = lp_mid - lp_b;
            let hi = m - lp_hi;
            sk += (k * k) as f64;
            sm += (md * md) as f64;
            sh += (hi * hi) as f64;
            sf += (m * m) as f64;
        }
        let rk = (sk * inv).sqrt() as f32;
        let rm = (sm * inv).sqrt() as f32;
        let rh = (sh * inv).sqrt() as f32;
        let rf = (sf * inv).sqrt() as f32;
        if rf > peak_rms {
            peak_rms = rf;
        }
        e_kick.push((1.0 + 35.0 * rk).ln());
        e_mid.push((1.0 + 35.0 * rm).ln());
        e_hi.push((1.0 + 35.0 * rh).ln());
        full_rms.push(rf);
    }

    let mut raw_nov = vec![0.0f32; num_hops];
    let mut kick_nov = vec![0.0f32; num_hops];
    for i in 1..num_hops {
        let mut fk = (e_kick[i] - e_kick[i - 1]).max(0.0);
        if i >= 2 {
            fk = fk.max((e_kick[i] - e_kick[i - 2]).max(0.0) * 0.85);
        }
        let fm = (e_mid[i] - e_mid[i - 1]).max(0.0);
        let fh = (e_hi[i] - e_hi[i - 1]).max(0.0);
        kick_nov[i] = fk;
        raw_nov[i] = 2.4 * fk + 0.8 * fm + 0.5 * fh;
    }

    let mut nov = vec![0.0f32; num_hops];
    let win = 25usize; // ±250 ms local mean subtraction
    let mut sq_sum = 0.0f64;
    for i in 0..num_hops {
        let a = i.saturating_sub(win);
        let b = (i + win + 1).min(num_hops);
        let mean = raw_nov[a..b].iter().sum::<f32>() / (b - a) as f32;
        let v = (raw_nov[i] - mean).max(0.0);
        nov[i] = v;
        sq_sum += (v * v) as f64;
    }
    let rms = (sq_sum / num_hops as f64).sqrt() as f32;
    if rms > 1e-5 {
        for v in &mut nov {
            *v /= rms;
        }
    }
    (nov, raw_nov, kick_nov, full_rms, peak_rms)
}

/// Estimates song tempo (BPM) and tracks quarter-note beats locked to drum
/// transients using kick-weighted autocorrelation + Ellis DP beat tracking.
pub fn detect_beats(pcm: &[u8]) -> BeatGrid {
    let empty = BeatGrid { bpm: None, beats_ms: Vec::new(), downbeat_phase: 0 };
    let (nov, raw_nov, kick_nov, full_rms, peak_rms) = onset_envelopes(pcm);
    let num_hops = nov.len();
    if num_hops < 600 || peak_rms < 1e-4 {
        return empty;
    }

    let min_lag = 32usize; // 187.5 BPM
    let max_lag = 105usize; // 57.1 BPM
    let max_ac_lag = (max_lag * 3).min(num_hops - 1);
    let mut ac = vec![0.0f64; max_ac_lag + 1];
    for lag in 1..=max_ac_lag {
        let count = num_hops - lag;
        let mut s = 0.0f64;
        for i in 0..count {
            s += (nov[i] as f64) * (nov[i + lag] as f64);
        }
        ac[lag] = s / count as f64;
    }
    let ac_at = |lag: usize| if lag <= max_ac_lag { ac[lag].max(0.0) } else { 0.0 };

    let mean_ac: f64 = ac[min_lag..=max_lag].iter().sum::<f64>() / (max_lag - min_lag + 1) as f64;
    let center = 6000.0 / 118.0f64;
    let sigma = 0.72f64;

    let mut best_lag = min_lag;
    let mut best_score = f64::NEG_INFINITY;
    for lag in min_lag..=max_lag {
        let oct = (lag as f64 / center).log2();
        let prior = (-0.5 * (oct / sigma).powi(2)).exp();
        // Multiplicative comb avoids picking an empty sub-harmonic/double-time lag.
        let score = ac[lag].max(0.0) * (1.0 + 0.50 * ac_at(lag * 2) + 0.25 * ac_at(lag * 3) + 0.15 * ac_at(lag / 2)) * prior;
        if score > best_score {
            best_score = score;
            best_lag = lag;
        }
    }

    if ac[best_lag] <= mean_ac * 1.45 || ac[best_lag] <= 0.08 {
        return empty;
    }

    // Parabolic interpolation around best_lag for sub-10 ms BPM accuracy.
    let mut period = best_lag as f64;
    if best_lag > min_lag && best_lag < max_lag {
        let (y0, y1, y2) = (ac[best_lag - 1], ac[best_lag], ac[best_lag + 1]);
        let denom = y0 - 2.0 * y1 + y2;
        if denom.abs() > 1e-9 {
            let shift = (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5);
            period += shift;
        }
    }
    let bpm = (6000.0 / period) as f32;

    // Lightly smooth onset envelope before Ellis DP.
    let mut o_s = vec![0.0f64; num_hops];
    for i in 0..num_hops {
        let a = if i > 0 { nov[i - 1] } else { nov[i] } as f64;
        let b = nov[i] as f64;
        let c = if i + 1 < num_hops { nov[i + 1] } else { nov[i] } as f64;
        o_s[i] = 0.25 * a + 0.5 * b + 0.25 * c;
    }

    let lo = (period * 0.5).round().max(1.0) as usize;
    let hi = (period * 2.0).round().max((lo + 1) as f64) as usize;
    let tightness = 80.0f64;

    let mut cum = vec![0.0f64; num_hops];
    let mut back = vec![usize::MAX; num_hops];
    let mut pen = vec![0.0f64; hi + 1];
    for tau in lo..=hi {
        pen[tau] = -tightness * (tau as f64 / period).ln().powi(2);
    }

    for t in 0..num_hops {
        let mut best_prev = 0.0f64;
        let mut best_p = usize::MAX;
        if t >= lo {
            let max_tau = hi.min(t);
            let mut best_v = f64::NEG_INFINITY;
            for tau in lo..=max_tau {
                let p = t - tau;
                let v = cum[p] + pen[tau];
                if v > best_v {
                    best_v = v;
                    best_p = p;
                }
            }
            if best_v > 0.0 {
                best_prev = best_v;
            } else {
                best_p = usize::MAX;
            }
        }
        cum[t] = o_s[t] + best_prev;
        back[t] = best_p;
    }

    let silence_floor = peak_rms * 0.10;
    let Some(last_active) = full_rms.iter().rposition(|&r| r >= silence_floor) else {
        return empty;
    };
    let end_lo = last_active.saturating_sub(hi);
    let mut cur = end_lo;
    for t in (end_lo + 1)..=last_active {
        if cum[t] > cum[cur] {
            cur = t;
        }
    }

    let mut beats = Vec::new();
    while cur != usize::MAX {
        beats.push(cur);
        cur = back[cur];
    }
    beats.reverse();

    // Snap each tracked beat to the sharpest nearby drum transient (±30 ms).
    let mut prev_hop: Option<usize> = None;
    for b in &mut beats {
        let r0 = b.saturating_sub(3).max(prev_hop.map_or(0, |p| p + 1));
        let r1 = (*b + 3).min(num_hops - 1);
        if r0 <= r1 {
            let mut best_j = r0;
            let mut best_e = raw_nov[r0] + 0.6 * kick_nov[r0];
            for j in (r0 + 1)..=r1 {
                let e = raw_nov[j] + 0.6 * kick_nov[j];
                if e > best_e {
                    best_e = e;
                    best_j = j;
                }
            }
            *b = best_j;
        }
        prev_hop = Some(*b);
    }

    // Drop beats sitting in silent intros/outros.
    beats.retain(|&b| {
        let a = b.saturating_sub(5);
        let z = (b + 6).min(num_hops);
        full_rms[a..z].iter().any(|&r| r >= silence_floor)
    });
    if beats.is_empty() {
        return empty;
    }

    // Lock Beat 1 (downbeat phase 0..4) to the strongest average kick accent.
    let mut downbeat_phase = 0usize;
    let mut best_phase_score = f32::NEG_INFINITY;
    if beats.len() >= 4 {
        for phase in 0..4 {
            let (mut sum, mut n) = (0.0f32, 0usize);
            for &b in beats.iter().skip(phase).step_by(4) {
                sum += kick_nov[b] + 0.5 * raw_nov[b];
                n += 1;
            }
            if n > 0 {
                let avg = sum / n as f32;
                if avg > best_phase_score {
                    best_phase_score = avg;
                    downbeat_phase = phase;
                }
            }
        }
    }

    BeatGrid { bpm: Some(bpm), beats_ms: beats.into_iter().map(|b| (b as i64) * 10).collect(), downbeat_phase }
}

/// Selects musically spaced timestamps from a `BeatGrid` (every 1, 2, 4, or 8 beats)
/// anchored to `grid.downbeat_phase`.
pub fn select_beats(grid: &BeatGrid, min_gap_ms: i64) -> Vec<i64> {
    if let Some(bpm) = grid.bpm.filter(|&b| b > 0.0 && grid.beats_ms.len() >= 4) {
        let beat_ms = 60_000.0 / bpm;
        let stride = if min_gap_ms <= 0 {
            1usize
        } else {
            [1usize, 2, 4, 8].into_iter().find(|&s| (s as f32) * beat_ms >= (min_gap_ms as f32) * 0.72).unwrap_or(8)
        };
        let start = grid.downbeat_phase % stride;
        return grid.beats_ms.iter().skip(start).step_by(stride).copied().collect();
    }
    grid.beats_ms.clone()
}

/// Detects punchy beat / drop onset timestamps (in ms) from decoded 48 kHz
/// stereo PCM: uses tempo-locked DP beat tracking when a steady rhythm exists,
/// and falls back to kick-weighted onset peaks for sparse/non-rhythmic tracks.
pub fn detect_hits(pcm: &[u8], min_gap_ms: i64) -> Vec<i64> {
    let grid = detect_beats(pcm);
    if grid.bpm.is_some() && !grid.beats_ms.is_empty() {
        return select_beats(&grid, min_gap_ms);
    }

    let (_, raw_nov, _, full_rms, peak_rms) = onset_envelopes(pcm);
    let num_hops = raw_nov.len();
    if num_hops < 8 || peak_rms < 1e-4 {
        return Vec::new();
    }
    let win = 200usize; // ±2.0 s at 10 ms hop
    let floor = peak_rms * 0.12;
    let mut cands: Vec<(f32, i64)> = Vec::new();
    for i in 4..num_hops.saturating_sub(4) {
        let v = raw_nov[i];
        if v <= 0.0 || full_rms[i] < floor {
            continue;
        }
        if raw_nov[i - 4..i].iter().any(|&x| x > v) || raw_nov[i + 1..=i + 4].iter().any(|&x| x > v) {
            continue;
        }
        let a = i.saturating_sub(win);
        let b = (i + win + 1).min(num_hops);
        let n = (b - a) as f32;
        let mean = raw_nov[a..b].iter().sum::<f32>() / n;
        let var = raw_nov[a..b].iter().map(|&x| (x - mean) * (x - mean)).sum::<f32>() / n;
        if v > mean + 1.25 * var.sqrt() {
            cands.push((v, (i as i64) * 10));
        }
    }
    cands.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut chosen: Vec<i64> = Vec::new();
    for (_, t) in cands {
        if chosen.iter().all(|&c| (c - t).abs() >= min_gap_ms) {
            chosen.push(t);
        }
    }
    chosen.sort_unstable();
    chosen
}

/// Bends the loudest peaks instead of cutting them off.
fn soft(v: f32) -> f32 {
    const KNEE: f32 = 0.8;
    if v.abs() <= KNEE { v } else { v.signum() * (KNEE + (1.0 - KNEE) * ((v.abs() - KNEE) / (1.0 - KNEE)).tanh()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("vshub-music-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn pcm(v: i16, n: usize) -> Vec<u8> {
        v.to_le_bytes().repeat(n * 2)
    }

    fn tone(hz: f64, level: f64, secs: usize) -> Vec<u8> {
        (0..secs * RATE).flat_map(|n| { let v = ((n as f64 * hz * std::f64::consts::TAU / RATE as f64).sin() * level * 32767.0) as i16; v.to_le_bytes().repeat(2) }).collect()
    }

    fn at(b: &[u8], n: usize) -> i16 {
        i16::from_le_bytes([b[n * 4], b[n * 4 + 1]])
    }

    #[test]
    fn only_listed_songs_come_with_the_app() {
        let root = folder("moods");
        assert!(built_in(&root).is_empty());
        std::fs::create_dir_all(root.join(FOLDER)).unwrap();
        for f in ["A.ogg", "B.ogg", "old.ogg"] {
            std::fs::write(root.join(FOLDER).join(f), b"x").unwrap();
        }
        std::fs::write(root.join(FOLDER).join(MOODS), r#"[{"mood": "Calm", "songs": ["B.ogg", "gone.ogg"]}, {"mood": "Fast", "songs": ["A.ogg"]}]"#).unwrap();
        let all: Vec<_> = built_in(&root).into_iter().map(|s| (s.name, s.mood.unwrap())).collect();
        assert_eq!(all, [("B".into(), "Calm".into()), ("A".to_string(), "Fast".to_string())]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every song in the repo is on the list once, with its source written down.
    #[test]
    fn the_songs_in_the_app_are_listed_with_their_source() {
        let app = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut listed: Vec<_> = built_in(app).into_iter().map(|s| s.path).collect();
        let mut there: Vec<_> = list(app).into_iter().map(|s| s.path).collect();
        listed.sort();
        there.sort();
        assert_eq!(listed, there);
        let moods: Vec<Mood> = serde_json::from_slice(&std::fs::read(app.join(FOLDER).join(MOODS)).unwrap()).unwrap();
        assert_eq!(moods.iter().map(|m| m.songs.len()).sum::<usize>(), there.len(), "a song on the list has no file");
        let readme = std::fs::read_to_string(app.join(FOLDER).join("README.md")).unwrap();
        for p in there {
            let f = p.file_name().unwrap().to_string_lossy().into_owned();
            assert!(readme.contains(&format!("| {f} |")), "{f} has no source in the README");
        }
    }

    #[test]
    fn songs_are_copied_into_the_folder() {
        let root = folder("add");
        assert!(list(&root).is_empty());
        let ok = |_: &Path| Ok(());
        let s = add(&root, r"C:\Songs\..\My song.MP3", b"abc", ok).unwrap();
        assert_eq!((s.name.as_str(), s.path.parent()), ("My song", Some(root.join(FOLDER).as_path())));
        assert_eq!(add(&root, "My song.MP3", b"abc", ok).unwrap(), s, "the same song isn't copied twice");
        assert_ne!(add(&root, "My song.MP3", b"abd", ok).unwrap().path, s.path, "another one doesn't replace it");
        assert!(add(&root, "a.exe", b"x", ok).is_err());
        assert!(add(&root, ".mp3", b"x", ok).is_err());
        assert!(add(&root, "broken.mp3", b"x", |_| bail!("no")).is_err());
        std::fs::write(root.join(FOLDER).join("notes.txt"), b"x").unwrap();
        assert_eq!(list(&root).len(), 2);
        // Only songs in the folder can be used.
        assert_eq!(checked(&root, &s.path).unwrap(), s.path);
        assert!(checked(&root, &root.join(FOLDER).join("notes.txt")).is_err());
        assert!(checked(&root, &root.join(FOLDER).join("gone.mp3")).is_err());
        std::fs::write(root.join("out.mp3"), b"x").unwrap();
        assert!(checked(&root, &root.join("out.mp3")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn loudness_is_measured_as_the_standard_says() {
        // The standard's own check: 997 Hz at full scale on one side is -3.01.
        let mut l = Loudness::default();
        let both = tone(997.0, 1.0, 4);
        let left: Vec<u8> = both.chunks_exact(4).flat_map(|f| [f[0], f[1], 0, 0]).collect();
        l.put(&left);
        assert!((l.get().unwrap() + 3.01).abs() < 0.1, "{:?}", l.get());
        // Silence around it doesn't count, nor does it matter how it comes in.
        let mut l = Loudness::default();
        l.put(&pcm(0, RATE * 4));
        both.chunks(4_000).for_each(|c| l.put(c));
        l.put(&pcm(0, RATE * 4));
        assert!(l.get().unwrap().abs() < 0.2, "{:?}", l.get());
        let mut l = Loudness::default();
        l.put(&pcm(0, RATE * 4));
        assert_eq!(l.get(), None);
    }

    #[test]
    fn the_balance_goes_from_only_game_to_only_music() {
        let db = |g: f32| 20.0 * g.log10();
        assert_eq!(gains(0.0, Some(-20.0), Some(-8.0)), (1.0, 0.0));
        // In the middle the game is left alone and the music matches it.
        let (g, m) = gains(0.5, Some(-20.0), Some(-8.0));
        assert!((g - 1.0).abs() < 1e-3 && (db(m) + 12.0).abs() < 0.1, "{g} {m}");
        let (g, m) = gains(1.0, Some(-20.0), Some(-8.0));
        assert!(g == 0.0 && (db(m) + 6.0).abs() < 0.1, "{g} {m}");
        // More towards one side never makes the other louder.
        let all: Vec<_> = (0..=20).map(|i| gains(i as f32 / 20.0, Some(-24.0), Some(-10.0))).collect();
        assert!(all.windows(2).all(|w| w[1].0 <= w[0].0 && w[1].1 >= w[0].1), "{all:?}");
        // A nearly silent song isn't blown up, a silent game doesn't matter.
        assert!((gains(0.5, None, Some(-60.0)).1 - MOST).abs() < 1e-3);
        assert!(gains(0.5, Some(-60.0), Some(-26.0)).1 > 0.99);
    }

    #[test]
    fn short_songs_start_over() {
        let mut s = [pcm(40, 500), pcm(9_000, 2_000), pcm(5, 700)].concat();
        trim(&mut s, true);
        assert_eq!(s.len() / 4, 2_000);
        let again = s.clone();
        // Chosen to start near the end.
        let mut s = again[1_500 * 4..].to_vec();
        lengthen(&mut s, &again, 6_000, SEAM);
        assert_eq!(s.len() / 4, 6_000);
        assert_eq!((at(&s, 0), at(&s, 499), at(&s, 500), at(&s, 1_500)), (9_000, 0, 0, 9_000));
        assert_eq!((at(&s, 2_499), at(&s, 2_500), at(&s, 3_500)), (0, 0, 9_000));
        // Longer than needed: just the part that is.
        let mut s = again.clone();
        lengthen(&mut s, &[], 100, SEAM);
        assert_eq!(s, pcm(9_000, 100));
        let mut quiet = pcm(3, 100);
        trim(&mut quiet, false);
        assert!(quiet.is_empty());
    }

    #[test]
    fn music_goes_under_the_game_and_fades_at_the_ends() {
        let total = RATE * 20;
        let mix = Mix::new(pcm(8_000, total), total, (1.0, 0.5));
        let mut whole = pcm(1_000, total);
        mix.under(&mut whole, 0);
        assert!(at(&whole, 0).abs_diff(1_000) <= 1);
        assert!(at(&whole, RATE * 10).abs_diff(5_000) <= 1);
        assert!(at(&whole, total - RATE).abs_diff(3_000) <= 2);
        assert!(at(&whole, total - 1).abs_diff(1_000) <= 1);
        // The same in pieces, as it is written.
        let mut pieces = Vec::new();
        for n in 0..20 {
            let mut p = pcm(1_000, RATE);
            mix.under(&mut p, n * RATE);
            pieces.extend(p);
        }
        assert!(whole == pieces);
        // Too loud together: bent, never wrapped around.
        let mix = Mix::new(pcm(32_000, total), total, (1.0, 1.0));
        let mut loud = pcm(32_000, RATE);
        mix.under(&mut loud, RATE * 5);
        assert!(at(&loud, 0) > 32_000);
    }

    /// A second at 44.1 kHz, in mono: a tone, made with ffmpeg.
    #[test]
    fn ogg_songs_keep_their_length() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests-media/tone.ogg");
        let whole = ogg(&path, 0, RATE * 10, &|| false).unwrap();
        assert!((whole.len() / 4).abs_diff(RATE) <= 2, "{}", whole.len() / 4);
        let loud = whole.chunks_exact(4).map(|f| sample(f).abs()).fold(0.0, f32::max);
        assert!((0.4..0.6).contains(&loud), "{loud}");
        // The same from the middle, and no more than asked for.
        assert_eq!(ogg(&path, 24_000, 1_000, &|| false).unwrap(), whole[24_000 * 4..25_000 * 4]);
        assert!(ogg(&path, RATE * 5, 1_000, &|| false).unwrap().is_empty());
        assert!(ogg(&path, 0, 1_000, &|| true).is_err());
        assert!(ogg(Path::new(file!()), 0, 1_000, &|| false).is_err());
    }

    #[test]
    fn track_entries_supports_single_and_playlist_json() {
        let one: Track = serde_json::from_str(r#"{"path":"a.mp3","from_ms":500,"balance":0.4}"#).unwrap();
        assert_eq!(one.entries(), vec![SongEntry { path: PathBuf::from("a.mp3"), from_ms: 500, hits_ms: Vec::new() }]);
        assert!(!one.match_end && !one.sync_beats && !one.reorder_clips);
        let many: Track = serde_json::from_str(r#"{"path":"a.mp3","balance":0.5,"match_end":true,"sync_beats":true,"reorder_clips":true,"hits_ms":[1000,4500],"extra":[{"path":"b.ogg","from_ms":1200,"hits_ms":[3000]},{"path":"c.wav"}]}"#).unwrap();
        assert!(many.match_end && many.sync_beats && many.reorder_clips);
        assert_eq!(
            many.entries(),
            vec![
                SongEntry { path: PathBuf::from("a.mp3"), from_ms: 0, hits_ms: vec![1000, 4500] },
                SongEntry { path: PathBuf::from("b.ogg"), from_ms: 1200, hits_ms: vec![3000] },
                SongEntry { path: PathBuf::from("c.wav"), from_ms: 0, hits_ms: Vec::new() },
            ]
        );
    }

    #[test]
    fn fit_ending_matches_exact_target_length_and_preserves_outro() {
        // 30 s song with distinct outro marker amplitude at the end.
        let mut s = tone(220.0, 0.3, 25);
        s.extend(tone(440.0, 0.5, 5));
        assert!(fit_ending(&mut s, RATE * 18));
        assert_eq!(s.len() / SOUND_BLOCK, RATE * 18);
        // The last second came from the louder 440 Hz outro.
        assert!(hop_rms(&s, RATE * 17, RATE) > hop_rms(&s, RATE * 2, RATE) * 1.2);
    }

    #[test]
    fn fit_ending_returns_false_for_short_targets() {
        let mut short_target = tone(220.0, 0.3, 20);
        assert!(!fit_ending(&mut short_target, RATE * 8));
        let mut already_short = tone(220.0, 0.3, 12);
        assert!(!fit_ending(&mut already_short, RATE * 12));
    }

    #[test]
    fn fit_ending_rejects_jarring_spectral_mismatch() {
        // 20 s of sub-bass (90 Hz) followed by 10 s of bright 6 kHz tone.
        let mut s = tone(90.0, 0.5, 20);
        s.extend(tone(6_000.0, 0.5, 10));
        assert!(!fit_ending(&mut s, RATE * 18));
    }

    #[test]
    fn fit_ending_locks_onto_matching_beat_phase() {
        // 30 s bed with steady periodic 1.0 s kick impacts.
        let mut s = tone(180.0, 0.12, 30);
        for sec in 0..30usize {
            let start = sec * RATE * SOUND_BLOCK;
            for i in 0..(RATE / 10) {
                let env = 1.0 - i as f64 / (RATE / 10) as f64;
                let v = (((i as f64 * 90.0 * std::f64::consts::TAU / RATE as f64).sin()) * 0.75 * env * 32767.0) as i16;
                let p = start + i * SOUND_BLOCK;
                let cur = sample(&s[p..p + 2]);
                let mixed = (soft(cur + v as f32 / 32768.0) * 32767.0) as i16;
                let b = mixed.to_le_bytes();
                s[p..p + 2].copy_from_slice(&b);
                s[p + 2..p + 4].copy_from_slice(&b);
            }
        }
        assert!(fit_ending(&mut s, RATE * 18));
        assert_eq!(s.len() / SOUND_BLOCK, RATE * 18);
        let hits = detect_hits(&s, 600);
        assert!(hits.len() >= 10, "expected steady hits after splice, got {hits:?}");
        for &h in &hits {
            let phase = h.rem_euclid(1_000);
            let err = phase.min(1_000 - phase);
            assert!(err <= 60, "beat phase drifted at {h} ms (err {err} ms), all: {hits:?}");
        }
    }

    #[test]
    fn detect_hits_finds_periodic_impacts() {
        // Quiet bed with strong low-end BOOM pulses at 3s, 6s, 9s, 12s.
        let mut s = pcm(0, RATE * 15);
        for &sec in &[3usize, 6, 9, 12] {
            let start = sec * RATE * SOUND_BLOCK;
            for i in 0..(RATE / 5) {
                let v = (((i as f64 * 90.0 * std::f64::consts::TAU / RATE as f64).sin()) * 0.8 * 32767.0) as i16;
                let b = v.to_le_bytes();
                let p = start + i * SOUND_BLOCK;
                s[p..p + 2].copy_from_slice(&b);
                s[p + 2..p + 4].copy_from_slice(&b);
            }
        }
        let hits = detect_hits(&s, 2_000);
        assert_eq!(hits.len(), 4, "got {hits:?}");
        for (got, want) in hits.iter().zip([3_000i64, 6_000, 9_000, 12_000]) {
            assert!((got - want).abs() <= 100, "got {got}, want {want}");
        }
    }

    fn mix_drum_hit(buf: &mut [u8], at_ms: f64, len_ms: f64, hz_start: f64, hz_end: f64, level: f64, noise: f64) {
        let start = (at_ms * RATE as f64 / 1000.0).round() as usize;
        let len = (len_ms * RATE as f64 / 1000.0).round() as usize;
        let total = buf.len() / SOUND_BLOCK;
        let mut phase = 0.0f64;
        let mut rng = (at_ms as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1);
        for i in 0..len {
            let idx = start + i;
            if idx >= total {
                break;
            }
            let frac = i as f64 / len.max(1) as f64;
            let env = (-frac * 5.0).exp();
            let hz = hz_start + (hz_end - hz_start) * frac;
            phase += std::f64::consts::TAU * hz / RATE as f64;
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let n = ((rng >> 33) as f64 / (1u64 << 31) as f64) * 2.0 - 1.0;
            let val = (phase.sin() * (1.0 - noise) + n * noise) * level * env;
            let p = idx * SOUND_BLOCK;
            let cur = sample(&buf[p..p + 2]);
            let mixed = (soft(cur + val as f32) * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
            let b = mixed.to_le_bytes();
            buf[p..p + 2].copy_from_slice(&b);
            buf[p + 2..p + 4].copy_from_slice(&b);
        }
    }

    #[test]
    fn detect_beats_tracks_tempo_and_locks_onto_kick_downbeats() {
        // 20 s at 128 BPM (468.75 ms per beat, 1875 ms per bar) with sustained bass + 8th hats.
        let mut s = tone(110.0, 0.14, 20);
        let beat_ms = 60_000.0 / 128.0;
        let mut step = 0usize;
        while (step as f64) * (beat_ms * 0.5) < 19_800.0 {
            let t = (step as f64) * (beat_ms * 0.5);
            // 8th-note hi-hats
            mix_drum_hit(&mut s, t, 35.0, 6_500.0, 6_000.0, 0.18, 0.95);
            if step % 2 == 0 {
                let beat = step / 2;
                let in_bar = beat % 4;
                let kick_lvl = if in_bar == 0 { 0.85 } else { 0.55 };
                mix_drum_hit(&mut s, t, 140.0, 125.0, 48.0, kick_lvl, 0.05);
                if in_bar == 1 || in_bar == 3 {
                    mix_drum_hit(&mut s, t, 90.0, 220.0, 180.0, 0.35, 0.65);
                }
            }
            step += 1;
        }
        let grid = detect_beats(&s);
        let bpm = grid.bpm.expect("expected BPM for 128 BPM track");
        assert!((bpm - 128.0).abs() <= 1.5, "got bpm={bpm}, grid={grid:?}");
        assert!(grid.beats_ms.len() >= 30, "got {} beats", grid.beats_ms.len());
        // Beats align closely to the 468.75 ms grid.
        let max_err = grid
            .beats_ms
            .iter()
            .map(|&t| {
                let n = (t as f64 / beat_ms).round();
                (t as f64 - n * beat_ms).abs()
            })
            .fold(0.0f64, f64::max);
        assert!(max_err <= 35.0, "max beat alignment err={max_err:.1} ms, bpm={bpm}");

        // Stride-4 selection lands on accented Beat 1 every bar (~1875 ms apart).
        let bars = select_beats(&grid, 2_000);
        assert!(bars.len() >= 8, "got bars={bars:?}");
        for &t in &bars {
            let bar_phase = (t as f64).rem_euclid(beat_ms * 4.0);
            let err = bar_phase.min(beat_ms * 4.0 - bar_phase);
            assert!(err <= 40.0, "bar hit {t} ms missed Beat 1 (err={err:.1} ms), bars={bars:?}, downbeat_phase={}", grid.downbeat_phase);
        }
    }

    #[test]
    fn detect_beats_tracks_95_bpm_boombap_without_double_time() {
        // 20 s at 95 BPM (631.58 ms/beat): kick on 1 & 3, snare on 2 & 4, fast 8th hats.
        let mut s = tone(98.0, 0.12, 20);
        let beat_ms = 60_000.0 / 95.0;
        let mut step = 0usize;
        while (step as f64) * (beat_ms * 0.5) < 19_800.0 {
            let t = (step as f64) * (beat_ms * 0.5);
            mix_drum_hit(&mut s, t, 30.0, 7_000.0, 6_500.0, 0.16, 0.95);
            if step % 2 == 0 {
                let in_bar = (step / 2) % 4;
                if in_bar == 0 || in_bar == 2 {
                    mix_drum_hit(&mut s, t, 150.0, 120.0, 45.0, 0.85, 0.05);
                } else {
                    mix_drum_hit(&mut s, t, 100.0, 240.0, 180.0, 0.45, 0.70);
                }
            }
            step += 1;
        }
        let grid = detect_beats(&s);
        let bpm = grid.bpm.expect("expected BPM for 95 BPM boom-bap track");
        assert!((bpm - 95.0).abs() <= 2.0, "got bpm={bpm} (expected ~95, not double-time)");
    }

    #[test]
    fn mix_with_natural_ending_skips_long_fade_out() {
        let total = RATE * 20;
        let mix = Mix::with_ending(pcm(8_000, total), total, (1.0, 0.5), true);
        let mut buf = pcm(1_000, total);
        mix.under(&mut buf, 0);
        // 1 s before the end is still at full level (no 2 s fade-out).
        assert!(at(&buf, total - RATE).abs_diff(5_000) <= 5);
        // Last frame still gets the tiny anti-click edge.
        assert!(at(&buf, total - 1).abs_diff(1_000) <= 5);
    }

    #[test]
    fn join_songs_crossfades_and_keeps_exact_length() {
        let mut out = Vec::new();
        let a = pcm(10_000, 1_000);
        let b = pcm(2_000, 800);
        join_songs(&mut out, &a, 200);
        assert_eq!(out.len() / SOUND_BLOCK, 1_000);
        join_songs(&mut out, &[], 200);
        assert_eq!(out.len() / SOUND_BLOCK, 1_000);
        join_songs(&mut out, &b, 200);
        assert_eq!(out.len() / SOUND_BLOCK, 1_600);
        assert_eq!(at(&out, 0), 10_000);
        let mid = at(&out, 900);
        assert!(mid > 2_000 && mid < 10_000, "expected blended midpoint, got {mid}");
        assert_eq!(at(&out, 1_599), 2_000);
        // Oversized fade clamps safely to half the shorter buffer.
        let mut short = pcm(8_000, 100);
        join_songs(&mut short, &pcm(4_000, 60), 10_000);
        assert_eq!(short.len() / SOUND_BLOCK, 130);
    }

    #[test]
    fn trim_count_reports_leading_silence_frames() {
        let mut s = [pcm(10, 1_234), pcm(8_000, 500), pcm(5, 300)].concat();
        assert_eq!(trim_count(&mut s, true), 1_234);
        assert_eq!(s.len() / SOUND_BLOCK, 500);
        let mut quiet = pcm(2, 100);
        assert_eq!(trim_count(&mut quiet, false), 100);
        assert!(quiet.is_empty());
    }

    #[test]
    fn level_to_scales_quiet_track_up() {
        let mut quiet = tone(1_000.0, 0.05, 1);
        let mut before = Loudness::default();
        before.put(&quiet);
        let l0 = before.get().unwrap();
        level_to(&mut quiet, -14.0);
        let mut after = Loudness::default();
        after.put(&quiet);
        let l1 = after.get().unwrap();
        assert!(l1 > l0 + 5.0, "expected louder after leveling: {l0:.1} -> {l1:.1}");
    }

    #[test]
    fn beats_json_round_trips_and_removes_empty_entries() {
        let root = folder("beats-json");
        assert!(load_beats(&root).is_empty());
        save_beats(&root, r"C:\Music\track.mp3", &[4_500, 1_000, -50, 1_000]).unwrap();
        save_beats(&root, "other.ogg", &[2_000]).unwrap();
        let loaded = load_beats(&root);
        assert_eq!(loaded.get("track.mp3").map(Vec::as_slice), Some(&[1_000, 4_500][..]));
        assert_eq!(loaded.get("other.ogg").map(Vec::as_slice), Some(&[2_000][..]));
        // Empty save removes the key cleanly.
        save_beats(&root, "track.mp3", &[]).unwrap();
        let loaded2 = load_beats(&root);
        assert!(!loaded2.contains_key("track.mp3"));
        assert_eq!(loaded2.get("other.ogg").map(Vec::as_slice), Some(&[2_000][..]));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn waveform_peaks_highlights_transients_and_handles_empty() {
        assert_eq!(waveform_peaks(&[], 8), vec![0; 8]);
        assert_eq!(waveform_peaks(&pcm(0, 100), 10), vec![0; 10]);
        let mut s = pcm(0, 1_000);
        // Place loud burst strictly inside bucket 5 of 10 (frames 500..600).
        let burst = pcm(20_000, 100);
        s[500 * SOUND_BLOCK..600 * SOUND_BLOCK].copy_from_slice(&burst);
        let peaks = waveform_peaks(&s, 10);
        assert_eq!(peaks.len(), 10);
        assert_eq!(peaks[5], 255);
        assert_eq!(peaks[0], 0);
        assert_eq!(peaks[9], 0);
    }
}
