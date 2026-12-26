//! Old recordings: folders of videos made before this app, by any recorder.
//! They are read in the background like a match being played, and what is found
//! in them goes to `<recordings>\imported`. The videos themselves stay where
//! they are: nothing here writes to, moves or deletes one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::highlights;
use crate::hud::HudProfile;
use crate::oldfeed::Feed;
use crate::session::{ChunkRef, EventKind, Session};
use crate::store::{self, SavedMoment, Store};
use crate::vod::{self, Analysis};

/// Raised when videos already read should be read again.
const VERSION: u32 = 1;
/// A video up to this long was cut around something: it is one moment.
const CLIP_MS: i64 = 95_000;
/// Reports of old recordings have ids that start with this.
const PREFIX: &str = "old_";

pub fn is_old(id: &str) -> bool {
    id.starts_with(PREFIX)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Waiting,
    Done,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Video {
    /// From its name and size, so it stays the same when it's moved.
    pub id: String,
    pub path: PathBuf,
    /// The folder that was added, which this is somewhere in.
    pub folder: PathBuf,
    pub bytes: u64,
    /// When it was recorded.
    pub at_ms: i64,
    pub length_ms: i64,
    pub state: State,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub feed: Option<Feed>,
    #[serde(default)]
    pub version: u32,
    /// The reports of what's in it.
    #[serde(default)]
    pub reports: Vec<String>,
}

impl Video {
    fn is_clip(&self) -> bool {
        self.length_ms <= CLIP_MS
    }
    fn chunk(&self) -> ChunkRef {
        // Joined to any folder, a whole path stays what it is.
        ChunkRef { file: self.path.to_string_lossy().into_owned(), start_ms: self.at_ms, end_ms: self.at_ms + self.length_ms }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct List {
    folders: Vec<PathBuf>,
    #[serde(default)]
    paused: bool,
    /// Other names the player had in the game.
    #[serde(default)]
    names: Vec<String>,
    videos: Vec<Video>,
}

/// What was found in one match of a video.
#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub id: String,
    pub started_ms: i64,
    pub mode: Option<String>,
    pub map: Option<String>,
    pub moments: Vec<SavedMoment>,
}

#[derive(Debug, Serialize)]
pub struct VideoView {
    pub id: String,
    pub name: String,
    /// The subfolder it's in, or the added folder's own name.
    pub group: String,
    pub at_ms: i64,
    pub length_ms: i64,
    pub clip: bool,
    pub state: State,
    pub error: Option<String>,
    pub found: Vec<Found>,
}

#[derive(Debug, Serialize)]
pub struct View {
    pub folders: Vec<PathBuf>,
    pub paused: bool,
    pub names: Vec<String>,
    pub videos: Vec<VideoView>,
}

#[derive(Default)]
struct Inner {
    root: PathBuf,
    list: List,
    found: HashMap<String, Vec<Found>>,
}

#[derive(Default)]
pub struct Library(Mutex<Inner>);

impl Library {
    /// Uses the list kept in this recordings folder.
    pub fn open(&self, recordings: &Path) {
        let root = recordings.join("imported");
        let mut list: List = std::fs::read_to_string(root.join("videos.json")).ok().and_then(|t| serde_json::from_str(&t).map_err(|e| log::warn!("old recordings: {e}")).ok()).unwrap_or_default();
        for v in &mut list.videos {
            // What went wrong last time may not this time.
            if v.state == State::Failed || v.version < VERSION {
                v.state = State::Waiting;
            }
        }
        *self.0.lock() = Inner { root, list, found: HashMap::new() };
    }

    pub fn store(&self) -> Result<Store> {
        Store::new(&self.0.lock().root)
    }

    /// Whether this is one of the videos: only those may be shown.
    pub fn has(&self, path: &Path) -> bool {
        self.0.lock().list.videos.iter().any(|v| v.path == path)
    }

    pub fn waiting(&self) -> usize {
        self.0.lock().list.videos.iter().filter(|v| v.state == State::Waiting).count()
    }

    pub fn paused(&self) -> bool {
        self.0.lock().list.paused
    }

    pub fn pause(&self, on: bool) -> Result<()> {
        let mut i = self.0.lock();
        i.list.paused = on;
        i.save()
    }

    /// The other names the player had in the game. Videos that can turn out
    /// better with them are read again.
    pub fn set_names(&self, names: Vec<String>) -> Result<()> {
        let mut new: Vec<String> = Vec::new();
        for n in names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
            if !new.iter().any(|x| x.eq_ignore_ascii_case(n)) {
                new.push(n.to_string());
            }
        }
        let store = self.store()?;
        let mut i = self.0.lock();
        let gone: Vec<String> = i.list.names.iter().filter(|n| !new.contains(n)).cloned().collect();
        let more = new.iter().any(|n| !i.list.names.contains(n));
        for v in i.list.videos.iter_mut().filter(|v| v.state == State::Done) {
            let found: Vec<Session> = v.reports.iter().filter_map(|id| store.load_session(id).ok()).collect();
            if found.iter().any(|s| gone.contains(&s.player_name)) || (more && !highlights::mostly_known(&found)) {
                v.state = State::Waiting;
            }
        }
        i.list.names = new;
        i.save()
    }

    /// Adds the videos in a folder and the folders in it. Returns how many are new.
    pub fn add(&self, folder: &Path) -> Result<usize> {
        let recordings = self.0.lock().root.parent().map(Path::to_path_buf).unwrap_or_default();
        if folder.starts_with(&recordings) {
            bail!("That's where this app keeps its own recordings. Pick a folder with other videos.");
        }
        let found = scan(folder, &recordings);
        let mut i = self.0.lock();
        let known = i.list.folders.iter().any(|f| f == folder);
        if found.is_empty() && !known {
            bail!("There are no MP4 videos in that folder.");
        }
        if !known {
            i.list.folders.push(folder.to_path_buf());
        }
        let mut new = 0;
        for v in found {
            match i.list.videos.iter_mut().find(|x| x.id == v.id) {
                // Moved, or a copy of one that's still there.
                Some(x) if x.path != v.path && !x.path.exists() => {
                    (x.path, x.folder, x.state) = (v.path, v.folder, State::Waiting);
                    new += 1;
                }
                Some(_) => {}
                None => {
                    i.list.videos.push(v);
                    new += 1;
                }
            }
        }
        i.save()?;
        Ok(new)
    }

    /// Looks for new videos in the folders already added.
    pub fn look_again(&self) {
        let folders = self.0.lock().list.folders.clone();
        for f in folders.iter().filter(|f| f.is_dir()) {
            if let Err(e) = self.add(f) {
                log::warn!("old recordings in {}: {e:#}", f.display());
            }
        }
    }

    /// Takes a folder off the list, with what was found in it. The videos stay.
    pub fn remove(&self, folder: &Path) -> Result<()> {
        let store = self.store()?;
        let mut i = self.0.lock();
        i.list.folders.retain(|f| f != folder);
        let (gone, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut i.list.videos).into_iter().partition(|v| v.folder == folder);
        i.list.videos = stay;
        for v in &gone {
            i.found.remove(&v.id);
            forget(&store, &v.reports);
        }
        i.save()
    }

    pub fn view(&self) -> Result<View> {
        let store = self.store()?;
        let mut i = self.0.lock();
        let Inner { list, found, .. } = &mut *i;
        let videos = list
            .videos
            .iter()
            .filter(|v| v.path.exists())
            .map(|v| VideoView {
                id: v.id.clone(),
                name: v.path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                group: group(&v.folder, &v.path),
                at_ms: v.at_ms,
                length_ms: v.length_ms,
                clip: v.is_clip(),
                state: v.state,
                error: v.error.clone(),
                found: found.entry(v.id.clone()).or_insert_with(|| v.reports.iter().filter_map(|id| store.load_session(id).ok()).map(|s| in_report(v, &s)).collect()).clone(),
            })
            .collect();
        Ok(View { folders: list.folders.clone(), paused: list.paused, names: list.names.clone(), videos })
    }

    /// The next one to read, the short ones first.
    pub fn next(&self) -> Option<Video> {
        self.0.lock().list.videos.iter().filter(|v| v.state == State::Waiting && v.path.exists()).min_by_key(|v| (v.length_ms, v.at_ms)).cloned()
    }

    /// Reads one video and keeps what's in it. False when `stop` ended it
    /// first: it is still to be read then.
    pub fn read(&self, v: &Video, player: &str, prof: &HudProfile, threads: usize, stop: &(dyn Fn() -> bool + Sync), progress: &(dyn Fn(i64) + Sync)) -> Result<bool> {
        let store = self.store()?;
        let others = self.0.lock().list.names.clone();
        let names: Vec<&str> = std::iter::once(player).chain(others.iter().map(String::as_str)).collect();
        let res = self.sessions(v, &names, prof, threads, stop, progress);
        if stop() {
            return Ok(false);
        }
        let (state, error, feed, sessions) = match res {
            Ok((feed, s)) => (State::Done, None, feed, s),
            Err(e) => {
                log::warn!("old recording {}: {e:#}", v.path.display());
                (State::Failed, Some(format!("{e:#}")), None, Vec::new())
            }
        };
        for s in &sessions {
            store.save_session(s)?;
        }
        let mut i = self.0.lock();
        let reports: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
        let Some(x) = i.list.videos.iter_mut().find(|x| x.id == v.id) else {
            // Its folder was taken off the list meanwhile.
            forget(&store, &reports);
            return Ok(true);
        };
        let before: Vec<String> = std::mem::take(&mut x.reports).into_iter().filter(|r| !reports.contains(r)).collect();
        forget(&store, &before);
        (x.state, x.error, x.feed, x.version, x.reports) = (state, error, feed, VERSION, reports);
        if i.list.names != others {
            // They changed meanwhile.
            if let Some(x) = i.list.videos.iter_mut().find(|x| x.id == v.id) {
                x.state = State::Waiting;
            }
        }
        i.found.remove(&v.id);
        i.save()?;
        Ok(true)
    }

    /// How the kill feed is drawn in the video closest in time that says, if
    /// it's from around then.
    fn feed_around(&self, at_ms: i64) -> Option<Feed> {
        const AROUND: i64 = 60 * 24 * 3_600_000;
        self.0.lock().list.videos.iter().filter(|v| v.feed.is_some() && (v.at_ms - at_ms).abs() < AROUND).min_by_key(|v| (v.at_ms - at_ms).abs()).and_then(|v| v.feed)
    }

    fn sessions(&self, v: &Video, names: &[&str], prof: &HudProfile, threads: usize, stop: &(dyn Fn() -> bool + Sync), progress: &(dyn Fn(i64) + Sync)) -> Result<(Option<Feed>, Vec<Session>)> {
        crate::health::mf_start()?;
        let layout = Default::default();
        let told = vod::feed_of(&v.path, prof, &layout, stop)?;
        let feed = told.or_else(|| self.feed_around(v.at_ms)).unwrap_or_else(|| Feed::likely(v.at_ms));
        let job = vod::Job { file: &v.path, player: names[0], prof, layout, feed, base: v.at_ms, from: 0, to: i64::MAX, threads };
        let got = vod::read(&job, stop, progress)?;
        // Read once, then gone through as each name: the one the kill feed
        // shows most is who played.
        let mut best: Option<(usize, &str, Vec<Session>)> = None;
        for &name in names {
            let mut a = Analysis::new(prof.clone(), name);
            for o in &got.observations {
                a.feed(o);
            }
            let found = a.finish(got.last_t);
            let n = rows_of(&found, name);
            if best.as_ref().is_none_or(|(most, ..)| n > *most) {
                best = Some((n, name, found));
            }
        }
        let (_, name, found) = best.unwrap_or_default();
        Ok((told, reports(v, found, name)))
    }
}

impl Inner {
    fn save(&self) -> Result<()> {
        std::fs::create_dir_all(&self.root)?;
        store::write_atomic(&self.root.join("videos.json"), &serde_json::to_vec_pretty(&self.list)?)
    }
}

/// The kill feed rows with this name in them.
fn rows_of(found: &[Session], name: &str) -> usize {
    let is = |n: &str| crate::text::name_similarity(n, name) >= 0.78;
    found.iter().flat_map(|s| &s.matches).flat_map(|m| &m.kills).filter(|k| !k.duplicate && (is(&k.killer_raw) || is(&k.victim_raw))).count()
}

fn forget(store: &Store, reports: &[String]) {
    for r in reports.iter().filter(|r| is_old(r)) {
        let _ = std::fs::remove_file(store.session_path(r));
    }
}

/// The reports to keep of a video.
fn reports(v: &Video, mut found: Vec<Session>, player: &str) -> Vec<Session> {
    let own = |s: &Session| s.matches.iter().flat_map(|m| &m.events).filter(|e| matches!(e.kind, EventKind::Elim | EventKind::Death | EventKind::Revive)).count();
    if v.is_clip() {
        // Whatever was read, there is one clip.
        found.sort_by_key(|s| std::cmp::Reverse(own(s)));
        found.truncate(1);
        if found.is_empty() {
            found.push(Session::new(v.at_ms, player));
        }
    } else {
        found.retain(|s| own(s) > 0 || !crate::session::is_empty_game(s));
    }
    for (n, s) in found.iter_mut().enumerate() {
        s.id = format!("{}_{}", v.id, n + 1);
        s.ended_ms.get_or_insert(v.at_ms + v.length_ms);
        s.chunks = vec![v.chunk()];
        // Names of event modes are read off the scoreboard as they are, and a
        // compressed old video gives nonsense there.
        s.mode = s.mode.take().filter(|m| crate::detector::is_known_mode(m));
        // Not part of the rank kept from match to match.
        s.ranked = None;
    }
    found
}

fn in_report(v: &Video, s: &Session) -> Found {
    let span = (v.at_ms, v.at_ms + v.length_ms);
    let all = if v.is_clip() {
        vec![highlights::whole(s, span)]
    } else {
        let mut all = highlights::moments(s, &[span]);
        all.extend(highlights::singles(s, &[span], &all));
        all
    };
    let moments = all
        .into_iter()
        .map(|mut m| {
            (m.from_ms, m.to_ms) = (m.from_ms.max(span.0), m.to_ms.min(span.1));
            SavedMoment { path: v.path.clone(), still_ms: m.peak_ms() - v.at_ms, moment: m }
        })
        .collect();
    Found { id: s.id.clone(), started_ms: s.started_ms, mode: s.mode.clone(), map: s.map.clone(), moments }
}

fn group(folder: &Path, file: &Path) -> String {
    let inside = file.parent().and_then(|p| p.strip_prefix(folder).ok()).filter(|p| !p.as_os_str().is_empty());
    match inside {
        Some(p) => p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join(" / "),
        None => folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| folder.display().to_string()),
    }
}

/// The videos in a folder and below it, leaving out `except`.
fn scan(folder: &Path, except: &Path) -> Vec<Video> {
    fn go(dir: &Path, except: &Path, deep: u32, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let (p, Ok(t)) = (e.path(), e.file_type()) else { continue };
            if t.is_dir() && deep > 0 && p != except {
                go(&p, except, deep - 1, out);
            } else if t.is_file() && p.extension().is_some_and(|x| ["mp4", "m4v", "mov"].iter().any(|k| x.eq_ignore_ascii_case(k))) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    go(folder, except, 8, &mut files);
    files.sort();
    let mut out: Vec<Video> = Vec::new();
    for path in files {
        let (Ok(m), Some(length_ms)) = (std::fs::metadata(&path), store::mp4_duration_ms(&path)) else { continue };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let id = video_id(&name, m.len());
        // The same video in two folders is there once.
        if length_ms < 1_000 || out.iter().any(|v| v.id == id) {
            continue;
        }
        let written = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
        out.push(Video { id, at_ms: time_in(&name).unwrap_or(written - length_ms), length_ms, bytes: m.len(), folder: folder.to_path_buf(), path, state: State::Waiting, error: None, feed: None, version: VERSION, reports: Vec::new() });
    }
    out
}

fn video_id(name: &str, bytes: u64) -> String {
    let h = name.to_lowercase().bytes().chain(bytes.to_le_bytes()).fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("{PREFIX}{h:016x}")
}

/// The time in a recorder's file name: Steam's `clip_2073850_20250607_213045`,
/// NVIDIA's `2025.01.02 - 21.30.45.06.DVR`, OBS's `2025-01-02 21-30-45`, and
/// the like with AM or PM.
fn time_in(name: &str) -> Option<i64> {
    let mut runs: Vec<(usize, &str)> = Vec::new();
    for part in name.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()) {
        runs.push((part.as_ptr() as usize - name.as_ptr() as usize + part.len(), part));
    }
    let n = |s: &str| s.parse::<u32>().ok();
    let time = |y: u32, mo: u32, d: u32, h: u32, mi: u32, s: u32| {
        let t = chrono::NaiveDate::from_ymd_opt(y as i32, mo, d).filter(|_| (2000..2100).contains(&y))?.and_hms_opt(h, mi, s)?;
        t.and_local_timezone(chrono::Local).earliest().map(|t| t.timestamp_millis())
    };
    for w in runs.windows(2) {
        if let [(_, d), (_, t)] = w {
            if d.len() == 8 && t.len() == 6 {
                if let Some(t) = time(n(&d[..4])?, n(&d[4..6])?, n(&d[6..])?, n(&t[..2])?, n(&t[2..4])?, n(&t[4..])?) {
                    return Some(t);
                }
            }
        }
    }
    for w in runs.windows(6) {
        if w[0].1.len() != 4 || w[1..].iter().any(|(_, x)| x.len() > 2) {
            continue;
        }
        let v: Vec<u32> = w.iter().filter_map(|(_, x)| n(x)).collect();
        let half = name[w[5].0..].trim_start().get(..2).map(str::to_ascii_lowercase);
        let hour = match half.as_deref() {
            Some("pm") if v[3] < 12 => v[3] + 12,
            Some("am") if v[3] == 12 => 0,
            _ => v[3],
        };
        if let Some(t) = time(v[0], v[1], v[2], hour, v[4], v[5]) {
            return Some(t);
        }
    }
    None
}

/// Asks for a folder in Windows' own window. None when it's closed.
pub fn pick_folder(owner: isize) -> Result<Option<PathBuf>> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
    use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
    // The window needs a thread that's set up for it.
    std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let ask = || -> Result<Option<PathBuf>> {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions(d.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            d.SetTitle(windows::core::w!("Pick the folder with your old recordings"))?;
            if let Err(e) = d.Show(Some(HWND(owner as *mut _))) {
                return if e.code().0 as u32 == 0x8007_04C7 { Ok(None) } else { Err(e.into()) };
            }
            let name = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0 as *const _));
            Ok(Some(PathBuf::from(path?)))
        };
        let res = ask();
        CoUninitialize();
        res
    })
    .join()
    .unwrap_or_else(|_| bail!("Windows couldn't show the folders."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn local(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> Option<i64> {
        Some(chrono::Local.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap().timestamp_millis())
    }

    #[test]
    fn times_come_from_the_name() {
        assert_eq!(time_in("clip_2073850_20250607_213045.mp4"), local(2025, 6, 7, 21, 30, 45));
        assert_eq!(time_in("Clip 2073850 20250607 213045 (2).mp4"), local(2025, 6, 7, 21, 30, 45));
        assert_eq!(time_in("The Finals - 2024-12-07 1-23-45 PM.mp4"), local(2024, 12, 7, 13, 23, 45));
        assert_eq!(time_in("The Finals - 2024-12-07 12-03-45 Am.mp4"), local(2024, 12, 7, 0, 3, 45));
        assert_eq!(time_in("The Finals 2025.01.02 - 03.04.05.06.DVR.mp4"), local(2025, 1, 2, 3, 4, 5));
        assert_eq!(time_in("ação 2025-13-40 99-99-99.mp4"), None);
        assert_eq!(time_in("best one yet.mp4"), None);
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join("vshub-import").join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn a_match(started_ms: i64) -> crate::session::Match {
        serde_json::from_value(serde_json::json!({"index": 1, "label": "R1", "started_ms": started_ms, "ended_ms": started_ms + 30_000, "end_kind": null, "events": [], "scoreboards": [], "stats": crate::session::Stats::default()})).unwrap()
    }

    /// The smallest file with a length: a movie header and nothing else.
    fn video(path: &Path, ms: u32, more: usize) {
        let mut mvhd = vec![0u8; 100];
        mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&ms.to_be_bytes());
        let atom = |kind: &[u8], body: &[u8]| [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, [atom(b"moov", &atom(b"mvhd", &mvhd)), atom(b"free", &vec![0; more])].concat()).unwrap();
    }

    #[test]
    fn folders_are_listed_once_and_never_changed() {
        let (rec, old) = (folder("rec"), folder("old"));
        video(&old.join("SWORD").join("clip_1_20250607_213045.mp4"), 30_000, 1);
        video(&old.join("copy").join("clip_1_20250607_213045.mp4"), 30_000, 1);
        video(&old.join("match.mp4"), 600_000, 2);
        std::fs::write(old.join("notes.txt"), "x").unwrap();
        let lib = Library::default();
        lib.open(&rec);
        assert_eq!(lib.add(&old).unwrap(), 2);
        assert_eq!(lib.add(&old).unwrap(), 0);
        assert!(lib.add(&rec).is_err());
        // Short ones first; the list is there again after a restart.
        lib.open(&rec);
        let v = lib.next().unwrap();
        assert_eq!((v.length_ms, group(&v.folder, &v.path).as_str(), lib.waiting()), (30_000, "SWORD", 2));
        assert!(lib.has(&v.path) && !lib.has(&old.join("notes.txt")));
        lib.remove(&old).unwrap();
        assert_eq!((lib.waiting(), lib.view().unwrap().folders.len()), (0, 0));
        assert!(old.join("match.mp4").exists() && old.join("SWORD").join("clip_1_20250607_213045.mp4").exists());
    }

    #[test]
    fn another_name_reads_again_only_what_it_can_help() {
        use crate::{types::Source, session::{Event, EventStatus}};
        let (rec, old) = (folder("names-rec"), folder("names-old"));
        for (n, name) in ["known.mp4", "unknown.mp4", "former.mp4"].iter().enumerate() {
            video(&old.join(name), 30_000, n + 1);
        }
        let lib = Library::default();
        lib.open(&rec);
        lib.add(&old).unwrap();
        lib.set_names(vec![" Former ".into(), "former".into(), "".into()]).unwrap();
        assert_eq!(lib.view().unwrap().names, ["Former"]);
        let store = lib.store().unwrap();
        for v in &mut lib.0.lock().list.videos {
            let name = v.path.file_stem().unwrap().to_string_lossy().into_owned();
            let mut s = Session::new(v.at_ms, if name == "former" { "Former" } else { "P" });
            let mut m = a_match(v.at_ms);
            m.events.push(Event { id: 1, t_ms: v.at_ms + 5_000, kind: EventKind::Elim, detail: Some("X".into()), raw_detail: None, team: None, source: Source::Killfeed, confidence: 0.9, status: EventStatus::Confirmed, weapon: (name != "unknown").then(|| "AKM".into()), range_start_ms: None, user_locked: false, user_who: None });
            s.matches.push(m);
            let s = reports(v, vec![s], "P").remove(0);
            store.save_session(&s).unwrap();
            (v.state, v.reports) = (State::Done, vec![s.id]);
        }
        let waiting = || -> Vec<String> { lib.0.lock().list.videos.iter().filter(|v| v.state == State::Waiting).map(|v| v.path.file_stem().unwrap().to_string_lossy().into_owned()).collect() };
        lib.set_names(vec!["Former".into(), "Other".into()]).unwrap();
        assert_eq!(waiting(), ["unknown"]);
        lib.set_names(vec!["Other".into()]).unwrap();
        assert_eq!(waiting(), ["former", "unknown"]);
    }

    #[test]
    fn the_player_is_the_name_the_kill_feed_shows() {
        use crate::lobby::KillRec;
        let mut s = Session::new(0, "P");
        let mut m = a_match(0);
        for (killer, victim) in [("FormerName", "Foe"), ("Foe", "FORMERNAME"), ("Mate", "Foe")] {
            m.kills.push(KillRec { killer_raw: killer.into(), victim_raw: victim.into(), ..Default::default() });
        }
        s.matches.push(m);
        let s = [s];
        assert_eq!((rows_of(&s, "FormerName#1234"), rows_of(&s, "SomeoneElse")), (2, 0));
    }

    #[test]
    fn a_clip_is_one_moment_even_when_nothing_was_read() {
        let old = folder("one");
        video(&old.join("a.mp4"), 30_000, 1);
        let v = scan(&old, Path::new("")).remove(0);
        let all = reports(&v, Vec::new(), "P");
        assert_eq!(all.len(), 1);
        let f = in_report(&v, &all[0]);
        assert!(is_old(&f.id));
        assert_eq!((f.moments.len(), f.moments[0].moment.from_ms, f.moments[0].moment.to_ms), (1, v.at_ms, v.at_ms + 30_000));
        // Its footage is the video itself, wherever the store is.
        let store = Store { root: PathBuf::from("elsewhere") };
        assert_eq!(store.footage(&all[0])[0].0, v.path);
        let mut s = Session::new(v.at_ms, "P");
        s.mode = Some("Sunnwnv".into());
        assert_eq!(reports(&v, vec![s], "P")[0].mode, None);
    }
}
