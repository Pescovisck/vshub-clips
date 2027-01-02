//! Old recordings: folders of videos made before this app, by any recorder.
//! They are read in the background like a match being played, and what is found
//! in them goes to `<recordings>\imported`. The videos themselves stay where
//! they are: nothing here writes to, moves or deletes one. Full matches go with
//! your own matches, clips are only for highlights (see `bucket`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::bucket::{self, Bucket, Said, Sign};
use crate::crew::{Costs, Crew, Kind, Work};
use crate::highlights;
use crate::hud::HudProfile;
use crate::netread::NetReader;
use crate::oldfeed::{self, Feed};
use crate::othername;
use crate::ownrows;
use crate::session::{ChunkRef, Event, EventKind, EventStatus, Match, Session};
use crate::store::{self, SavedMoment, SessionSummary, Store};
use crate::types::{Observation, Source};
use crate::vod::{self, Analysis};

/// Raised when more can be made of what was read: quick, the videos aren't
/// gone through again.
const VERSION: u32 = 5;
/// Raised when the videos have to be read again.
const READS: u32 = 1;
/// Raised when the graphics card reads better than it did: the videos are read
/// again on PCs that have a fast one.
const CARD: u32 = 1;
/// A video up to this long was cut around something: it is one moment. Even
/// a match joined just before its end takes longer.
pub const CLIP_MS: i64 = 180_000;
/// Readers for one long video. Getting going and the last part to finish leave
/// readers waiting, so it's better to have more videos at once than parts.
const PARTS: usize = 3;
/// What the player said about an elim is about the one this near.
const FIX_NEAR_MS: i64 = 1_200;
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
    /// `READS` of what's kept in `reads`; 0: nothing is.
    #[serde(default)]
    pub reads: u32,
    /// `CARD` when the graphics card read it; 0: Windows did.
    #[serde(default)]
    pub card: u32,
    /// The name it seems to have been played under, when it's an unknown one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixes: Vec<Fix>,
    /// Where the player put it, if not where it was sorted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved: Option<Bucket>,
    /// What the player said about its matches, by report.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub said: BTreeMap<String, Said>,
    /// The reports of what's in it.
    #[serde(default)]
    pub reports: Vec<String>,
}

/// What the player said about an elim, or another event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fix {
    /// Into the video.
    pub at_ms: i64,
    /// There is one here, or there isn't.
    pub real: bool,
    #[serde(default = "an_elim", skip_serializing_if = "is_elim")]
    pub kind: EventKind,
    /// The other player.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
}

fn an_elim() -> EventKind {
    EventKind::Elim
}

fn is_elim(k: &EventKind) -> bool {
    *k == EventKind::Elim
}

/// Everything read in a video, kept so it's only gone through once.
#[derive(Serialize, Deserialize)]
struct Kept {
    feed: Option<Feed>,
    last_t: i64,
    observations: Vec<Observation>,
}

impl Video {
    fn is_clip(&self) -> bool {
        self.length_ms <= CLIP_MS
    }
    fn kind(&self) -> Kind {
        if self.is_clip() { Kind::Clip } else { Kind::Match }
    }
    /// The videos that were read once are only gone through.
    fn work(&self, left_ms: i64, readers: usize) -> Work {
        const AGAIN_MS: i64 = 1_000;
        if self.reads == READS { Work { kind: None, ms: AGAIN_MS, readers: 1 } } else { Work { kind: Some(self.kind()), ms: left_ms, readers } }
    }
    fn turn(&self) -> (bool, i64, i64) {
        (self.reads != READS, self.length_ms, self.at_ms)
    }
    /// How many readers it can use.
    fn readers(&self) -> usize {
        if self.is_clip() || self.reads == READS { 1 } else { ((self.length_ms / vod::PART_MS) as usize).clamp(1, PARTS) }
    }
    fn name(&self) -> String {
        self.path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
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
    /// Names the player said aren't theirs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    not_names: Vec<String>,
    /// The `CARD` this PC's graphics card was last tried with.
    #[serde(default)]
    card: u32,
    /// How fast videos were read before.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    costs: Costs,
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
    pub elims: Vec<Elim>,
    /// It's one of your matches, not only highlights.
    pub is_match: bool,
    /// It's already there: recorded by this app too, or in another video.
    pub twin: Option<Twin>,
    /// How it went. `video` says what of it counts.
    pub summary: SessionSummary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Twin {
    Recorded,
    Video,
}

/// Where a match came from, if not from this app's recording.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FromVideo {
    pub id: String,
    pub name: String,
    /// In your win rate, K/D and the rest. Not when the end wasn't seen: then
    /// it may be part of a match.
    pub counts: bool,
    /// What you said about it.
    pub said: Said,
}

/// What's in a video, as it's shown.
#[derive(Clone)]
struct Made {
    bucket: Bucket,
    /// Without the player.
    sorted: Bucket,
    signs: Vec<Sign>,
    found: Vec<Found>,
}

/// One of your elims, for the player to check.
#[derive(Debug, Clone, Serialize)]
pub struct Elim {
    pub at_ms: i64,
    pub weapon: Option<String>,
    pub who: Option<String>,
    /// Read well, or said by the player.
    pub sure: bool,
    /// The player took it out.
    pub gone: bool,
}

#[derive(Debug, Serialize)]
pub struct VideoView {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    /// The folder that was added.
    pub folder: PathBuf,
    /// The subfolder it's in, or the added folder's own name.
    pub group: String,
    pub at_ms: i64,
    pub length_ms: i64,
    pub clip: bool,
    pub state: State,
    pub error: Option<String>,
    /// Once it was read.
    pub bucket: Option<Bucket>,
    /// What it was sorted by.
    pub signs: Vec<Sign>,
    /// The player put it there.
    pub moved: bool,
    pub found: Vec<Found>,
}

#[derive(Debug, Serialize)]
pub struct View {
    pub folders: Vec<PathBuf>,
    pub paused: bool,
    pub names: Vec<String>,
    /// Names some videos seem to have been played under, for the player to
    /// say, and in how many.
    pub maybe: Vec<(String, usize)>,
    pub videos: Vec<VideoView>,
}

#[derive(Default)]
struct Inner {
    root: PathBuf,
    list: List,
    made: HashMap<String, Made>,
    /// Being read now.
    busy: HashSet<String>,
    /// To be gone through again, out of sight: the player's videos were read,
    /// and what was found in them is there until something better is.
    again: HashSet<String>,
}

#[derive(Default)]
pub struct Library(Mutex<Inner>, pub Crew);

impl Library {
    /// Uses the list kept in this recordings folder.
    pub fn open(&self, recordings: &Path) {
        let root = recordings.join("imported");
        let mut list: List = std::fs::read_to_string(root.join("videos.json")).ok().and_then(|t| serde_json::from_str(&t).map_err(|e| log::warn!("old recordings: {e}")).ok()).unwrap_or_default();
        let mut again = HashSet::new();
        for v in &mut list.videos {
            let kept = v.reads == READS && kept(&root, &v.id).exists();
            if v.state == State::Waiting && kept {
                (v.state, v.version) = (State::Done, 0); // it was read, by a version that showed this as reading
            }
            if v.state == State::Done && v.version < VERSION && !kept {
                v.state = State::Waiting;
            }
            // What went wrong last time may not this time.
            if v.state == State::Failed || v.state == State::Done && v.version < VERSION {
                again.insert(v.id.clone());
            }
        }
        self.1.remember(&list.costs);
        *self.0.lock() = Inner { root, list, made: HashMap::new(), busy: HashSet::new(), again };
    }

    pub fn store(&self) -> Result<Store> {
        Store::new(&self.0.lock().root)
    }

    /// Whether this is one of the videos: only those may be shown.
    pub fn has(&self, path: &Path) -> bool {
        self.0.lock().list.videos.iter().any(|v| v.path == path)
    }

    /// Every video on the list that's still there.
    pub fn count(&self) -> usize {
        self.0.lock().list.videos.iter().filter(|v| v.path.exists()).count()
    }

    /// Those of them that are still to be read.
    pub fn waiting(&self) -> usize {
        self.0.lock().list.videos.iter().filter(|v| v.state == State::Waiting && v.path.exists()).count()
    }

    /// Those that are gone through again without a word.
    pub fn again(&self) -> usize {
        let i = self.0.lock();
        i.list.videos.iter().filter(|v| v.state != State::Waiting && i.again.contains(&v.id) && v.path.exists()).count()
    }

    /// Of the ones being read, those the player waits for.
    pub fn shown(&self, mut going: Vec<(String, f32)>) -> Vec<(String, f32)> {
        let i = self.0.lock();
        going.retain(|g| i.list.videos.iter().any(|v| v.id == g.0 && v.state == State::Waiting));
        going
    }

    /// Only while there's something to read: with nothing left, there's no
    /// button to continue either.
    pub fn paused(&self) -> bool {
        let on = self.0.lock().list.paused;
        on && self.waiting() > 0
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
        if gone.is_empty() && !more {
            return Ok(());
        }
        let Inner { list, again, .. } = &mut *i;
        for v in list.videos.iter_mut().filter(|v| v.state == State::Done) {
            let found: Vec<Session> = v.reports.iter().filter_map(|id| store.load_session(id).ok()).collect();
            if v.reads == READS || found.iter().any(|s| gone.contains(&s.player_name)) || (more && !highlights::mostly_known(&found)) {
                if v.reads == READS {
                    v.version = 0; // also when the app is closed before that
                    again.insert(v.id.clone());
                } else {
                    v.state = State::Waiting;
                }
            }
        }
        i.list.names = new;
        i.save()
    }

    /// Whether a name seen in the videos is the player's.
    pub fn say_name(&self, name: &str, mine: bool) -> Result<()> {
        if mine {
            let mut names = self.0.lock().list.names.clone();
            names.push(name.to_string());
            return self.set_names(names);
        }
        let mut i = self.0.lock();
        i.list.not_names.push(name.to_string());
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
            i.made.remove(&v.id);
            i.again.remove(&v.id);
            let _ = std::fs::remove_file(i.kept(&v.id));
            forget(&store, &v.reports);
        }
        i.save()
    }

    /// `recorded`: when this app's own matches were.
    pub fn view(&self, recorded: &[(i64, i64)]) -> Result<View> {
        let store = self.store()?;
        let mut i = self.0.lock();
        i.make(&store, recorded);
        let Inner { list, made, .. } = &*i;
        let videos = list
            .videos
            .iter()
            .filter(|v| v.path.exists())
            .map(|v| VideoView {
                id: v.id.clone(),
                name: v.name(),
                path: v.path.clone(),
                folder: v.folder.clone(),
                group: group(&v.folder, &v.path),
                at_ms: v.at_ms,
                length_ms: v.length_ms,
                clip: v.is_clip(),
                state: v.state,
                error: v.error.clone(),
                bucket: made.get(&v.id).filter(|_| v.state == State::Done).map(|m| m.bucket),
                signs: made.get(&v.id).map(|m| m.signs.clone()).unwrap_or_default(),
                moved: v.moved.is_some(),
                found: made.get(&v.id).map(|m| m.found.clone()).unwrap_or_default(),
            })
            .collect();
        Ok(View { folders: list.folders.clone(), paused: list.paused, names: list.names.clone(), maybe: list.maybe(), videos })
    }

    /// The matches in the videos, once each. They stay when the video is gone:
    /// what was read in it is kept.
    pub fn matches(&self, recorded: &[(i64, i64)]) -> Result<Vec<SessionSummary>> {
        let store = self.store()?;
        let mut i = self.0.lock();
        i.make(&store, recorded);
        let mut out = Vec::new();
        for v in &i.list.videos {
            let here = v.path.exists();
            for f in i.made.get(&v.id).into_iter().flat_map(|m| &m.found).filter(|f| f.is_match && f.twin.is_none()) {
                let mut s = f.summary.clone();
                s.footage_deleted = !here;
                if !here {
                    s.moments.clear();
                }
                out.push(s);
            }
        }
        Ok(out)
    }

    /// A report with what the player said about it.
    pub fn session(&self, id: &str) -> Result<Session> {
        let s = self.store()?.load_session(id)?;
        let i = self.0.lock();
        let Some(v) = i.list.videos.iter().find(|v| v.reports.iter().any(|r| r == id)) else { bail!("That video isn't on the list any more.") };
        Ok(fixed(v, &s))
    }

    /// Puts a video with the matches or the clips, whatever it was sorted by.
    pub fn place(&self, id: &str, to: Bucket) -> Result<()> {
        let mut i = self.0.lock();
        let sorted = i.made.get(id).map(|m| m.sorted);
        let Some(v) = i.list.videos.iter_mut().find(|v| v.id == id) else { bail!("That video isn't on the list any more.") };
        // Back where it was sorted: nothing to remember.
        v.moved = Some(to).filter(|_| sorted != Some(to));
        i.made.remove(id);
        i.save()
    }

    /// What the player says about a match: its mode, its map or how it ended.
    /// What's None in it stays as it was.
    pub fn say(&self, id: &str, said: Said) -> Result<()> {
        let mut i = self.0.lock();
        let Some(v) = i.list.videos.iter_mut().find(|v| v.reports.iter().any(|r| r == id)) else { bail!("That video isn't on the list any more.") };
        let was = v.said.entry(id.to_string()).or_default();
        was.mode = said.mode.or(was.mode.take());
        was.map = said.map.or(was.map.take());
        was.end = said.end.or(was.end);
        let id = v.id.clone();
        i.made.remove(&id);
        i.save()
    }

    /// The next one to read, the short ones first. It's not given out again
    /// until it was read.
    pub fn next(&self) -> Option<Video> {
        let mut i = self.0.lock();
        let v = i.list.videos.iter().filter(|v| (v.state == State::Waiting || i.again.contains(&v.id)) && !i.busy.contains(&v.id) && v.path.exists()).min_by_key(|v| v.turn()).cloned()?;
        i.busy.insert(v.id.clone());
        Some(v)
    }

    /// How long the rest takes at the speed it goes now, once that's known.
    /// `going`: the ones being read, and how far each is.
    pub fn left(&self, going: &[(String, f32)]) -> Option<std::time::Duration> {
        let i = self.0.lock();
        let most = self.1.most();
        let (mut now, mut then) = (Vec::new(), Vec::new());
        for v in i.list.videos.iter().filter(|v| v.state == State::Waiting && v.path.exists()) {
            match going.iter().find(|g| g.0 == v.id) {
                Some(g) => now.push(v.work((v.length_ms as f32 * (1.0 - g.1)) as i64, v.readers().min(most))),
                None => then.push(v),
            }
        }
        then.sort_by_key(|v| v.turn());
        let then: Vec<Work> = then.into_iter().map(|v| v.work(v.length_ms, v.readers())).collect();
        self.1.left(&now, &then)
    }

    /// It won't be read now after all.
    pub fn put_back(&self, v: &Video) {
        self.0.lock().busy.remove(&v.id);
    }

    /// Whether an elim at this time is one, or None to take back what was said
    /// about it. `id`: its report.
    pub fn fix(&self, id: &str, at_ms: i64, real: Option<bool>) -> Result<()> {
        let who = {
            let i = self.0.lock();
            let v = i.list.videos.iter().find(|v| v.reports.iter().any(|r| r == id));
            v.and_then(|v| v.fixes.iter().find(|f| f.kind == EventKind::Elim && (f.at_ms + v.at_ms - at_ms).abs() <= FIX_NEAR_MS / 4)).and_then(|f| f.who.clone())
        };
        self.fix_event(id, EventKind::Elim, at_ms, real, who)
    }

    /// The same for any event. `who`: the other player, if that's what is said.
    pub fn fix_event(&self, id: &str, kind: EventKind, at_ms: i64, real: Option<bool>, who: Option<String>) -> Result<()> {
        let mut i = self.0.lock();
        let Some(v) = i.list.videos.iter_mut().find(|v| v.reports.iter().any(|r| r == id)) else { bail!("That video isn't on the list any more.") };
        let at_ms = at_ms - v.at_ms;
        v.fixes.retain(|f| f.kind != kind || (f.at_ms - at_ms).abs() > FIX_NEAR_MS / 4);
        v.fixes.extend(real.map(|real| Fix { at_ms, real, kind, who }));
        let id = v.id.clone();
        i.made.remove(&id);
        i.save()
    }

    /// Whether there's something for the graphics card to read, or to try it for.
    pub fn wants_card(&self) -> bool {
        let i = self.0.lock();
        i.list.videos.iter().any(|v| (v.state == State::Waiting || i.again.contains(&v.id)) && v.reads != READS || i.list.card != CARD && v.card != CARD)
    }

    /// The graphics card was tried. When it reads well (`on`), what Windows
    /// read before is read again; until then what was found in it stays.
    pub fn card_tried(&self, on: bool) -> Result<()> {
        let mut i = self.0.lock();
        if i.list.card == CARD {
            return Ok(());
        }
        i.list.card = CARD;
        for v in i.list.videos.iter_mut().filter(|v| on && v.card != CARD && v.reads == READS && v.path.exists()) {
            (v.reads, v.state) = (0, State::Waiting);
        }
        i.save()
    }

    /// Reads what's waiting, as many side by side as the crew allows, until
    /// `stop`, or until `enough` says that no more should be started. `told`
    /// gets how far each is.
    pub fn read_waiting(&self, player: &str, prof: &HudProfile, enough: &dyn Fn() -> bool, net: Option<&NetReader>, stop: &(dyn Fn() -> bool + Sync), told: &(dyn Fn(&[(String, f32)]) + Sync)) -> Result<()> {
        let crew = &self.1;
        let going: Mutex<Vec<(String, f32)>> = Default::default();
        let failed: Mutex<Option<anyhow::Error>> = Default::default();
        std::thread::scope(|sc| {
            let done = || stop() || enough() || failed.lock().is_some();
            while !done() {
                let Some(v) = self.next() else { break };
                let Some(n) = crew.give(v.readers(), &done) else {
                    self.put_back(&v);
                    break;
                };
                going.lock().push((v.id.clone(), 0.0));
                let (going, failed) = (&going, &failed);
                sc.spawn(move || {
                    let progress = |ms: i64| {
                        let mut g = going.lock();
                        if let Some(x) = g.iter_mut().find(|x| x.0 == v.id) {
                            x.1 = (ms as f32 / v.length_ms.max(1) as f32).min(1.0).max(x.1);
                        }
                        told(&g);
                    };
                    if let Err(e) = self.read(&v, player, prof, n, net, stop, &progress) {
                        failed.lock().get_or_insert(e);
                    }
                    let mut g = going.lock();
                    g.retain(|x| x.0 != v.id);
                    told(&g);
                    drop(g);
                    crew.take_back(n);
                });
            }
        });
        failed.into_inner().map_or(Ok(()), Err)
    }

    /// Reads one video and keeps what's in it. False when `stop` ended it
    /// first: it is still to be read then.
    pub fn read(&self, v: &Video, player: &str, prof: &HudProfile, threads: usize, net: Option<&NetReader>, stop: &(dyn Fn() -> bool + Sync), progress: &(dyn Fn(i64) + Sync)) -> Result<bool> {
        let res = self.read_one(v, player, prof, threads, net, stop, progress);
        self.put_back(v);
        res
    }

    fn read_one(&self, v: &Video, player: &str, prof: &HudProfile, threads: usize, net: Option<&NetReader>, stop: &(dyn Fn() -> bool + Sync), progress: &(dyn Fn(i64) + Sync)) -> Result<bool> {
        let store = self.store()?;
        let others = self.0.lock().list.names.clone();
        let names: Vec<&str> = std::iter::once(player).chain(others.iter().map(String::as_str)).collect();
        let res = self.sessions(v, &names, prof, threads, net, stop, progress);
        if stop() {
            return Ok(false);
        }
        let mut other = None;
        let (state, error, feed, sessions) = match res {
            Ok((feed, s, o)) => {
                other = o;
                (State::Done, None, feed, s)
            }
            Err(e) => {
                log::warn!("old recording {}: {e:#}", v.path.display());
                (State::Failed, Some(format!("{e:#}")), None, Vec::new())
            }
        };
        for s in &sessions {
            store.save_session(s)?;
        }
        let costs = self.1.costs();
        let mut i = self.0.lock();
        let reports: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
        let Some(x) = i.list.videos.iter_mut().find(|x| x.id == v.id) else {
            // Its folder was taken off the list meanwhile.
            forget(&store, &reports);
            let _ = std::fs::remove_file(i.kept(&v.id));
            return Ok(true);
        };
        let before: Vec<String> = std::mem::take(&mut x.reports).into_iter().filter(|r| !reports.contains(r)).collect();
        forget(&store, &before);
        if x.reads != READS {
            x.card = if net.is_some() { CARD } else { 0 };
        }
        x.reads = if state == State::Done { READS } else { 0 };
        x.other = other;
        let read = state == State::Done;
        (x.state, x.error, x.feed, x.version, x.reports) = (state, error, feed, VERSION, reports);
        if i.list.names != others {
            // They changed meanwhile.
            if let Some(x) = i.list.videos.iter_mut().find(|x| x.id == v.id) {
                if read { x.version = 0 } else { x.state = State::Waiting }
            }
        }
        if i.list.names == others || !read {
            i.again.remove(&v.id);
        } else {
            i.again.insert(v.id.clone());
        }
        i.made.remove(&v.id);
        i.list.costs = costs;
        i.save()?;
        Ok(true)
    }

    /// How the kill feed is drawn in the video closest in time that says, if
    /// it's from around then.
    fn feed_around(&self, at_ms: i64) -> Option<Feed> {
        const AROUND: i64 = 60 * 24 * 3_600_000;
        self.0.lock().list.videos.iter().filter(|v| v.feed.is_some() && (v.at_ms - at_ms).abs() < AROUND).min_by_key(|v| (v.at_ms - at_ms).abs()).and_then(|v| v.feed)
    }

    fn sessions(&self, v: &Video, names: &[&str], prof: &HudProfile, threads: usize, net: Option<&NetReader>, stop: &(dyn Fn() -> bool + Sync), progress: &(dyn Fn(i64) + Sync)) -> Result<(Option<Feed>, Vec<Session>, Option<String>)> {
        let kept = self.0.lock().kept(&v.id);
        let got = match (v.reads == READS).then(|| load_kept(&kept)).transpose() {
            Ok(Some(k)) => k,
            _ => {
                crate::health::mf_start()?;
                let layout = Default::default();
                // Telling takes a while, and before the redesign there was one kind.
                let begun = std::time::Instant::now();
                let told = if v.at_ms < oldfeed::SURELY_TILTED { Some(Feed::Tilted) } else { vod::feed_of(&v.path, prof, &layout, stop)? };
                let feed = told.or_else(|| self.feed_around(v.at_ms)).unwrap_or_else(|| Feed::likely(v.at_ms));
                self.1.note(v.kind(), 0, begun.elapsed() * threads as u32);
                let job = vod::Job { file: &v.path, player: names[0], prof, layout, feed, base: v.at_ms, from: 0, to: i64::MAX, threads, net, crew: Some(&self.1), kind: v.kind() };
                let got = vod::read(&job, stop, progress)?;
                let k = Kept { feed: told, last_t: got.last_t, observations: got.observations };
                save_kept(&kept, &k)?;
                k
            }
        };
        let told = got.feed;
        // Read once, then gone through as each name: the one the kill feed
        // shows most is who played.
        let mut best: Option<(usize, &str, Vec<Session>)> = None;
        let mut other = None;
        for &name in names {
            let mut a = Analysis::new(prof.clone(), name);
            for o in &got.observations {
                a.feed(o);
            }
            let mut found = a.finish(got.last_t);
            let n = rows_of(&found, name);
            other = other.or_else(|| othername::other_name(&got.observations, &found, names));
            let mine = ownrows::rows(&got.observations, name);
            if found.is_empty() && !mine.is_empty() {
                let mut s = Session::new(v.at_ms, name);
                s.matches.push(empty_match(v));
                found.push(s);
            }
            ownrows::settle(&mut found, &mine);
            let n = n + mine.iter().map(|r| r.reads).sum::<usize>();
            if best.as_ref().is_none_or(|(most, ..)| n > *most) {
                best = Some((n, name, found));
            }
        }
        let (_, name, found) = best.unwrap_or_default();
        Ok((told, reports(v, found, name), other))
    }
}

impl List {
    /// Names the videos seem to have been played under, the most common first.
    fn maybe(&self) -> Vec<(String, usize)> {
        let like = |a: &str, b: &str| crate::text::name_similarity(a, b) >= 0.7;
        let mut out: Vec<(String, usize)> = Vec::new();
        for n in self.videos.iter().filter_map(|v| v.other.as_ref()) {
            if self.names.iter().chain(&self.not_names).any(|k| like(k, n)) {
                continue;
            }
            match out.iter_mut().find(|o| like(&o.0, n)) {
                Some(o) => o.1 += 1,
                None => out.push((n.clone(), 1)),
            }
        }
        out.sort_by_key(|o| std::cmp::Reverse(o.1));
        out
    }
}

/// Where what was read in a video is kept.
fn kept(root: &Path, id: &str) -> PathBuf {
    root.join("reads").join(format!("{id}.json.gz"))
}

impl Inner {
    /// Works out what's in each video where that isn't known yet, and which
    /// matches are there twice.
    fn make(&mut self, store: &Store, recorded: &[(i64, i64)]) {
        for v in &self.list.videos {
            if v.reports.is_empty() && v.state != State::Done || self.made.contains_key(&v.id) {
                continue;
            }
            let read: Vec<Session> = v.reports.iter().filter_map(|id| store.load_session(id).ok()).collect();
            let (sorted, signs) = bucket::sort(v.length_ms, &read);
            let bucket = v.moved.unwrap_or(sorted);
            let found = read.iter().map(|s| in_report(v, s, store, bucket == Bucket::Match && (v.moved.is_some() || bucket::is_match(s)))).collect();
            self.made.insert(v.id.clone(), Made { bucket, sorted, signs, found });
        }
        let mut all: Vec<&mut Found> = self.made.values_mut().flat_map(|m| &mut m.found).collect();
        // Of two videos, the one that shows how it ended, then the longer.
        all.sort_by_key(|f| (f.summary.result.is_none(), f.span().0 - f.span().1, f.id.clone()));
        let mut there: Vec<(i64, i64)> = Vec::new();
        for f in all {
            f.twin = None;
            if !f.is_match {
                continue;
            }
            let span = f.span();
            if recorded.iter().any(|r| bucket::same_time(*r, span)) {
                f.twin = Some(Twin::Recorded);
            } else if there.iter().any(|r| bucket::same_time(*r, span)) {
                f.twin = Some(Twin::Video);
            } else {
                there.push(span);
            }
        }
    }

    /// Where what was read in a video is kept.
    fn kept(&self, id: &str) -> PathBuf {
        kept(&self.root, id)
    }
    fn save(&self) -> Result<()> {
        std::fs::create_dir_all(&self.root)?;
        store::write_atomic(&self.root.join("videos.json"), &serde_json::to_vec_pretty(&self.list)?)
    }
}

fn load_kept(path: &Path) -> Result<Kept> {
    Ok(serde_json::from_reader(std::io::BufReader::new(flate2::read::GzDecoder::new(std::fs::File::open(path)?)))?)
}

fn save_kept(path: &Path, k: &Kept) -> Result<()> {
    std::fs::create_dir_all(path.parent().unwrap_or(path))?;
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    serde_json::to_writer(&mut z, k)?;
    store::write_atomic(path, &z.finish()?)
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
        found.iter_mut().for_each(only_seen);
    } else {
        found.retain(|s| own(s) > 0 || !crate::session::is_empty_game(s));
    }
    for (n, s) in found.iter_mut().enumerate() {
        s.id = format!("{}_{}", v.id, n + 1);
        s.ended_ms.get_or_insert(v.at_ms + v.length_ms);
        s.chunks = vec![v.chunk()];
        // Names of event modes are read off the scoreboard as they are, and a
        // compressed old video gives nonsense there.
        s.mode = s.mode.take().filter(|m| crate::modes::is_known(m));
        // An event has a map of its own, if its name wasn't read.
        if s.map.is_none() {
            s.map = s.mode.as_deref().and_then(crate::modes::only_map).map(String::from);
        }
        // Not part of the rank kept from match to match.
        s.ranked = None;
    }
    found
}

/// A clip starts in the middle of a match, and its scoreboard counts what came
/// before too: only what was seen in it is in it.
fn only_seen(s: &mut Session) {
    for m in &mut s.matches {
        m.events.retain(|e| e.status != EventStatus::Inferred || e.user_locked);
        let n = m.events.iter().filter(|e| e.kind == EventKind::Assist && matches!(e.status, EventStatus::Confirmed | EventStatus::Unverified)).count() as i64;
        s.totals.assists += n - m.stats.assists;
        (m.stats.assists, m.stats.calibrated) = (n, false);
    }
    bucket::tally(s);
}

impl Found {
    fn span(&self) -> (i64, i64) {
        (self.started_ms, self.summary.ended_ms.unwrap_or(self.started_ms))
    }
}

/// The report with what the player said about it and its events, counted again.
fn fixed(v: &Video, s: &Session) -> Session {
    let mut s = s.clone();
    for f in &v.fixes {
        let at = v.at_ms + f.at_ms;
        let team = f.who.as_ref().and_then(|w| s.matches.iter().flat_map(|m| &m.lobby.players).find(|p| p.name == *w)).and_then(|p| p.team.clone());
        let next = s.matches.iter().flat_map(|m| &m.events).map(|e| e.id).max().unwrap_or(0) + 1;
        let open = |e: &Event| matches!(e.status, EventStatus::Confirmed | EventStatus::Unverified | EventStatus::Removed) || (e.t_ms == at && matches!(e.status, EventStatus::Inferred | EventStatus::Disputed));
        let near = s.matches.iter_mut().flat_map(|m| &mut m.events).filter(|e| e.kind == f.kind && open(e) && (e.t_ms - at).abs() <= FIX_NEAR_MS).min_by_key(|e| (e.t_ms - at).abs());
        match near {
            Some(e) => {
                (e.status, e.user_locked) = (if f.real { EventStatus::Confirmed } else { EventStatus::Removed }, true);
                if f.who.is_some() {
                    (e.detail, e.user_who, e.team) = (f.who.clone(), f.who.clone(), team);
                }
            }
            None if f.real => {
                if s.matches.is_empty() {
                    s.matches.push(empty_match(v));
                }
                let k = s.matches.iter().rposition(|m| m.started_ms <= at).unwrap_or(0);
                s.matches[k].events.push(Event { id: next, t_ms: at, kind: f.kind, detail: f.who.clone(), raw_detail: None, team, weapon: None, source: Source::Manual, confidence: 1.0, status: EventStatus::Confirmed, range_start_ms: None, user_locked: true, user_who: f.who.clone() });
            }
            None => {}
        }
    }
    if let Some(x) = v.said.get(&s.id) {
        x.apply(&mut s);
    }
    bucket::tally(&mut s);
    s
}

fn empty_match(v: &Video) -> Match {
    blank(v.at_ms, v.at_ms + v.length_ms)
}

pub(crate) fn blank(from: i64, to: i64) -> Match {
    Match { index: 1, label: String::new(), started_ms: from, ended_ms: Some(to), end_kind: None, end_text: None, events: Vec::new(), scoreboards: Vec::new(), stats: Default::default(), kills: Vec::new(), roster_reads: Vec::new(), chat: Vec::new(), own_wipes: Vec::new(), lobby: Default::default(), map: None, ..Default::default() }
}

fn in_report(v: &Video, s: &Session, store: &Store, is_match: bool) -> Found {
    let s = &fixed(v, s);
    let mut elims: Vec<Elim> = s
        .matches
        .iter()
        .flat_map(|m| &m.events)
        .filter(|e| e.kind == EventKind::Elim && (matches!(e.status, EventStatus::Confirmed | EventStatus::Unverified) || (e.status == EventStatus::Removed && e.user_locked)))
        .map(|e| Elim { at_ms: e.t_ms, weapon: e.weapon.clone(), who: e.detail.clone(), sure: e.status != EventStatus::Unverified, gone: e.status == EventStatus::Removed })
        .collect();
    elims.sort_by_key(|e| e.at_ms);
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
    let mut summary = store.summary(s);
    summary.footage_bytes = 0; // the player's own file, not this app's
    summary.video = Some(FromVideo { id: v.id.clone(), name: v.name(), counts: s.result.is_some(), said: v.said.get(&s.id).cloned().unwrap_or_default() });
    Found { id: s.id.clone(), started_ms: s.started_ms, mode: s.mode.clone(), map: s.map.clone(), moments, elims, is_match, twin: None, summary }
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
        out.push(Video { id, at_ms: time_in(&name).unwrap_or(written - length_ms), length_ms, bytes: m.len(), folder: folder.to_path_buf(), path, state: State::Waiting, error: None, feed: None, version: VERSION, reads: 0, card: 0, other: None, fixes: Vec::new(), moved: None, said: BTreeMap::new(), reports: Vec::new() });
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
        assert_eq!((lib.waiting(), lib.view(&[]).unwrap().folders.len()), (0, 0));
        assert!(old.join("match.mp4").exists() && old.join("SWORD").join("clip_1_20250607_213045.mp4").exists());
    }

    #[test]
    fn what_you_say_about_an_elim_stands() {
        let (rec, old) = (folder("fix-rec"), folder("fix-old"));
        video(&old.join("clip_1_20250607_213045.mp4"), 30_000, 1);
        let lib = Library::default();
        lib.open(&rec);
        lib.add(&old).unwrap();
        let v = lib.next().unwrap();
        assert!(lib.next().is_none(), "it's being read already");
        let mut s = Session::new(v.at_ms, "ME");
        s.id = "old_x_1".into();
        s.settled = true;
        let mut m = empty_match(&v);
        let at = |ms: i64, status| Event { id: 0, t_ms: v.at_ms + ms, kind: EventKind::Elim, detail: None, raw_detail: None, team: None, weapon: None, source: Source::Killfeed, confidence: 1.0, status, range_start_ms: None, user_locked: false, user_who: None };
        m.events = vec![at(5_000, EventStatus::Confirmed), at(9_000, EventStatus::Unverified), at(10_000, EventStatus::Duplicate)];
        s.matches = vec![m];
        lib.store().unwrap().save_session(&s).unwrap();
        lib.0.lock().list.videos[0].reports = vec![s.id.clone()];
        let elims = || {
            let f = lib.view(&[]).unwrap().videos[0].found[0].clone();
            (f.moments[0].moment.count, f.elims.iter().map(|e| (e.at_ms - v.at_ms, e.sure, e.gone)).collect::<Vec<_>>())
        };
        assert_eq!(elims(), (2, vec![(5_000, true, false), (9_000, false, false)]));
        lib.fix(&s.id, v.at_ms + 9_000, Some(true)).unwrap();
        lib.fix(&s.id, v.at_ms + 5_000, Some(false)).unwrap();
        lib.fix(&s.id, v.at_ms + 20_000, Some(true)).unwrap();
        assert_eq!(elims(), (2, vec![(5_000, true, true), (9_000, true, false), (20_000, true, false)]));
        // It's kept, and can be taken back.
        lib.open(&rec);
        lib.fix(&s.id, v.at_ms + 20_000, None).unwrap();
        lib.fix(&s.id, v.at_ms + 5_000, None).unwrap();
        assert_eq!(elims(), (2, vec![(5_000, true, false), (9_000, true, false)]));
        assert!(lib.fix("gone", 0, None).is_err());
    }

    #[test]
    fn full_matches_go_with_yours_and_clips_dont() {
        let (rec, old) = (folder("sort-rec"), folder("sort-old"));
        video(&old.join("clip_1_20250607_213045.mp4"), 30_000, 1);
        video(&old.join("match_20250608_200000.mp4"), 600_000, 2);
        // The same one, by another recorder, stopped before the end.
        video(&old.join("again_20250608_200010.mp4"), 500_000, 3);
        let lib = Library::default();
        lib.open(&rec);
        lib.add(&old).unwrap();
        let store = lib.store().unwrap();
        for v in &mut lib.0.lock().list.videos {
            let mut s = Session::new(v.at_ms, "ME");
            s.id = format!("{}_1", v.id);
            s.ended_ms = Some(v.at_ms + v.length_ms);
            s.chunks = vec![v.chunk()];
            s.clock_marks = vec![(v.at_ms, 600), (v.at_ms + 400_000, 200)];
            s.result = (v.length_ms == 600_000).then_some(crate::types::EndKind::Out);
            s.matches.push(empty_match(v));
            store.save_session(&s).unwrap();
            (v.state, v.reports) = (State::Done, vec![s.id.clone()]);
        }
        let view = lib.view(&[]).unwrap().videos;
        let of = |ms: i64| view.iter().find(|v| v.length_ms == ms).unwrap();
        assert_eq!((of(30_000).bucket, of(600_000).bucket, of(500_000).bucket), (Some(Bucket::Clip), Some(Bucket::Match), Some(Bucket::Match)));
        assert_eq!((of(600_000).found[0].twin, of(500_000).found[0].twin), (None, Some(Twin::Video)));
        let ids = |r: &[(i64, i64)]| lib.matches(r).unwrap().into_iter().map(|s| (s.id, s.video.unwrap().counts)).collect::<Vec<_>>();
        let (m, m_id) = (of(600_000), of(600_000).found[0].id.clone());
        assert_eq!(ids(&[]), [(m_id.clone(), true)]);
        // This app recorded it too.
        assert!(ids(&[(m.at_ms + 5_000, m.at_ms + 590_000)]).is_empty());
        // Said not to be whole, it stays but doesn't count.
        let mode = |lib: &Library| lib.session(&m_id).unwrap().mode;
        lib.say(&m_id, Said { end: Some(bucket::End::Cut), ..Default::default() }).unwrap();
        lib.say(&m_id, Said { mode: Some("Quick Cash".into()), ..Default::default() }).unwrap();
        lib.open(&rec);
        assert_eq!((ids(&[]).len(), mode(&lib).as_deref()), (1, Some("Quick Cash")));
        // Moved, and back: then it's as it was sorted.
        lib.place(&m.id, Bucket::Clip).unwrap();
        assert_eq!(ids(&[]), [(of(500_000).found[0].id.clone(), false)]);
        lib.view(&[]).unwrap();
        lib.place(&m.id, Bucket::Match).unwrap();
        assert!(lib.view(&[]).unwrap().videos.iter().all(|v| !v.moved));
        lib.place(&of(30_000).id, Bucket::Match).unwrap();
        assert_eq!(ids(&[]).len(), 2);
        // An event of it, said to be there: counted, kept, and taken back.
        let at = m.at_ms + 100_000;
        lib.fix_event(&m_id, EventKind::Death, at, Some(true), Some("Harrow".into())).unwrap();
        let s = lib.session(&m_id).unwrap();
        assert_eq!((s.totals.deaths, s.matches[0].events[0].detail.as_deref()), (1, Some("Harrow")));
        lib.fix_event(&m_id, EventKind::Death, at, None, None).unwrap();
        assert_eq!(lib.session(&m_id).unwrap().totals.deaths, 0);
        // The video goes, its match stays.
        std::fs::remove_file(old.join("match_20250608_200000.mp4")).unwrap();
        let left = lib.matches(&[]).unwrap();
        assert!(left.iter().any(|s| s.id == m_id && s.footage_deleted));
    }

    #[test]
    fn what_was_read_is_there_again() {
        let p = folder("kept").join("reads").join("a.json.gz");
        let o = Observation { t_ms: 7, region: "killfeed".into(), lines: Vec::new(), icons: Vec::new() };
        save_kept(&p, &Kept { feed: Some(Feed::Tilted), last_t: 9, observations: vec![o] }).unwrap();
        let k = load_kept(&p).unwrap();
        assert_eq!((k.feed, k.last_t, k.observations.len(), k.observations[0].t_ms), (Some(Feed::Tilted), 9, 1, 7));
        std::fs::write(&p, "cut short").unwrap();
        assert!(load_kept(&p).is_err());
    }

    #[test]
    fn another_name_reads_again_only_what_it_can_help() {
        let (rec, old) = (folder("names-rec"), folder("names-old"));
        for (n, name) in ["known.mp4", "unknown.mp4", "former.mp4"].iter().enumerate() {
            video(&old.join(name), 30_000, n + 1);
        }
        let lib = Library::default();
        lib.open(&rec);
        lib.add(&old).unwrap();
        lib.set_names(vec![" Former ".into(), "former".into(), "".into()]).unwrap();
        assert_eq!(lib.view(&[]).unwrap().names, ["Former"]);
        let store = lib.store().unwrap();
        for v in &mut lib.0.lock().list.videos {
            let name = v.path.file_stem().unwrap().to_string_lossy().into_owned();
            let mut s = Session::new(v.at_ms, if name == "former" { "Former" } else { "P" });
            let mut m = empty_match(v);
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
    fn what_was_read_stays_read_after_an_update() {
        let (rec, old) = (folder("quiet-rec"), folder("quiet-old"));
        for (n, name) in ["a.mp4", "b.mp4", "c.mp4", "d.mp4"].iter().enumerate() {
            video(&old.join(name), 30_000, n + 1);
        }
        let lib = Library::default();
        lib.open(&rec);
        lib.add(&old).unwrap();
        let name = |v: &Video| v.path.file_stem().unwrap().to_string_lossy().into_owned();
        {
            let mut i = lib.0.lock();
            let root = i.root.clone();
            for v in &mut i.list.videos {
                // b was left waiting by a version that showed this, and what was read in c is gone.
                (v.state, v.version, v.reads) = (if name(v) == "b" { State::Waiting } else { State::Done }, VERSION - 1, READS);
                match name(v).as_str() {
                    "c" => {}
                    "d" => (v.state, v.reads) = (State::Failed, 0),
                    _ => save_kept(&kept(&root, &v.id), &Kept { feed: None, last_t: 0, observations: Vec::new() }).unwrap(),
                }
            }
            i.list.paused = true;
            i.save().unwrap();
        }
        lib.open(&rec);
        assert_eq!((lib.waiting(), lib.again(), lib.paused()), (1, 3, true));
        let of = |n: &str| lib.0.lock().list.videos.iter().find(|v| name(v) == n).unwrap().clone();
        assert_eq!((of("a").state, of("b").state, of("c").state, of("d").state), (State::Done, State::Done, State::Waiting, State::Failed));
        // Only the one that's really read is shown.
        let all = ["a", "b", "c", "d"].map(|n| (of(n).id, 0.5)).to_vec();
        assert_eq!(lib.shown(all), [(of("c").id, 0.5)]);
        // Gone through once, and with nothing to wait for nothing is paused.
        let (a, prof) = (of("a"), HudProfile::default_profile());
        assert!(lib.read(&a, "P", &prof, 1, None, &|| false, &|_| {}).unwrap());
        assert_eq!((lib.waiting(), lib.again(), of("a").version), (1, 2, VERSION));
        std::fs::remove_file(old.join("c.mp4")).unwrap();
        assert!(!lib.paused());
        lib.open(&rec);
        assert_eq!((lib.waiting(), lib.again()), (0, 2));
    }

    #[test]
    fn the_player_is_the_name_the_kill_feed_shows() {
        use crate::lobby::KillRec;
        let mut s = Session::new(0, "P");
        let v = Video { id: String::new(), path: PathBuf::new(), folder: PathBuf::new(), bytes: 0, at_ms: 0, length_ms: 30_000, state: State::Done, error: None, feed: None, version: VERSION, reads: 0, card: 0, other: None, fixes: Vec::new(), moved: None, said: BTreeMap::new(), reports: Vec::new() };
        let mut m = empty_match(&v);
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
        let f = in_report(&v, &all[0], &Store::new(&folder("report")).unwrap(), false);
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
