//! Who reads old recordings: how many readers work side by side, which can
//! change while they do, and how long what's left will take them.

use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};

/// How much of the PC reading may take.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Light,
    #[default]
    Balanced,
    Full,
}

impl Level {
    fn readers(self, cores: usize) -> usize {
        match self {
            Level::Light => cores / 4,
            Level::Balanced => cores / 2,
            Level::Full => cores,
        }
        .max(1)
    }
}

/// What one reader takes, with room for larger videos, and what all of them
/// share. Measured on 2026-12-27: 60 MB each, 1.2 GB for the first.
const EACH_BYTES: u64 = 120 << 20;
const BASE_BYTES: u64 = 1200 << 20;

/// How many readers fit: those the level allows, in half of the memory that's
/// free or already theirs.
fn fitting(level: Level, cores: usize, free_bytes: u64, working: usize) -> usize {
    let base = if working == 0 { BASE_BYTES } else { 0 };
    let room = (free_bytes + working as u64 * EACH_BYTES).saturating_sub(base) / 2 / EACH_BYTES;
    level.readers(cores).min(room as usize).max(1)
}

/// Memory nobody uses now, or that Windows can still promise if that's less.
pub fn free_memory() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // When Windows doesn't say, the level alone decides.
    unsafe { GlobalMemoryStatusEx(&mut m) }.map_or(u64::MAX / 4, |_| m.ullAvailPhys.min(m.ullAvailPageFile))
}

/// Clips and full matches read at different speeds: a clip spends more of its
/// time on getting started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Clip,
    Match,
}

/// A match takes this much of a clip's time for each minute of video.
const MATCH_TO_CLIP: f64 = 0.7;
/// With fewer side by side each of them is faster: what a reader needs on each
/// level, next to the others. Only until the level was measured itself.
fn share(level: Level) -> f64 {
    match level {
        Level::Light => 0.44,
        Level::Balanced => 0.58,
        Level::Full => 1.0,
    }
}
/// What was read this much video ago counts half.
const HALF_MS: f64 = 600_000.0;

/// Milliseconds of one reader's time per millisecond of video, as measured, for
/// clips and matches. 0: not yet.
pub type Costs = BTreeMap<Level, [f64; 2]>;

#[derive(Debug, Default, Clone, Copy)]
struct Did {
    video: f64,
    spent: f64,
}

impl Did {
    fn note(&mut self, video_ms: f64, spent_ms: f64) {
        let keep = 0.5f64.powf(video_ms / HALF_MS);
        self.video = self.video * keep + video_ms;
        self.spent = self.spent * keep + spent_ms;
    }
    /// Not from the first seconds: they say little.
    fn cost(&self) -> Option<f64> {
        (self.video >= 20_000.0).then(|| self.spent / self.video)
    }
}

/// A video for the estimate: how long one reader has to work on it, and how
/// many share that.
#[derive(Debug, Clone, Copy)]
pub struct Work {
    pub kind: Option<Kind>,
    /// Of video; for no kind, of work.
    pub ms: i64,
    pub readers: usize,
}

#[derive(Default)]
struct Inner {
    level: Level,
    most: usize,
    /// Readers given to videos, also those that rest now.
    given: usize,
    working: usize,
    did: BTreeMap<Level, [Did; 2]>,
}

impl Inner {
    fn cost(&self, kind: Kind) -> Option<f64> {
        let of = |d: &[Did; 2]| {
            let (own, other) = match kind {
                Kind::Clip => (d[0].cost(), d[1].cost().map(|c| c / MATCH_TO_CLIP)),
                Kind::Match => (d[1].cost(), d[0].cost().map(|c| c * MATCH_TO_CLIP)),
            };
            own.or(other)
        };
        // Another level is better than nothing, for as long as this one is new.
        self.did.get(&self.level).and_then(of).or_else(|| self.did.iter().find_map(|(l, d)| Some(of(d)? * share(self.level) / share(*l))))
    }
}

#[derive(Default)]
pub struct Crew {
    inner: Mutex<Inner>,
    change: Condvar,
}

impl Crew {
    /// Sets how many may read, also for those at it.
    pub fn set(&self, level: Level, cores: usize, free_bytes: u64) {
        let mut i = self.inner.lock();
        (i.level, i.most) = (level, fitting(level, cores, free_bytes, i.working));
        self.change.notify_all();
    }

    /// Exactly this many, to measure with.
    pub fn set_most(&self, level: Level, most: usize) {
        let mut i = self.inner.lock();
        (i.level, i.most) = (level, most.max(1));
        self.change.notify_all();
    }

    pub fn most(&self) -> usize {
        self.inner.lock().most.max(1)
    }

    /// Waits until a video that can use `want` of them gets its readers, and
    /// says how many. None when `stop` came first.
    pub fn give(&self, want: usize, stop: &dyn Fn() -> bool) -> Option<usize> {
        loop {
            // Without the lock: it may ask something that waits for this crew.
            if stop() {
                return None;
            }
            let mut i = self.inner.lock();
            let n = want.clamp(1, i.most.max(1));
            if i.given + n <= i.most.max(1) {
                i.given += n;
                return Some(n);
            }
            self.change.wait_for(&mut i, Duration::from_millis(500));
        }
    }

    pub fn take_back(&self, n: usize) {
        self.inner.lock().given -= n;
        self.change.notify_all();
    }

    /// Waits for this reader's turn. None when `stop` came first.
    pub fn start(&self, stop: &dyn Fn() -> bool) -> Option<Shift<'_>> {
        loop {
            let mut i = self.inner.lock();
            if i.working < i.most.max(1) {
                i.working += 1;
                return Some(Shift(self, Cell::new(true)));
            }
            self.change.wait_for(&mut i, Duration::from_millis(500));
            drop(i);
            if stop() {
                return None;
            }
        }
    }

    /// `video_ms` of a video took a reader this long.
    pub fn note(&self, kind: Kind, video_ms: i64, spent: Duration) {
        let mut i = self.inner.lock();
        let level = i.level;
        i.did.entry(level).or_default()[kind as usize].note(video_ms.max(0) as f64, spent.as_secs_f64() * 1000.0);
    }

    /// What was measured, for the next time.
    pub fn costs(&self) -> Costs {
        let i = self.inner.lock();
        i.did.iter().map(|(l, d)| (*l, [d[0].cost().unwrap_or(0.0), d[1].cost().unwrap_or(0.0)])).collect()
    }

    pub fn remember(&self, costs: &Costs) {
        // Enough to go by, and soon outweighed by what's measured now.
        const AS_IF: f64 = 60_000.0;
        let did = |c: f64| if c > 0.0 && c.is_finite() { Did { video: AS_IF, spent: AS_IF * c } } else { Did::default() };
        self.inner.lock().did = costs.iter().map(|(l, c)| (*l, c.map(did))).collect();
    }

    /// How long it takes until all of these are read: those being read, then
    /// the waiting ones in their order. None until it was measured.
    pub fn left(&self, going: &[Work], waiting: &[Work]) -> Option<Duration> {
        let i = self.inner.lock();
        let most = i.most.max(1);
        let work = |w: &Work| Some(match w.kind {
            Some(k) => i.cost(k)? * w.ms.max(0) as f64,
            None => w.ms as f64,
        });
        let busy: usize = going.iter().map(|w| w.readers).sum();
        // With more readers given out than may work, they take turns.
        let turns = (busy as f64 / most as f64).max(1.0);
        let mut ends: BinaryHeap<Reverse<(u64, usize)>> = BinaryHeap::new();
        for w in going {
            ends.push(Reverse(((work(w)? * turns / w.readers.max(1) as f64) as u64, w.readers)));
        }
        let (mut free, mut now, mut last) = (most as i64 - busy as i64, 0u64, ends.iter().map(|e| e.0.0).max().unwrap_or(0));
        for w in waiting {
            let n = w.readers.clamp(1, most);
            while free < n as i64 {
                let Some(Reverse((end, back))) = ends.pop() else { break };
                (free, now) = (free + back as i64, now.max(end));
            }
            let end = now + (work(w)? / n as f64) as u64;
            free -= n as i64;
            last = last.max(end);
            ends.push(Reverse((end, n)));
        }
        Some(Duration::from_millis(last))
    }
}

/// A reader at work, for as long as this is there.
pub struct Shift<'a>(&'a Crew, Cell<bool>);

impl Shift<'_> {
    /// Whether this one has to stop because more are working than may. Only as
    /// many are told so as there are too many.
    pub fn over(&self) -> bool {
        let mut i = self.0.inner.lock();
        let yes = self.1.get() && i.working > i.most.max(1);
        if yes {
            i.working -= 1;
            self.1.set(false);
        }
        yes
    }
}

impl Drop for Shift<'_> {
    fn drop(&mut self) {
        if self.1.get() {
            self.0.inner.lock().working -= 1;
        }
        self.0.change.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;
    fn w(kind: Kind, min: f64, readers: usize) -> Work {
        Work { kind: Some(kind), ms: (min * 60_000.0) as i64, readers }
    }

    #[test]
    fn levels_leave_room_and_never_stop_it() {
        let n = |l, cores, gb| fitting(l, cores, gb * GB, 0);
        assert_eq!([Level::Light, Level::Balanced, Level::Full].map(|l| n(l, 16, 64)), [4, 8, 16]);
        assert_eq!([Level::Light, Level::Balanced, Level::Full].map(|l| n(l, 2, 64)), [1, 1, 2]);
        // Little memory left: fewer of them, but one goes on.
        assert_eq!((n(Level::Full, 16, 4), n(Level::Full, 16, 0)), (12, 1));
        // What they use themselves isn't taken from them.
        assert_eq!(fitting(Level::Full, 16, 2 * GB, 16), 16);
        assert_eq!(serde_json::to_string(&Level::default()).unwrap(), "\"balanced\"");
    }

    #[test]
    fn readers_rest_when_there_are_too_many() {
        let c = Crew::default();
        c.set_most(Level::Full, 3);
        let no = || false;
        assert_eq!(c.give(5, &no), Some(3));
        assert_eq!(c.give(1, &|| true), None);
        let shifts: Vec<_> = (0..3).map(|_| c.start(&no).unwrap()).collect();
        assert!(!shifts.iter().any(Shift::over));
        c.set_most(Level::Light, 1);
        assert_eq!(shifts.iter().map(Shift::over).collect::<Vec<_>>(), [true, true, false]);
        assert!(c.start(&|| true).is_none());
        c.take_back(3);
        drop(shifts);
        assert_eq!(c.give(3, &no), Some(1));
        assert!(c.start(&no).is_some());
    }

    /// Asking whether to stop may need what another thread holds while it
    /// waits for the crew.
    #[test]
    fn asks_to_stop_without_holding_the_crew() {
        let c = Crew::default();
        c.set_most(Level::Full, 1);
        let free = || c.inner.try_lock().is_some();
        assert_eq!(c.give(1, &|| !free()), Some(1));
        let _at = c.start(&|| false).unwrap();
        let asked = Cell::new(0);
        let stop = || {
            assert!(free());
            asked.set(asked.get() + 1);
            asked.get() > 1
        };
        assert!(c.start(&stop).is_none());
        asked.set(0);
        assert!(c.give(1, &stop).is_none());
    }

    #[test]
    fn says_how_long_is_left() {
        let c = Crew::default();
        c.set_most(Level::Balanced, 4);
        assert_eq!(c.left(&[], &[w(Kind::Clip, 1.0, 1)]), None);
        // A minute of a clip takes a reader a minute.
        c.note(Kind::Clip, 60_000, Duration::from_secs(60));
        let mins = |going: &[Work], waiting: &[Work]| c.left(going, waiting).unwrap().as_secs_f64() / 60.0;
        assert_eq!(mins(&[], &[w(Kind::Clip, 1.0, 1); 8]), 2.0);
        // Matches weren't measured: by the clips.
        assert!((mins(&[], &[w(Kind::Match, 10.0, 1)]) - 7.0).abs() < 0.01);
        c.note(Kind::Match, 600_000, Duration::from_secs(300));
        // The last one can't use every reader.
        assert!((mins(&[w(Kind::Match, 12.0, 3)], &[w(Kind::Match, 12.0, 3)]) - 4.0).abs() < 0.01);
        assert!((mins(&[w(Kind::Match, 6.0, 1)], &[w(Kind::Match, 12.0, 3)]) - 3.0).abs() < 0.01);
        // Fewer may work than were given out.
        c.set_most(Level::Balanced, 1);
        assert!((mins(&[w(Kind::Match, 12.0, 3)], &[]) - 6.0).abs() < 0.01);
        // Another level goes by this one until it was measured itself.
        c.set_most(Level::Light, 1);
        assert!((mins(&[], &[w(Kind::Match, 10.0, 1)]) - 5.0 * 0.44 / 0.58).abs() < 0.01);
        let again = Crew::default();
        again.set_most(Level::Light, 1);
        again.remember(&c.costs());
        assert!((again.left(&[], &[w(Kind::Match, 10.0, 1)]).unwrap().as_secs_f64() - 300.0 * 0.44 / 0.58).abs() < 1.0);
    }
}
