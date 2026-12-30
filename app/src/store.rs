//! On-disk layout and retention.
//!
//! <recordings_dir>/
//!   chunks/<yyyy-mm-dd_hh-mm-ss>.mp4   continuous footage in short chunks
//!   chunks/index.json                  chunk registry (file, start, end)
//!   sessions/<id>.json                 one report per game
//!   diagnostics/<date>/...             optional tuning captures

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;

use crate::company::{company, one_spelling, Company};
use crate::session::{ChunkRef, Session, Stats};
use crate::types::EndKind;

pub fn write_atomic(p: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = p.with_extension("tmp");
    retry_locked(|| fs::write(&tmp, bytes)).with_context(|| format!("write {}", tmp.display()))?;
    retry_locked(|| fs::rename(&tmp, p)).with_context(|| format!("rename to {}", p.display()))?;
    Ok(())
}

/// The recorder adds a chunk to the index within a moment of finishing it. One
/// that still isn't there after this long was left out.
const JUST_FINISHED_MS: i64 = 60_000;

/// Held while the chunk index is read, changed and written back: the recorder
/// and the page's commands do that from different threads.
fn index_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Another process has the file open for a moment: on Windows, antivirus,
/// search indexing and backup or sync tools open a file just after it's
/// written, and a write or rename over it then fails with a sharing
/// violation (os error 32). Those holds last milliseconds to a second or two,
/// so try again for up to ~3 s instead of losing the write.
fn retry_locked<T>(mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut wait = 25u64;
    let mut waited = 0u64;
    loop {
        match f() {
            Err(e) if is_transient_lock(&e) && waited < 3_000 => {
                std::thread::sleep(std::time::Duration::from_millis(wait));
                waited += wait;
                wait = (wait * 2).min(400);
            }
            r => return r,
        }
    }
}

/// ERROR_ACCESS_DENIED (5), ERROR_SHARING_VIOLATION (32), ERROR_LOCK_VIOLATION (33).
fn is_transient_lock(e: &std::io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(5) | Some(32) | Some(33))
}

/// Duration of an MP4 file from its movie header, in ms. None while the file
/// is still being written (no `moov` yet) or isn't an MP4.
pub fn mp4_duration_ms(path: &Path) -> Option<i64> {
    mvhd_duration_ms(&moov(path)?)
}

/// The same, with the width and height the picture is shown at.
pub fn mp4_length_and_size(path: &Path) -> Option<(i64, Option<(u32, u32)>)> {
    let moov = moov(path)?;
    Some((mvhd_duration_ms(&moov)?, tkhd_size(&moov)))
}

/// An MP4 file's movie header, without the box around it.
fn moov(path: &Path) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut pos = 0u64;
    while pos + 8 <= len {
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8]).ok()?;
        let mut size = u32::from_be_bytes(h[0..4].try_into().ok()?) as u64;
        let kind: [u8; 4] = h[4..8].try_into().ok()?;
        let mut header = 8u64;
        if size == 1 {
            f.read_exact(&mut h[8..16]).ok()?;
            size = u64::from_be_bytes(h[8..16].try_into().ok()?);
            header = 16;
        } else if size == 0 {
            size = len - pos;
        }
        if size < header {
            return None;
        }
        if &kind == b"moov" {
            let n = (size - header).min(16 << 20) as usize;
            let mut moov = vec![0u8; n];
            f.read_exact(&mut moov).ok()?;
            return Some(moov);
        }
        pos += size;
    }
    None
}

/// The boxes inside another one: what they are and what they hold.
fn boxes(mut b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let size = u32::from_be_bytes(b.get(..4)?.try_into().ok()?) as usize;
        let (kind, body) = (b.get(4..8)?, b.get(8..size)?);
        b = &b[size..];
        Some((kind, body))
    })
}

/// The size of the first track with a picture: its header ends with it, in
/// 1/65536ths of a pixel.
fn tkhd_size(moov: &[u8]) -> Option<(u32, u32)> {
    let tracks = boxes(moov).filter(|(kind, _)| kind == b"trak");
    tracks.filter_map(|(_, trak)| boxes(trak).find(|(kind, _)| kind == b"tkhd")).find_map(|(_, b)| {
        let side = |end: usize| Some(u32::from_be_bytes(b.get(b.len().checked_sub(end)?..)?.get(..4)?.try_into().ok()?) >> 16);
        Some((side(8)?, side(4)?)).filter(|(w, h)| *w > 0 && *h > 0)
    })
}

fn mvhd_duration_ms(moov: &[u8]) -> Option<i64> {
    let mut i = 0usize;
    while i + 8 <= moov.len() {
        let size = u32::from_be_bytes(moov[i..i + 4].try_into().ok()?) as usize;
        if &moov[i + 4..i + 8] == b"mvhd" {
            let b = moov.get(i + 8..i + size.max(8))?;
            let (scale, dur) = match *b.first()? {
                1 => (u32::from_be_bytes(b.get(20..24)?.try_into().ok()?) as u64, u64::from_be_bytes(b.get(24..32)?.try_into().ok()?)),
                _ => (u32::from_be_bytes(b.get(12..16)?.try_into().ok()?) as u64, u32::from_be_bytes(b.get(16..20)?.try_into().ok()?) as u64),
            };
            return (scale > 0).then(|| (dur * 1000 / scale) as i64);
        }
        if size < 8 {
            return None;
        }
        i += size;
    }
    None
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionSummary {
    pub id: String,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub mode: Option<String>,
    #[serde(default)]
    pub map: Option<String>,
    pub tournament: bool,
    /// A private match (scrim); `mode` is its ruleset.
    #[serde(default)]
    pub private: bool,
    pub result: Option<EndKind>,
    pub matches: usize,
    pub totals: Stats,
    pub footage_deleted: bool,
    pub footage_bytes: u64,
    /// The player keeps its footage: no cleanup takes it (cleanup.rs).
    #[serde(default)]
    pub kept: bool,
    #[serde(default)]
    pub ranked: Option<crate::ranked::Ranked>,
    /// The best moments that still have footage, best first.
    #[serde(default, skip_deserializing)]
    pub moments: Vec<SavedMoment>,
    /// Your build, teammates and opponents.
    #[serde(default, skip_deserializing)]
    pub company: Company,
    /// What went wrong and how often, for the recap of a session.
    #[serde(default, skip_deserializing)]
    pub troubles: Vec<SavedTrouble>,
    /// It was read from a video that's not this app's recording.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub video: Option<crate::import::FromVideo>,
    /// Optional quick rating of how the match felt (1 = rough .. 5 = great).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feeling: Option<u8>,
}

/// A moment, with the footage file and the time in it that show its peak.
#[derive(Debug, Clone, Serialize)]
pub struct SavedMoment {
    #[serde(flatten)]
    pub moment: crate::highlights::Moment,
    pub path: PathBuf,
    pub still_ms: i64,
}

/// How often one kind of thing went wrong, and the worst of them.
#[derive(Debug, Clone, Serialize)]
pub struct SavedTrouble {
    #[serde(flatten)]
    pub trouble: crate::costs::Trouble,
    /// The footage file that shows the worst, and the time in it. None once
    /// the footage is gone.
    pub still: Option<(PathBuf, i64)>,
}

/// A map's pictures and its colour.
#[derive(Debug, Clone, Serialize)]
pub struct MapArt {
    pub images: Vec<PathBuf>,
    pub colour: Option<[u8; 3]>,
}

#[derive(Clone)]
pub struct Store {
    pub root: PathBuf,
}

impl Store {
    pub fn new(root: &Path) -> Result<Self> {
        let s = Self { root: root.to_path_buf() };
        fs::create_dir_all(s.chunks_dir())?;
        fs::create_dir_all(s.sessions_dir())?;
        Ok(s)
    }
    pub fn chunks_dir(&self) -> PathBuf {
        self.root.join("chunks")
    }
    pub fn sessions_dir(&self) -> PathBuf {
        self.root.join("sessions")
    }
    pub fn diagnostics_dir(&self) -> PathBuf {
        self.root.join("diagnostics")
    }
    pub fn chunk_path(&self, file: &str) -> PathBuf {
        self.chunks_dir().join(file)
    }
    /// A game's footage still on disk, in order, with its start and end.
    pub fn footage(&self, s: &Session) -> Vec<(PathBuf, (i64, i64))> {
        let mut v: Vec<_> = s.chunks.iter().map(|c| (self.chunk_path(&c.file), (c.start_ms, c.end_ms))).filter(|(p, _)| p.exists()).collect();
        v.sort_by_key(|(_, t)| t.0);
        v
    }
    /// The game's best moments, best first.
    pub fn moments(&self, s: &Session) -> Vec<SavedMoment> {
        let footage = self.footage(s);
        let spans: Vec<_> = footage.iter().map(|(_, t)| *t).collect();
        crate::highlights::moments(s, &spans)
            .into_iter()
            .filter_map(|moment| {
                let peak = moment.peak_ms();
                let (path, (start, _)) = footage.iter().find(|(_, (a, b))| peak >= *a && peak <= *b)?;
                Some(SavedMoment { path: path.clone(), still_ms: peak - start, moment })
            })
            .collect()
    }
    /// What went wrong in a game, with the footage of the worst of each kind.
    fn troubles(&self, s: &Session) -> Vec<SavedTrouble> {
        let found = crate::costs::troubles(s);
        let footage = if found.is_empty() { Vec::new() } else { self.footage(s) };
        found
            .into_iter()
            .map(|trouble| {
                let at = trouble.worst.at[0];
                let still = footage.iter().find(|(_, (a, b))| (*a..=*b).contains(&at)).map(|(path, (start, _))| (path.clone(), at - start));
                SavedTrouble { trouble, still }
            })
            .collect()
    }
    /// What's known about each map, one folder per map (kept when footage
    /// goes): its colour, and pictures of it in `pictures`.
    pub fn maps_dir(&self) -> PathBuf {
        self.root.join("maps")
    }
    /// Map name -> its pictures and colour. The loading screens that versions
    /// before 0.3.3 kept in the map's folder have the game's interface on
    /// them, so they aren't shown. A map without pictures here gets the one
    /// that comes with the app (MAP_PICTURE in ui/app.js).
    pub fn map_art(&self) -> std::collections::BTreeMap<String, MapArt> {
        let mut out = std::collections::BTreeMap::new();
        let Ok(rd) = fs::read_dir(self.maps_dir()) else { return out };
        for d in rd.flatten().filter(|e| e.path().is_dir()) {
            let mut files: Vec<PathBuf> = fs::read_dir(d.path().join("pictures")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| ["jpg", "jpeg", "png", "webp"].iter().any(|k| x.eq_ignore_ascii_case(k)))).collect();
            files.sort();
            let colour = fs::read_to_string(d.path().join("colour.json")).ok().and_then(|t| serde_json::from_str(&t).ok());
            if !files.is_empty() || colour.is_some() {
                out.insert(d.file_name().to_string_lossy().to_string(), MapArt { images: files, colour });
            }
        }
        out
    }

    // ------------------------------------------------------------ chunks

    pub fn load_chunks(&self) -> Vec<ChunkRef> {
        let p = self.chunks_dir().join("index.json");
        let mut v: Vec<ChunkRef> = fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        v.retain(|c| self.chunk_path(&c.file).exists());
        v.sort_by_key(|c| c.start_ms);
        v
    }

    fn save_chunks(&self, v: &[ChunkRef]) -> Result<()> {
        write_atomic(&self.chunks_dir().join("index.json"), serde_json::to_string(v)?.as_bytes())
    }

    pub fn add_chunk(&self, c: ChunkRef) -> Result<()> {
        let _index = index_lock();
        let mut v = self.load_chunks();
        v.retain(|x| x.file != c.file);
        v.push(c);
        v.sort_by_key(|c| c.start_ms);
        self.save_chunks(&v)
    }

    /// Put finished chunk files that are missing from the index back in it.
    /// A chunk drops out of the index when writing the index fails (another
    /// program holding it); its footage was then never attached to its game
    /// and later deleted as a stray. Times come from the file: it ends when it
    /// was last written, and starts its duration before that. Files still
    /// being written have no movie header yet and are left alone.
    pub fn reindex_strays(&self) -> Result<Vec<ChunkRef>> {
        self.reindex_strays_until(i64::MAX)
    }

    /// The same, leaving out files finished after `until`. While recording, a
    /// chunk is on disk a moment before the recorder adds it to the index
    /// itself, with its exact times: that one isn't missing.
    fn reindex_strays_until(&self, until: i64) -> Result<Vec<ChunkRef>> {
        let _index = index_lock();
        let mut v = self.load_chunks();
        let known: std::collections::HashSet<String> = v.iter().map(|c| c.file.clone()).collect();
        let mut found = Vec::new();
        if let Ok(rd) = fs::read_dir(self.chunks_dir()) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if !name.ends_with(".mp4") || known.contains(&name) {
                    continue;
                }
                let Some(dur) = mp4_duration_ms(&e.path()) else { continue };
                let Some(end_ms) = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64) else {
                    continue;
                };
                if end_ms > until {
                    continue;
                }
                found.push(ChunkRef { file: name, start_ms: end_ms - dur, end_ms });
            }
        }
        if !found.is_empty() {
            for c in &found {
                log::info!("chunk {} was missing from the index: added back", c.file);
            }
            v.extend(found.iter().cloned());
            v.sort_by_key(|c| c.start_ms);
            self.save_chunks(&v)?;
        }
        Ok(found)
    }

    /// Attach footage that is on disk but missing from finished reports
    /// (chunks put back in the index after the report was saved).
    pub fn heal_attachments(&self) -> Vec<String> {
        let mut changed = Vec::new();
        for mut s in self.list_sessions() {
            if s.ended_ms.is_some() && self.attach_chunks(&mut s) && self.save_session(&s).is_ok() {
                changed.push(s.id);
            }
        }
        changed
    }

    // ---------------------------------------------------------- sessions

    pub fn session_path(&self, id: &str) -> PathBuf {
        self.sessions_dir().join(format!("{}.json", sanitize_id(id)))
    }

    pub fn save_session(&self, s: &Session) -> Result<()> {
        write_atomic(&self.session_path(&s.id), serde_json::to_string_pretty(s)?.as_bytes())
    }

    pub fn load_session(&self, id: &str) -> Result<Session> {
        let txt = fs::read_to_string(self.session_path(id))?;
        Ok(serde_json::from_str(&txt)?)
    }

    pub fn list_sessions(&self) -> Vec<Session> {
        let mut out = Vec::new();
        if let Ok(rd) = fs::read_dir(self.sessions_dir()) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().map(|x| x == "json").unwrap_or(false) {
                    if let Ok(s) = fs::read_to_string(&p).map_err(anyhow::Error::from).and_then(|t| Ok(serde_json::from_str::<Session>(&t)?)) {
                        out.push(s);
                    }
                }
            }
        }
        out.sort_by_key(|s| std::cmp::Reverse(s.started_ms));
        out
    }

    pub fn summaries(&self) -> Vec<SessionSummary> {
        self.summaries_with(Vec::new())
    }

    /// The same with matches from elsewhere among them.
    pub fn summaries_with(&self, more: Vec<SessionSummary>) -> Vec<SessionSummary> {
        let mut all: Vec<SessionSummary> = self.list_sessions().iter().map(|s| self.summary(s)).chain(more).collect();
        let kept = self.kept().unwrap_or_default();
        all.iter_mut().for_each(|s| s.kept = kept.contains(&s.id));
        let mut companies: Vec<Company> = all.iter_mut().map(|s| std::mem::take(&mut s.company)).collect();
        one_spelling(&mut companies);
        all.iter_mut().zip(companies).for_each(|(s, c)| s.company = c);
        all.sort_by_key(|s| std::cmp::Reverse(s.started_ms));
        all
    }

    pub fn summary(&self, s: &Session) -> SessionSummary {
        SessionSummary {
            moments: self.moments(s),
            company: company(s),
            troubles: self.troubles(s),
            id: s.id.clone(),
            started_ms: s.started_ms,
            ended_ms: s.ended_ms,
            mode: s.mode.clone(),
            map: s.map.clone(),
            tournament: s.tournament,
            private: s.private,
            result: s.result,
            matches: s.matches.len(),
            totals: s.totals.clone(),
            footage_deleted: s.footage_deleted,
            footage_bytes: s.chunks.iter().filter_map(|c| fs::metadata(self.chunk_path(&c.file)).ok()).map(|m| m.len()).sum(),
            kept: false,
            ranked: s.ranked.clone(),
            video: None,
            feeling: s.feeling,
        }
    }

    /// When each finished match was, without reading the rest of it.
    pub fn spans(&self) -> Vec<(i64, i64)> {
        #[derive(serde::Deserialize)]
        struct Times {
            started_ms: i64,
            ended_ms: Option<i64>,
        }
        let files = fs::read_dir(self.sessions_dir()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json"));
        files.filter_map(|p| serde_json::from_slice::<Times>(&fs::read(p).ok()?).ok()).filter_map(|t| Some((t.started_ms, t.ended_ms?))).collect()
    }

    /// Attach every registered chunk overlapping the session's footage window.
    /// Returns true if anything changed.
    pub fn attach_chunks(&self, s: &mut Session) -> bool {
        if s.footage_deleted {
            return false;
        }
        let (a, b) = s.footage_window();
        let mut changed = false;
        for c in self.load_chunks() {
            if c.end_ms >= a && c.start_ms <= b && !s.chunks.iter().any(|x| x.file == c.file) {
                s.chunks.push(c);
                changed = true;
            }
        }
        s.chunks.sort_by_key(|c| c.start_ms);
        changed
    }

    /// Times the app was running, as merged [start, end] spans. Ranked healing
    /// uses it to prove no game was missed between two ranked games.
    pub fn coverage(&self) -> Vec<(i64, i64)> {
        fs::read_to_string(self.root.join("coverage.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    /// Extend the current coverage span to `now` (or start a new one).
    pub fn mark_coverage(&self, now: i64) {
        let mut v = self.coverage();
        match v.last_mut() {
            Some(last) if now - last.1 <= crate::ranked::COVERAGE_SLACK_MS && now >= last.0 => last.1 = now,
            _ => v.push((now, now)),
        }
        v.retain(|s| now - s.1 < 90 * 86_400_000);
        if let Ok(b) = serde_json::to_vec(&v) {
            let _ = write_atomic(&self.root.join("coverage.json"), &b);
        }
    }
    /// Ranked history (outlives reports and footage), refreshed from the reports.
    pub fn ranked_history(&self) -> Vec<crate::ranked::HistoryEntry> {
        let path = self.root.join("ranked_history.json");
        let saved: Vec<crate::ranked::HistoryEntry> = fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let merged = crate::ranked::merge_history(saved.clone(), &self.list_sessions());
        if merged != saved && !merged.is_empty() {
            if let Ok(b) = serde_json::to_vec_pretty(&merged) {
                let _ = write_atomic(&path, &b);
            }
        }
        merged
    }

    /// Menu rank-score readings (time, RS within division).
    pub fn menu_rs(&self) -> Vec<(i64, i32)> {
        fs::read_to_string(self.root.join("menu_rs.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    pub fn add_menu_rs(&self, t: i64, within: i32) {
        let mut v = self.menu_rs();
        v.push((t, within));
        v.retain(|x| t - x.0 < 180 * 86_400_000);
        if let Ok(b) = serde_json::to_vec(&v) {
            let _ = write_atomic(&self.root.join("menu_rs.json"), &b);
        }
    }

    /// Cross-check ranked games and save any that changed.
    pub fn heal_ranked(&self) -> Vec<String> {
        let mut all = self.list_sessions();
        let before: Vec<Option<crate::ranked::Ranked>> = all.iter().map(|s| s.ranked.clone()).collect();
        crate::ranked::apply_menu_readings(&mut all, &self.menu_rs());
        let menu_changed: Vec<String> = all.iter().zip(&before).filter(|(s, b)| s.ranked != **b).map(|(s, _)| s.id.clone()).collect();
        let mut changed = crate::ranked::heal(&mut all, &self.coverage());
        changed.extend(menu_changed);
        changed.sort();
        changed.dedup();
        // The later ones first: if saving stops halfway through a split, the
        // first game still ends where both did and it's done again next time.
        for s in all.iter().rev().filter(|s| changed.contains(&s.id)) {
            let _ = self.save_session(s);
        }
        let _ = self.ranked_history();
        changed
    }

    /// Take apart two games that were joined by mistake, from what was set
    /// aside when they were (see `session::split_joined`). Returns the ids of
    /// both; the caller rebuilds and saves them.
    fn split_wrong_joins(&self, all: &mut Vec<Session>) -> Vec<String> {
        let read = |p: &Path| fs::read_to_string(p).ok().and_then(|t| serde_json::from_str::<Session>(&t).ok());
        let mut changed = Vec::new();
        let Ok(dir) = fs::read_dir(self.root.join("backups").join("echoes")) else { return changed };
        for second in dir.flatten().filter_map(|f| read(&f.path())) {
            let Some(k) = all.iter().position(|s| s.started_ms < second.started_ms && s.ended_ms == second.ended_ms) else { continue };
            // The first game as it was when the other was joined to it.
            let before = self.root.join("backups").join("logic-v0").join(format!("{}.json", sanitize_id(&all[k].id)));
            let Some((a, b)) = read(&before).and_then(|first| crate::session::split_joined(&all[k], &first, &second)) else { continue };
            log::info!("report {} was two games: {} is on its own again", a.id, b.id);
            changed.extend([a.id.clone(), b.id.clone()]);
            all[k] = a;
            all.retain(|s| s.id != b.id);
            all.push(b);
        }
        all.sort_by_key(|s| s.started_ms);
        changed
    }

    /// Self-healing for saved reports, run at startup and after each save:
    /// * a "game" that was only the previous game's results screens is folded
    ///   back into it, and the rest of a game split off by a misread result is
    ///   joined back on (the extra file moved to backups/echoes);
    /// * two games joined by mistake before 0.11.1 are taken apart again;
    /// * reports processed by older logic are rebuilt with the current logic
    ///   (the original copied to backups/logic-v<N> first).
    /// Returns the ids of reports that changed.
    pub fn upgrade_sessions(&self) -> Vec<String> {
        use crate::session::{absorb_echo, is_continuation, is_empty_game, is_results_echo, merge_continuation, LOGIC_VERSION};
        let mut all = self.list_sessions();
        all.sort_by_key(|s| s.started_ms);
        let mut changed = self.split_wrong_joins(&mut all);
        let mut echoes: Vec<String> = Vec::new();
        let mut last_kept: Option<usize> = None;
        for i in 0..all.len() {
            if is_empty_game(&all[i]) {
                log::info!("report {} had nothing in it: set aside", all[i].id);
                echoes.push(all[i].id.clone());
                continue;
            }
            if let Some(k) = last_kept {
                if is_results_echo(&all[k], &all[i]) {
                    let echo = all[i].clone();
                    absorb_echo(&mut all[k], &echo);
                    log::info!("report {} was the results screens of {}: folded in", echo.id, all[k].id);
                    echoes.push(echo.id);
                    changed.push(all[k].id.clone());
                    all[k].logic = 0;
                    continue;
                }
                if is_continuation(&all[k], &all[i]) {
                    let rest = all[i].clone();
                    merge_continuation(&mut all[k], &rest);
                    log::info!("report {} was the rest of {} (split by a misread result): joined", rest.id, all[k].id);
                    echoes.push(rest.id);
                    changed.push(all[k].id.clone());
                    all[k].logic = 0;
                    continue;
                }
            }
            last_kept = Some(i);
        }
        for id in &echoes {
            let dir = self.root.join("backups").join("echoes");
            if fs::create_dir_all(&dir).is_ok() && fs::rename(self.session_path(id), dir.join(format!("{}.json", sanitize_id(id)))).is_err() {
                log::warn!("couldn't move {id} to backups");
            }
        }
        for s in all.iter_mut().filter(|s| !echoes.contains(&s.id) && s.ended_ms.is_some() && s.logic < LOGIC_VERSION) {
            let dir = self.root.join("backups").join(format!("logic-v{}", s.logic));
            let backup = dir.join(format!("{}.json", sanitize_id(&s.id)));
            if !backup.exists() {
                let _ = fs::create_dir_all(&dir);
                let _ = fs::copy(self.session_path(&s.id), &backup);
            }
            // One report the new logic can't take must not stop the others, or
            // the app from opening: it stays as it was.
            let mut new = s.clone();
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| new.recompute())) {
                Ok(()) => *s = new,
                Err(_) => {
                    log::error!("report {} couldn't be rebuilt: left as it was", s.id);
                    continue;
                }
            }
            s.logic = LOGIC_VERSION;
            changed.push(s.id.clone());
        }
        changed.sort();
        changed.dedup();
        // The later ones first: if saving stops halfway through a split, the
        // first game still ends where both did and it's done again next time.
        for s in all.iter().rev().filter(|s| changed.contains(&s.id)) {
            if let Err(e) = self.save_session(s) {
                log::warn!("saving rebuilt report {}: {e:#}", s.id);
            }
        }
        changed
    }

    /// Remove a report file only (footage is left to retention).
    pub fn delete_session_file(&self, id: &str) -> Result<()> {
        let p = self.session_path(id);
        if p.exists() {
            fs::remove_file(p)?;
        }
        Ok(())
    }

    pub fn delete_session(&self, id: &str) -> Result<()> {
        let _ = fs::remove_file(self.session_path(id));
        if let Err(e) = self.set_kept(id, false) {
            log::warn!("{e:#}");
        }
        self.prune_unreferenced(i64::MAX, None, 0)?;
        Ok(())
    }

    /// Delete chunks not referenced by any session, that ended before
    /// `now - keep_ms` and don't overlap `protect` (the live session window).
    pub fn prune_unreferenced(&self, now: i64, protect: Option<(i64, i64)>, keep_ms: i64) -> Result<usize> {
        // Finished chunks missing from the index go back in first, so the
        // ones inside a game are kept and attached instead of deleted.
        let at = if now == i64::MAX { crate::clock::now_ms() } else { now };
        match self.reindex_strays_until(at - JUST_FINISHED_MS) {
            Ok(found) if !found.is_empty() => {
                for id in self.heal_attachments() {
                    log::info!("report {id}: missing footage attached");
                }
            }
            Ok(_) => {}
            Err(e) => log::warn!("re-indexing chunks: {e:#}"),
        }
        let _index = index_lock();
        let sessions = self.list_sessions();
        let referenced: std::collections::HashSet<String> = sessions.iter().flat_map(|s| s.chunks.iter().map(|c| c.file.clone())).collect();
        let mut chunks = self.load_chunks();
        let mut removed = 0;
        chunks.retain(|c| {
            let protected = protect.map(|(a, b)| c.end_ms >= a && c.start_ms <= b).unwrap_or(false);
            let old = now == i64::MAX || c.end_ms < now - keep_ms;
            if !referenced.contains(&c.file) && !protected && old {
                if fs::remove_file(self.chunk_path(&c.file)).is_ok() || !self.chunk_path(&c.file).exists() {
                    removed += 1;
                    return false;
                }
            }
            true
        });
        self.save_chunks(&chunks)?;
        // The voice that goes with them, and with any chunk not in the index yet.
        let spans: Vec<(i64, i64)> = chunks.iter().map(|c| (c.start_ms, c.end_ms)).chain(sessions.iter().flat_map(|s| s.chunks.iter().map(|c| (c.start_ms, c.end_ms)))).chain(protect).collect();
        crate::ownvoice::prune(&self.root, &spans, at);
        // Stray mp4s that never made it into the index (e.g. after a crash) and are old.
        // Finished ones were put back in the index above; what's left is
        // unreadable (no movie header): a crash mid-chunk.
        if let Ok(rd) = fs::read_dir(self.chunks_dir()) {
            let known: std::collections::HashSet<String> = chunks.iter().map(|c| c.file.clone()).collect();
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.ends_with(".mp4") && !known.contains(&name) && !referenced.contains(&name) && mp4_duration_ms(&e.path()).is_none() {
                    let age = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).map(|d| d.as_secs()).unwrap_or(0);
                    if age > 3600 {
                        let _ = fs::remove_file(e.path());
                        removed += 1;
                    }
                }
            }
        }
        Ok(removed)
    }

    /// Bytes used by all chunks, and the voice kept with them.
    pub fn footage_bytes(&self) -> u64 {
        let voice = crate::ownvoice::bytes(&self.root);
        voice + fs::read_dir(self.chunks_dir())
            .map(|rd| rd.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum())
            .unwrap_or(0)
    }
}

pub fn sanitize_id(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_comes_from_the_track_with_a_picture() {
        let boxed = |kind: &[u8], body: &[u8]| [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat();
        let trak = |w: u32, h: u32| {
            let mut head = vec![0u8; 84];
            head[76..80].copy_from_slice(&(w << 16).to_be_bytes());
            head[80..84].copy_from_slice(&(h << 16).to_be_bytes());
            boxed(b"trak", &boxed(b"tkhd", &head))
        };
        // Sound has no size.
        let moov = [boxed(b"mvhd", &[0; 100]), trak(0, 0), trak(1080, 1920)].concat();
        assert_eq!(tkhd_size(&moov), Some((1080, 1920)));
        assert_eq!(tkhd_size(&trak(0, 0)), None);
        assert_eq!(tkhd_size(&moov[..moov.len() - 4]), None);
        assert_eq!(tkhd_size(b"\0\0\0\x02trak"), None);
    }

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("finals_store_test_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    /// A minimal finished MP4: ftyp, mdat, then moov with a v0 mvhd.
    fn fake_mp4(duration_ms: u32) -> Vec<u8> {
        let mut b = Vec::new();
        let boxed = |kind: &[u8], body: &[u8]| {
            let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
            v.extend_from_slice(kind);
            v.extend_from_slice(body);
            v
        };
        b.extend(boxed(b"ftyp", b"isom\0\0\0\0"));
        b.extend(boxed(b"mdat", &[0u8; 5000]));
        let mut mvhd = vec![0u8; 100];
        mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&duration_ms.to_be_bytes());
        b.extend(boxed(b"moov", &boxed(b"mvhd", &mvhd)));
        b
    }

    #[test]
    fn mp4_duration_from_movie_header() {
        let d = tmpdir("dur");
        fs::create_dir_all(&d).unwrap();
        let p = d.join("a.mp4");
        fs::write(&p, fake_mp4(120_000)).unwrap();
        assert_eq!(mp4_duration_ms(&p), Some(120_000));
        // Still being written: no moov yet.
        let mut partial = fake_mp4(120_000);
        partial.truncate(5_100);
        fs::write(&p, partial).unwrap();
        assert_eq!(mp4_duration_ms(&p), None);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn games_joined_by_mistake_are_two_again_after_the_upgrade() {
        let d = tmpdir("joined");
        let st = Store::new(&d).unwrap();
        let game = |start: i64, end: i64, marks: Vec<(i64, u32)>| {
            let mut s = Session::new(start, "El-Cascadero");
            s.mode = Some("Quick Cash".into());
            s.ended_ms = Some(end);
            s.result = Some(EndKind::Out);
            s.clock_marks = marks;
            let mut m: crate::session::Match = serde_json::from_value(serde_json::json!({
                "index": 1, "label": "Match 1", "started_ms": start, "ended_ms": end, "end_kind": "out", "events": [], "scoreboards": [], "stats": Stats::default()
            }))
            .unwrap();
            m.own_wipes = vec![start + 100_000];
            s.matches.push(m);
            s
        };
        let a = game(0, 1_115_000, vec![(72_000, 1078), (1_067_000, 84)]);
        let b = game(1_249_000, 2_028_000, vec![(1_254_000, 13), (1_290_000, 1072)]);
        let mut joined = a.clone();
        crate::session::merge_continuation(&mut joined, &b);
        st.save_session(&joined).unwrap();
        for (dir, s) in [("logic-v0", &a), ("echoes", &b)] {
            let dir = d.join("backups").join(dir);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(format!("{}.json", s.id)), serde_json::to_string(s).unwrap()).unwrap();
        }
        assert_eq!(st.upgrade_sessions().len(), 2);
        let mut all = st.list_sessions();
        all.reverse();
        assert_eq!(all.iter().map(|s| (s.id.clone(), s.ended_ms, s.matches[0].own_wipes.clone())).collect::<Vec<_>>(), [
            (a.id.clone(), a.ended_ms, vec![100_000]),
            (b.id.clone(), b.ended_ms, vec![1_349_000]),
        ]);
        assert!(st.upgrade_sessions().is_empty(), "and stay two");
        // A game deleted afterwards doesn't come back.
        st.delete_session(&b.id).unwrap();
        assert!(st.upgrade_sessions().is_empty() && st.list_sessions().len() == 1);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn unindexed_chunks_are_put_back_and_attached_not_deleted() {
        let d = tmpdir("stray");
        let st = Store::new(&d).unwrap();
        // A chunk whose index write failed: on disk, not in index.json.
        let f = "2026-12-12_00-28-46-516.mp4";
        fs::write(st.chunk_path(f), fake_mp4(120_000)).unwrap();
        let end = fs::metadata(st.chunk_path(f)).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        // Its game was saved without it.
        let mut s = Session::new(end - 300_000, "x");
        s.ended_ms = Some(end + 60_000);
        st.save_session(&s).unwrap();
        // Pruning (an hour later) re-indexes it and attaches it to its game
        // instead of deleting it as a stray.
        st.prune_unreferenced(end + 3_600_000, None, 60_000).unwrap();
        assert!(st.chunk_path(f).exists());
        let idx = st.load_chunks();
        assert_eq!(idx.len(), 1);
        assert_eq!((idx[0].start_ms, idx[0].end_ms), (end - 120_000, end));
        assert_eq!(st.load_session(&s.id).unwrap().chunks.len(), 1);
        assert!(st.heal_attachments().is_empty());
        // A stray outside any game still goes with the rolling buffer.
        let g = "2026-12-12_09-00-00-000.mp4";
        fs::write(st.chunk_path(g), fake_mp4(30_000)).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(86_400);
        fs::OpenOptions::new().write(true).open(st.chunk_path(g)).unwrap().set_modified(later).unwrap();
        st.prune_unreferenced(end + 2 * 86_400_000, None, 60_000).unwrap();
        assert!(!st.chunk_path(g).exists());
        assert!(st.chunk_path(f).exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// First match recorded with VSHUB Clips, 2026-12-25: a very short chunk
    /// was "missing from the index" only because the recorder hadn't got to
    /// adding it yet.
    #[test]
    fn a_chunk_just_finished_is_not_missing() {
        let d = tmpdir("fresh");
        let st = Store::new(&d).unwrap();
        let f = "2026-12-25_03-10-00-000.mp4";
        fs::write(st.chunk_path(f), fake_mp4(2_000)).unwrap();
        let end = fs::metadata(st.chunk_path(f)).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        st.prune_unreferenced(end + 1_000, None, 4 * 60_000).unwrap();
        assert!(st.load_chunks().is_empty(), "left to the recorder");
        assert!(st.chunk_path(f).exists());
        st.add_chunk(ChunkRef { file: f.into(), start_ms: end - 2_010, end_ms: end - 10 }).unwrap();
        st.prune_unreferenced(end + 120_000, None, 4 * 60_000).unwrap();
        let idx = st.load_chunks();
        assert_eq!((idx.len(), idx[0].end_ms), (1, end - 10), "with the recorder's own times");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn attach_prune_and_cap() {
        let d = tmpdir("a");
        let st = Store::new(&d).unwrap();
        for (i, (a, b)) in [(0, 120_000), (120_000, 240_000), (240_000, 360_000), (1_000_000, 1_120_000)].iter().enumerate() {
            let f = format!("c{i}.mp4");
            fs::write(st.chunk_path(&f), vec![0u8; 1000]).unwrap();
            st.add_chunk(ChunkRef { file: f, start_ms: *a, end_ms: *b }).unwrap();
        }
        let mut s = Session::new(150_000, "x");
        s.ended_ms = Some(250_000);
        assert!(st.attach_chunks(&mut s));
        assert_eq!(s.chunks.len(), 3);
        st.save_session(&s).unwrap();
        // c3 is unreferenced and old -> pruned
        let removed = st.prune_unreferenced(2_000_000, None, 60_000).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(st.load_chunks().len(), 3);
        // cap below usage deletes footage but keeps the report
        let del = st.enforce_cap(10, None).unwrap();
        assert_eq!(del, vec![s.id.clone()]);
        let s2 = st.load_session(&s.id).unwrap();
        assert!(s2.footage_deleted);
        assert!(st.load_chunks().is_empty());
        let _ = fs::remove_dir_all(&d);
    }
}
