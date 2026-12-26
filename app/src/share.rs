//! A copy of a clip small enough to paste into a chat. The clip itself stays
//! as it is: the copy goes to a temporary folder and is gone after a day.
//! `plan` decides how big and how sharp a copy of some length can be.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, bail};

use crate::export::Part;
use crate::render::{CANCELLED, Squeeze};
use crate::scene::Scene;

/// The biggest file Discord takes from accounts that don't pay. It has changed
/// before (8, 25, 10, and 20 MB since August 2026), so this is the one place to
/// change it: https://support.discord.com/hc/en-us/articles/25444343291031
/// Discord's own pages say both MB and MiB; this is the smaller of the two.
pub const LIMIT: u64 = 20_000_000;

/// How much of the limit to aim for. Encoders don't hit a size exactly.
const AIM: f64 = 0.95;
/// What the file itself takes besides picture and sound.
const WRAPPING: f64 = 0.01;
/// Bits per second for the sound.
const SOUND: u32 = 128_000;

/// The picture's short side and frames per second, from the best down, and the
/// bits per second each needs to look right in a fast game.
const STEPS: [(u32, u32, u32); 5] = [(1080, 60, 9_000_000), (720, 60, 4_500_000), (720, 30, 2_200_000), (540, 30, 1_200_000), (480, 30, 800_000)];
/// Below all of those: watchable, but rough.
const ROUGH: (u32, u32) = (360, 30);
/// With less than this there's no point.
const LEAST: u32 = 350_000;

#[derive(Debug, PartialEq)]
pub struct Plan {
    pub width: u32,
    pub height: u32,
    pub squeeze: Squeeze,
    /// It won't look good: the clip is long for its size.
    pub rough: bool,
}

/// The longest clip that fits, in ms.
pub fn longest_ms() -> i64 {
    (room_bits() / (LEAST + SOUND) as f64 * 1000.0) as i64
}

fn room_bits() -> f64 {
    LIMIT as f64 * 8.0 * AIM * (1.0 - WRAPPING)
}

/// How to make a copy of a clip this big and long. None when it's too long.
pub fn plan(width: u32, height: u32, length_ms: i64) -> Option<Plan> {
    let bits = room_bits() * 1000.0 / length_ms.max(1) as f64 - SOUND as f64;
    if bits < LEAST as f64 {
        return None;
    }
    let step = STEPS.iter().find(|s| bits >= s.2 as f64);
    let (side, fps) = step.map_or(ROUGH, |s| (s.0, s.1));
    // Never bigger than it was, and even, as H.264 needs.
    let scale = (side as f64 / width.min(height).max(1) as f64).min(1.0);
    let even = |v: u32| ((v as f64 * scale / 2.0).round() as u32 * 2).max(64);
    let (width, height) = (even(width), even(height));
    // A short clip doesn't need all the room.
    let video = (bits as u32).min(Scene::plain(width, height).bitrate(fps as f64));
    Some(Plan { width, height, squeeze: Squeeze { video, sound: SOUND, fps }, rough: step.is_none() })
}

/// A copy that's ready to be pasted.
#[derive(Debug)]
pub struct Small {
    pub path: PathBuf,
    pub bytes: u64,
    pub rough: bool,
}

/// Makes the copy of `parts`, in a file called `name`. A `whole` clip that is
/// small enough already is used as it is.
pub fn make(parts: &[Part], whole: Option<&Path>, name: &str, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<Small> {
    if let Some(path) = whole {
        let bytes = path.metadata()?.len();
        // Chats don't play every kind of video a file can hold.
        if bytes <= LIMIT && crate::mp4info::inspect(path).codec.as_deref() == Some("avc1") {
            return Ok(Small { path: path.into(), bytes, rough: false });
        }
    }
    let file = |p: &Part| crate::store::mp4_length_and_size(&p.path);
    let Some((w, h)) = parts.first().and_then(file).and_then(|f| f.1) else { bail!("the video can't be read") };
    let length: i64 = parts.iter().map(|p| p.to_ms.or_else(|| file(p).map(|f| f.0)).unwrap_or(0) - p.from_ms).sum();
    let Some(mut plan) = plan(w, h, length) else {
        bail!("it's too long to fit in {} MB. Clips of up to {} minutes do", LIMIT / 1_000_000, longest_ms() / 60_000);
    };
    clear_old(&folder());
    std::fs::create_dir_all(folder())?;
    let out = crate::export::unique_path(&folder(), name);
    let scene = Scene::plain(plan.width, plan.height);
    let shots: Vec<_> = parts.iter().map(|p| (p.clone(), &scene)).collect();
    // Some encoders go over what they're asked for: ask those for less.
    for _ in 0..3 {
        let res = crate::render::render_small(&shots, &plan.squeeze, &out, progress, cancel);
        if let Err(e) = res {
            let _ = std::fs::remove_file(&out);
            return Err(e);
        }
        let bytes = out.metadata()?.len();
        if bytes <= LIMIT {
            log::info!("small copy: {}x{} at {} kbit/s, {bytes} bytes", plan.width, plan.height, plan.squeeze.video / 1000);
            return Ok(Small { path: out, bytes, rough: plan.rough });
        }
        log::warn!("small copy came out at {bytes} bytes, trying again");
        plan.squeeze.video = (plan.squeeze.video as f64 * AIM * LIMIT as f64 / bytes as f64) as u32;
        if cancel() {
            let _ = std::fs::remove_file(&out);
            bail!(CANCELLED);
        }
    }
    let _ = std::fs::remove_file(&out);
    bail!("it didn't get small enough")
}

/// Where the copies go.
pub fn folder() -> PathBuf {
    std::env::temp_dir().join("VSHUB Clips")
}

/// Deletes copies more than a day old. Newer ones may still be waiting in a
/// message that isn't sent.
pub fn clear_old(folder: &Path) {
    for p in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()) {
        let ours = p.to_string_lossy().ends_with(".mp4") || p.to_string_lossy().ends_with(".mp4.part");
        let old = p.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(24 * 3600)));
        if ours && old {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(w: u32, h: u32, s: i64) -> (u32, u32, u32, bool) {
        let p = plan(w, h, s * 1000).unwrap();
        (p.width, p.height, p.squeeze.fps, p.rough)
    }

    #[test]
    fn longer_clips_get_a_smaller_picture() {
        assert_eq!(of(1920, 1080, 12), (1920, 1080, 60, false));
        assert_eq!(of(1920, 1080, 30), (1280, 720, 60, false));
        assert_eq!(of(1920, 1080, 60), (1280, 720, 30, false));
        assert_eq!(of(1920, 1080, 110), (960, 540, 30, false));
        assert_eq!(of(1920, 1080, 150), (854, 480, 30, false));
        assert_eq!(of(1920, 1080, 240), (640, 360, 30, true));
        assert_eq!(plan(1920, 1080, 3_600_000), None);
        assert_eq!(plan(1920, 1080, longest_ms() + 1_000), None);
        assert!(plan(1920, 1080, longest_ms() - 1_000).is_some());
    }

    #[test]
    fn the_shape_stays_and_nothing_is_enlarged() {
        assert_eq!(of(1080, 1920, 30), (720, 1280, 60, false));
        assert_eq!(of(3440, 1440, 30), (1720, 720, 60, false));
        assert_eq!(of(854, 480, 10), (854, 480, 60, false));
    }

    #[test]
    fn what_is_asked_for_fits() {
        for s in [1, 5, 12, 30, 60, 110, 240, 300] {
            let q = plan(1920, 1080, s * 1000).unwrap().squeeze;
            let bytes = (q.video + q.sound) as i64 * s / 8;
            assert!(bytes as f64 <= LIMIT as f64 * AIM, "{s} s: {bytes}");
        }
        // One second at full quality, not 20 MB of it.
        assert_eq!(plan(1920, 1080, 1_000).unwrap().squeeze.video, 16_000_000);
    }

    fn media(n: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests-media").join(n)
    }

    #[test]
    fn a_small_clip_is_used_as_it_is() {
        let clip = media("chunk1.mp4");
        let parts = [Part { path: clip.clone(), from_ms: 0, to_ms: None }];
        let s = make(&parts, Some(&clip), "x.mp4", &mut |_| {}, &|| false).unwrap();
        assert_eq!((s.path, s.rough), (clip, false));
    }

    #[test]
    fn a_part_of_a_clip_gets_its_own_file() {
        let parts = [Part { path: media("chunk1.mp4"), from_ms: 1_000, to_ms: Some(3_000) }];
        let s = make(&parts, None, &format!("vshub-share-{}.mp4", std::process::id()), &mut |_| {}, &|| false).unwrap();
        let h = crate::health::check_file(&s.path);
        assert!(h.ok() && s.bytes <= LIMIT, "{h:?}");
        assert!((h.video_s - 2.0).abs() < 0.1 && (h.audio_s.unwrap() - 2.0).abs() < 0.1, "{h:?}");
        assert_eq!(s.path.parent(), Some(folder().as_path()));
        let _ = std::fs::remove_file(&s.path);
    }

    #[test]
    fn only_old_copies_are_cleared() {
        let dir = std::env::temp_dir().join(format!("vshub-share-clear-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (n, hours) in [("old.mp4", 30), ("new.mp4", 1), ("old.txt", 30)] {
            let f = std::fs::File::create(dir.join(n)).unwrap();
            f.set_modified(std::time::SystemTime::now() - Duration::from_secs(hours * 3600)).unwrap();
        }
        clear_old(&dir);
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["new.mp4", "old.txt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
