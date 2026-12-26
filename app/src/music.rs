//! Music under a reel: the songs that come with the app and those in the
//! player's music folder, reading OGG files, how loud music and game are next to each other, and mixing the two. Nothing here is about
//! one game; `render` reads the files and writes the result.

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

/// The music a video is made with.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Track {
    pub path: PathBuf,
    /// Where in the song it starts.
    #[serde(default)]
    pub from_ms: i64,
    /// 0: only the game. 0.5: both equally loud. 1: only the music.
    pub balance: f32,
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
pub fn trim(pcm: &mut Vec<u8>, ended: bool) {
    let heard = |f: &[u8]| f.chunks_exact(2).any(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() >= SILENCE as u16);
    if ended {
        let end = pcm.chunks_exact(SOUND_BLOCK).rposition(heard).map_or(0, |n| n + 1);
        pcm.truncate(end * SOUND_BLOCK);
    }
    let start = pcm.chunks_exact(SOUND_BLOCK).position(heard).unwrap_or(pcm.len() / SOUND_BLOCK);
    pcm.drain(..start * SOUND_BLOCK);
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

/// Music as long as the video, ready to go under it.
pub struct Mix {
    pcm: Vec<u8>,
    /// Frames in the video.
    total: usize,
    game: f32,
    music: f32,
}

impl Mix {
    pub fn new(pcm: Vec<u8>, total: usize, (game, music): (f32, f32)) -> Self {
        Self { pcm, total, game, music }
    }

    /// Mixes the music into the game's sound, which starts at frame `at` of
    /// the video.
    pub fn under(&self, sound: &mut [u8], at: usize) {
        let out = FADE_OUT.min(self.total / 4).max(1);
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
}
