//! The clips saved in `<recordings>\clips`: listing, renaming and deleting
//! them. A clip is only its file: the title, map and time are read back from
//! the name `export::clip_name` gave it, so clips renamed or added by hand
//! show up too.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::{Local, NaiveDateTime, TimeZone};
use serde::Serialize;

/// The clips folder inside the recordings folder.
pub const FOLDER: &str = "clips";

/// How a clip's name writes the moment it starts.
pub const TIME_FORMAT: &str = "%Y-%m-%d %H-%M-%S";

#[derive(Debug, Clone, Serialize)]
pub struct SavedClip {
    pub path: PathBuf,
    pub title: String,
    pub map: Option<String>,
    /// When the clip starts in the game, or when the file was written if its
    /// name doesn't say.
    pub at_ms: i64,
    /// The name says when it starts, so its match can be looked up.
    pub dated: bool,
    /// None when the file isn't a finished video.
    pub length_ms: Option<i64>,
    /// How big the picture is, when the file says.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// When the file was written: when the clip was made.
    pub made_ms: i64,
    pub bytes: u64,
}

/// A clip's file name taken apart.
#[derive(Debug, PartialEq)]
struct Name {
    title: String,
    map: Option<String>,
    /// The time as written, and the " (2)" that kept the name unique.
    at: Option<(String, NaiveDateTime)>,
}

fn parse(stem: &str) -> Name {
    let bare = match stem.strip_suffix(')').and_then(|s| s.rsplit_once(" (")) {
        Some((s, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => s,
        _ => stem,
    };
    let dated = bare.rsplit_once(" - ").and_then(|(rest, t)| Some((rest, t, NaiveDateTime::parse_from_str(t, TIME_FORMAT).ok()?)));
    let Some((rest, text, at)) = dated else {
        return Name { title: stem.to_string(), map: None, at: None };
    };
    let (title, map) = match rest.rsplit_once(" - ") {
        Some((t, m)) => (t, Some(m.to_string())),
        None => (rest, None),
    };
    Name { title: title.to_string(), map, at: Some((text.to_string(), at)) }
}

fn is_clip(p: &Path) -> bool {
    p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("mp4"))
}

/// Every saved clip, newest first.
pub fn list(root: &Path) -> Vec<SavedClip> {
    let mut out: Vec<SavedClip> = std::fs::read_dir(root.join(FOLDER))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_clip(p))
        .filter_map(|path| {
            let meta = path.metadata().ok()?;
            let name = parse(&path.file_stem()?.to_string_lossy());
            // An hour skipped or repeated by a clock change: the earliest reading.
            let started = name.at.and_then(|(_, t)| Local.from_local_datetime(&t).earliest()).map(|t| t.timestamp_millis());
            let made_ms = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
            let (length_ms, size) = crate::store::mp4_length_and_size(&path).map_or((None, None), |(ms, size)| (Some(ms), size));
            Some(SavedClip {
                title: name.title,
                map: name.map,
                at_ms: started.unwrap_or(made_ms),
                dated: started.is_some(),
                length_ms,
                width: size.map(|s| s.0),
                height: size.map(|s| s.1),
                made_ms,
                bytes: meta.len(),
                path,
            })
        })
        .collect();
    out.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| a.path.cmp(&b.path)));
    out
}

/// Deletes what's left of videos the app was closed in the middle of. Only when
/// it starts: later, one may be being made.
pub fn clear_unfinished(root: &Path) {
    for p in std::fs::read_dir(root.join(FOLDER)).into_iter().flatten().flatten().map(|e| e.path()) {
        if p.to_string_lossy().ends_with(".mp4.part") {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// The path, if it is a clip in the clips folder and nothing else: the
/// interface names the file to rename or delete.
pub fn checked(root: &Path, path: &Path) -> Result<PathBuf> {
    let dir = root.join(FOLDER);
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { bail!("That isn't a saved clip.") };
    let same = matches!((parent.canonicalize(), dir.canonicalize()), (Ok(a), Ok(b)) if a == b);
    if !same || !is_clip(path) {
        bail!("That clip isn't in the clips folder anymore.");
    }
    Ok(dir.join(name))
}

/// The file name for an edited copy of a clip: a new title, the same map and
/// time.
pub fn edited_name(clip: &Path, title: &str) -> String {
    let old = parse(&clip.file_stem().unwrap_or_default().to_string_lossy());
    crate::export::titled(title, old.map.as_deref(), old.at.as_ref().map(|(t, _)| t.as_str()))
}

/// Gives a clip a new title, keeping the map and time in its name.
pub fn rename(root: &Path, path: &Path, title: &str) -> Result<PathBuf> {
    let from = checked(root, path)?;
    let name = edited_name(&from, title);
    // The same name (or only a change of case) isn't another file in the way.
    if from.file_name().is_some_and(|n| n.to_string_lossy() == name) {
        return Ok(from);
    }
    let dir = root.join(FOLDER);
    let only_case = from.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == name.to_lowercase());
    let to = if only_case { dir.join(&name) } else { crate::export::unique_path(&dir, &name) };
    std::fs::rename(&from, &to).context("Couldn't rename the clip. Is it open in another program?")?;
    Ok(to)
}

/// Moves a clip to the Recycle Bin. Windows asks first if the drive has none.
pub fn delete(root: &Path, path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW};
    let file = std::path::absolute(checked(root, path)?)?;
    // The list of files ends with an empty one.
    let from: Vec<u16> = file.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: windows::core::PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || file.exists() {
        log::warn!("deleting {}: code {code:#x}", file.display());
        bail!("Couldn't delete the clip. Is it open in another program?");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, clips: &[&str]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("vshub-clips-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(FOLDER)).unwrap();
        for c in clips {
            std::fs::write(root.join(FOLDER).join(c), b"x").unwrap();
        }
        root
    }

    #[test]
    fn names_are_read_back() {
        let n = parse("Team wipe - at last - Seoul - 2026-12-24 01-38-35");
        assert_eq!((n.title.as_str(), n.map.as_deref()), ("Team wipe - at last", Some("Seoul")));
        assert_eq!(n.at.unwrap().0, "2026-12-24 01-38-35");
        // The number that kept a name unique isn't part of the time.
        let n = parse("Clip - Bernal - 2026-12-24 01-38-35 (2)");
        assert_eq!((n.title.as_str(), n.map.as_deref(), n.at.is_some()), ("Clip", Some("Bernal"), true));
        // A match whose map was never read.
        let n = parse("Clip - 2026-12-24 01-38-35");
        assert_eq!((n.title.as_str(), n.map), ("Clip", None));
        // Named by hand.
        let n = parse("best one (2)");
        assert_eq!((n.title.as_str(), n.map, n.at), ("best one (2)", None, None));
    }

    #[test]
    fn an_edited_copy_keeps_the_map_and_time() {
        let of = |f: &str| edited_name(Path::new(f), "Tall one");
        assert_eq!(of("Clip - Seoul - 2026-12-24 01-38-35 (2).mp4"), "Tall one - Seoul - 2026-12-24 01-38-35.mp4");
        assert_eq!(of("best one.mp4"), "Tall one.mp4");
    }

    #[test]
    fn lists_newest_first_and_only_videos() {
        let root = folder("list", &["A - Seoul - 2026-12-20 10-00-00.mp4", "B - Seoul - 2026-12-21 10-00-00.mp4", "C.mp4.part", "notes.txt"]);
        let l = list(&root);
        assert_eq!(l.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["B", "A"]);
        assert!(l[0].dated && l[0].length_ms.is_none() && l[0].width.is_none() && l[0].made_ms > 0);
        assert!(list(&root.join("nowhere")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_unfinished_videos_are_cleared() {
        let root = folder("clear", &["A.mp4", "B.mp4.part", "mine.part"]);
        clear_unfinished(&root);
        let mut left: Vec<_> = std::fs::read_dir(root.join(FOLDER)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["A.mp4", "mine.part"]);
        clear_unfinished(&root.join("nowhere"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn renaming_keeps_the_map_and_time() {
        let root = folder("rename", &["Clip - Seoul - 2026-12-20 10-00-00.mp4", "Ace - Seoul - 2026-12-20 10-00-00.mp4"]);
        let old = root.join(FOLDER).join("Clip - Seoul - 2026-12-20 10-00-00.mp4");
        // Another clip has that name already.
        let to = rename(&root, &old, " Ace ").unwrap();
        assert_eq!(to.file_name().unwrap().to_string_lossy(), "Ace - Seoul - 2026-12-20 10-00-00 (2).mp4");
        assert!(!old.exists() && to.exists());
        let to = rename(&root, &to, "a/b?").unwrap();
        assert_eq!(to.file_name().unwrap().to_string_lossy(), "a_b_ - Seoul - 2026-12-20 10-00-00.mp4");
        assert_eq!(rename(&root, &to, "a/b?").unwrap(), to);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn deleting_takes_the_clip_out_of_the_folder() {
        let root = folder("delete", &["test clip.mp4", "B.mp4"]);
        delete(&root, &root.join(FOLDER).join("test clip.mp4")).unwrap();
        assert_eq!(list(&root).iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["B"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_touches_the_clips_folder() {
        let root = folder("scope", &["A.mp4"]);
        let chunk = root.join("chunk.mp4");
        std::fs::write(&chunk, b"x").unwrap();
        for p in [chunk.clone(), root.join(FOLDER).join("..").join("chunk.mp4"), root.join(FOLDER)] {
            assert!(checked(&root, &p).is_err(), "{p:?}");
            assert!(rename(&root, &p, "B").is_err());
            assert!(delete(&root, &p).is_err());
        }
        assert!(chunk.exists());
        assert!(checked(&root, &root.join(FOLDER).join("A.mp4")).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }
}
