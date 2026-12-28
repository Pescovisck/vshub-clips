//! Making room: which recordings go, and which never do.
//!
//! Only the full recording of a match is ever cleared. Its report stays, and so
//! do saved clips and reels, and the player's own videos: those aren't in the
//! chunks folder, the only one this deletes from.
//!
//! <recordings_dir>/kept.json   the matches whose recording is never cleared.
//! It isn't in the reports because those are written from several places at once.

use std::collections::{BTreeSet, HashMap};
use std::fs;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::session::Session;
use crate::store::{Store, write_atomic};

const DAY_MS: i64 = 86_400_000;

/// What clearing by age would delete.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Room {
    pub matches: usize,
    pub bytes: u64,
}

/// Held while the list of kept matches is read, changed and written back.
static KEPT: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// How many reports use each chunk: matches back to back share the one between
/// them.
fn uses(sessions: &[Session]) -> HashMap<String, usize> {
    let mut n = HashMap::new();
    for c in sessions.iter().flat_map(|s| &s.chunks) {
        *n.entry(c.file.clone()).or_default() += 1;
    }
    n
}

impl Store {
    /// The matches whose footage no rule clears. An error when the list is
    /// there but can't be read: then nothing may be cleared, as it isn't known
    /// what to spare.
    pub fn kept(&self) -> Result<BTreeSet<String>> {
        let p = self.root.join("kept.json");
        let text = match fs::read(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
            r => r,
        };
        text.map_err(anyhow::Error::from).and_then(|t| Ok(serde_json::from_slice(&t)?)).with_context(|| format!("the matches you keep, in {}", p.display()))
    }

    pub fn set_kept(&self, id: &str, on: bool) -> Result<()> {
        let _list = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let mut kept = self.kept()?;
        if if on { kept.insert(id.into()) } else { kept.remove(id) } {
            write_atomic(&self.root.join("kept.json"), &serde_json::to_vec(&kept)?)?;
        }
        Ok(())
    }

    /// All reports, the oldest first, and which of them may be cleared: not the
    /// kept ones, nor `live`, the match being played.
    fn clearable(&self, live: Option<&str>) -> Result<(Vec<Session>, Vec<usize>)> {
        let kept = self.kept()?;
        let mut all = self.list_sessions();
        all.sort_by_key(|s| s.started_ms);
        let may = |s: &Session| !s.footage_deleted && !s.chunks.is_empty() && Some(s.id.as_str()) != live && !kept.contains(&s.id);
        let which = (0..all.len()).filter(|i| may(&all[*i])).collect();
        Ok((all, which))
    }

    /// The same, of matches that ended more than `days` ago. 0 days is never.
    fn aged(&self, days: u32, now: i64, live: Option<&str>) -> Result<(Vec<Session>, Vec<usize>)> {
        if days == 0 {
            return Ok(Default::default());
        }
        let (all, mut which) = self.clearable(live)?;
        which.retain(|i| all[*i].ended_ms.is_some_and(|t| t < now - days as i64 * DAY_MS));
        Ok((all, which))
    }

    /// Deletes a match's footage, except what another match uses, and says so
    /// in its report. False when a file is in use: it's tried again next time.
    fn clear_footage(&self, s: &Session, uses: &mut HashMap<String, usize>) -> Result<bool> {
        let own = |c: &&crate::session::ChunkRef| uses.get(&c.file).is_none_or(|n| *n <= 1);
        let mut gone = true;
        for path in s.chunks.iter().filter(own).map(|c| self.chunk_path(&c.file)) {
            gone &= fs::remove_file(&path).is_ok() || !path.exists();
        }
        if !gone {
            log::warn!("footage of {} is in use: cleared later", s.id);
            return Ok(false);
        }
        let spans: Vec<(i64, i64)> = s.chunks.iter().filter(own).map(|c| (c.start_ms, c.end_ms)).collect();
        crate::ownvoice::clear(&self.root, &spans);
        // Read again: it may have been corrected in the meantime.
        let mut now = self.load_session(&s.id)?;
        now.chunks.clear();
        now.footage_deleted = true;
        self.save_session(&now)?;
        for c in &s.chunks {
            uses.entry(c.file.clone()).and_modify(|n| *n = n.saturating_sub(1));
        }
        Ok(true)
    }

    /// What `clear_old` would delete.
    pub fn old_footage(&self, days: u32, now: i64, live: Option<&str>) -> Result<Room> {
        let (all, which) = self.aged(days, now, live)?;
        let mut uses = uses(&all);
        let mut bytes = 0;
        for c in which.iter().flat_map(|i| &all[*i].chunks) {
            let left = uses.entry(c.file.clone()).or_default();
            *left = left.saturating_sub(1);
            if *left == 0 {
                bytes += fs::metadata(self.chunk_path(&c.file)).map_or(0, |m| m.len());
            }
        }
        Ok(Room { matches: which.len(), bytes })
    }

    /// Deletes the footage of matches that ended more than `days` ago. Their
    /// reports stay. Returns which.
    pub fn clear_old(&self, days: u32, now: i64, live: Option<&str>) -> Result<Vec<String>> {
        let (all, which) = self.aged(days, now, live)?;
        let mut uses = uses(&all);
        let mut cleared = Vec::new();
        for s in which.iter().map(|i| &all[*i]) {
            if self.clear_footage(s, &mut uses)? {
                cleared.push(s.id.clone());
            }
        }
        Ok(cleared)
    }

    /// Deletes the footage of the oldest matches until all of it is under
    /// `cap_bytes`. Their reports stay. Returns which.
    pub fn enforce_cap(&self, cap_bytes: u64, live: Option<&str>) -> Result<Vec<String>> {
        let mut cleared = Vec::new();
        if self.footage_bytes() <= cap_bytes {
            return Ok(cleared);
        }
        let (all, which) = self.clearable(live)?;
        let mut uses = uses(&all);
        for s in which.iter().map(|i| &all[*i]) {
            if self.footage_bytes() <= cap_bytes {
                break;
            }
            if self.clear_footage(s, &mut uses)? {
                cleared.push(s.id.clone());
            }
        }
        // Only then: with what's kept over the limit, this would otherwise run
        // every time, and take chunks the recorder hasn't put in a match yet.
        if !cleared.is_empty() {
            self.prune_unreferenced(i64::MAX, None, 0)?;
        }
        Ok(cleared)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::EndKind;
    use std::path::PathBuf;

    const NOW: i64 = 100 * DAY_MS;

    struct Folder(Store, PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.1);
        }
    }
    impl std::ops::Deref for Folder {
        type Target = Store;
        fn deref(&self) -> &Store {
            &self.0
        }
    }

    fn folder(name: &str) -> Folder {
        let d = std::env::temp_dir().join(format!("vshub-cleanup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        Folder(Store::new(&d).unwrap(), d)
    }

    /// A match that ended this many days ago, with these chunks of 1000 bytes.
    fn played(st: &Store, days_ago: i64, files: &[&str]) -> String {
        let end = NOW - days_ago * DAY_MS;
        let mut s = Session::new(end - 600_000, "x");
        s.ended_ms = Some(end);
        s.result = Some(EndKind::Out);
        for f in files {
            fs::write(st.chunk_path(f), [0u8; 1000]).unwrap();
            let c = crate::session::ChunkRef { file: f.to_string(), start_ms: end - 600_000, end_ms: end };
            st.add_chunk(c.clone()).unwrap();
            s.chunks.push(c);
        }
        st.save_session(&s).unwrap();
        s.id
    }

    fn has(st: &Store, f: &str) -> bool {
        st.chunk_path(f).exists()
    }

    #[test]
    fn only_matches_older_than_the_days_lose_their_video() {
        let st = folder("age");
        let (old, new) = (played(&st, 31, &["a.mp4"]), played(&st, 29, &["b.mp4"]));
        assert_eq!(st.clear_old(30, NOW, None).unwrap(), [old.clone()]);
        assert!(!has(&st, "a.mp4") && has(&st, "b.mp4"));
        let report = st.load_session(&old).unwrap();
        assert!(report.footage_deleted && report.result == Some(EndKind::Out), "the report stays");
        assert!(!st.load_session(&new).unwrap().footage_deleted);
        assert!(st.clear_old(30, NOW, None).unwrap().is_empty(), "once");
    }

    #[test]
    fn the_voice_goes_with_the_video() {
        let st = folder("voice");
        let voice = |days: i64, m: i64| st.root.join("voice").join(format!("{}.voice", NOW - days * DAY_MS - m * 60_000));
        played(&st, 31, &["a.mp4"]);
        played(&st, 3, &["b.mp4"]);
        fs::create_dir_all(st.root.join("voice")).unwrap();
        for v in [voice(31, 5), voice(3, 5)] {
            fs::write(v, [0u8; 500]).unwrap();
        }
        let both = st.footage_bytes();
        st.clear_old(30, NOW, None).unwrap();
        assert!(!voice(31, 5).exists() && voice(3, 5).exists());
        assert!(both - st.footage_bytes() >= 1_500, "a video and its voice");
        // Over the limit only because of the voice.
        assert_eq!(st.enforce_cap(1200, None).unwrap().len(), 1);
        assert!(st.footage_bytes() < 500 && !voice(3, 5).exists());
    }

    #[test]
    fn zero_days_is_off() {
        let st = folder("off");
        played(&st, 90, &["a.mp4"]);
        assert!(st.clear_old(0, NOW, None).unwrap().is_empty());
        assert!(has(&st, "a.mp4"));
    }

    #[test]
    fn clips_videos_and_other_files_are_left_alone() {
        let st = folder("mine");
        played(&st, 90, &["a.mp4"]);
        let mine: Vec<PathBuf> = ["clips/c.mp4", "exports/e.mp4", "imported/reads/r.gz", "maps/Seoul/pictures/p.jpg", "mine.mp4"].iter().map(|f| st.root.join(f)).collect();
        for f in &mine {
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, "x").unwrap();
        }
        st.clear_old(1, NOW, None).unwrap();
        st.enforce_cap(0, None).unwrap();
        assert!(mine.iter().all(|f| f.exists()));
    }

    #[test]
    fn a_kept_match_survives_both_rules_until_its_let_go() {
        let st = folder("kept");
        let (kept, other) = (played(&st, 90, &["a.mp4"]), played(&st, 80, &["b.mp4"]));
        st.set_kept(&kept, true).unwrap();
        assert_eq!(st.enforce_cap(10, None).unwrap(), [other]);
        assert!(st.clear_old(30, NOW, None).unwrap().is_empty());
        assert!(has(&st, "a.mp4"));
        st.set_kept(&kept, false).unwrap();
        assert_eq!(st.clear_old(30, NOW, None).unwrap(), [kept]);
    }

    #[test]
    fn a_chunk_shared_with_a_match_that_stays_isnt_deleted() {
        // Matches back to back share the chunk between them.
        let st = folder("shared");
        let kept = played(&st, 90, &["b.mp4", "c.mp4"]);
        played(&st, 91, &["a.mp4", "b.mp4"]);
        st.set_kept(&kept, true).unwrap();
        assert_eq!(st.old_footage(30, NOW, None).unwrap(), Room { matches: 1, bytes: 1000 });
        st.clear_old(30, NOW, None).unwrap();
        assert!(!has(&st, "a.mp4") && has(&st, "b.mp4") && has(&st, "c.mp4"));
        let over = folder("shared-cap");
        played(&over, 9, &["a.mp4", "b.mp4"]);
        played(&over, 8, &["b.mp4", "c.mp4"]);
        assert_eq!(over.enforce_cap(2500, None).unwrap().len(), 1);
        assert!(!has(&over, "a.mp4") && has(&over, "b.mp4") && has(&over, "c.mp4"));
        // Once both go, so does what they shared.
        over.enforce_cap(0, None).unwrap();
        assert!(!has(&over, "b.mp4") && !has(&over, "c.mp4"));
    }

    #[test]
    fn the_match_being_played_is_never_cleared() {
        let st = folder("live");
        let live = played(&st, 90, &["a.mp4"]);
        assert!(st.clear_old(30, NOW, Some(&live)).unwrap().is_empty());
        // One cut off by a crash has no end yet; it gets one when the app starts.
        let mut s = st.load_session(&live).unwrap();
        s.ended_ms = None;
        st.save_session(&s).unwrap();
        assert!(st.clear_old(30, NOW, None).unwrap().is_empty());
        assert!(has(&st, "a.mp4"));
    }

    #[test]
    fn asking_what_would_go_deletes_nothing() {
        let st = folder("ask");
        played(&st, 90, &["a.mp4", "b.mp4"]);
        played(&st, 89, &["b.mp4", "c.mp4"]);
        assert_eq!(st.old_footage(30, NOW, None).unwrap(), Room { matches: 2, bytes: 3000 });
        assert_eq!(st.old_footage(0, NOW, None).unwrap(), Room::default());
        assert!(has(&st, "a.mp4") && has(&st, "b.mp4") && has(&st, "c.mp4"));
    }

    #[test]
    fn nothing_goes_while_the_kept_list_cant_be_read() {
        let st = folder("unread");
        played(&st, 90, &["a.mp4"]);
        fs::write(st.root.join("kept.json"), "not json").unwrap();
        assert!(st.clear_old(30, NOW, None).is_err() && st.enforce_cap(0, None).is_err());
        assert!(st.set_kept("other", true).is_err(), "and it isn't written over");
        assert!(has(&st, "a.mp4"));
    }

    #[test]
    fn a_deleted_match_is_no_longer_kept_and_the_list_shows_which_are() {
        let st = folder("list");
        let (a, b) = (played(&st, 3, &["a.mp4"]), played(&st, 2, &["b.mp4"]));
        st.set_kept(&a, true).unwrap();
        assert_eq!(st.summaries().iter().map(|s| (s.id.clone(), s.kept)).collect::<Vec<_>>(), [(b, false), (a.clone(), true)]);
        st.delete_session(&a).unwrap();
        assert!(st.kept().unwrap().is_empty() && !has(&st, "a.mp4"));
    }
}
