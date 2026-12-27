//! Reads a video file (an old recording, a stream) as if it were being played
//! live: frames at the live reader's pace, each region on its own schedule,
//! faster while the scoreboard is up; then detection and game grouping over
//! what was read.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};

use crate::crew::{Crew, Kind, Shift};
use crate::detector::Detector;
use crate::hud::{HudProfile, RegionDef};
use crate::layout::HudLayout;
use crate::netread::NetReader;
use crate::ocr::{self, Ocr};
use crate::oldfeed::{self, Feed};
use crate::session::{Action, FinalizeReason, Session, SessionManager};
use crate::types::{Observation, Signal};
use crate::video::{self, VideoReader};

/// What to read, and how.
pub struct Job<'a> {
    pub file: &'a Path,
    pub player: &'a str,
    pub prof: &'a HudProfile,
    pub layout: HudLayout,
    pub feed: Feed,
    /// The time the video starts at, unix epoch milliseconds.
    pub base: i64,
    pub from: i64,
    pub to: i64,
    /// Readers side by side, each on its own part of a long video.
    pub threads: usize,
    /// Reads the kill feed on the graphics card.
    pub net: Option<&'a NetReader>,
    /// The readers have to share the PC with others.
    pub crew: Option<&'a Crew>,
    pub kind: Kind,
}

#[derive(Default)]
pub struct Reads {
    pub observations: Vec<Observation>,
    pub frames: u64,
    pub reads: u64,
    pub ocr_time: Duration,
    /// The readers' time by what it went to, added up: "video" for decoding
    /// it, "picture" for getting one ready, and each region.
    pub spent: BTreeMap<String, Duration>,
    pub last_t: i64,
}

/// A reader for every part at least this long.
pub const PART_MS: i64 = 30_000;

/// The kill feed and some room around it: left, top, right and bottom.
const FEED_PART: [f32; 4] = [0.55, 0.0, 1.0, 0.25];

/// Reads the video. `progress` gets the milliseconds read so far; an error
/// when `stop` says so.
pub fn read(job: &Job, stop: &(dyn Fn() -> bool + Sync), progress: &(dyn Fn(i64) + Sync)) -> Result<Reads> {
    let dur = video::duration_ms(job.file)?;
    let end = job.to.min(dur.unwrap_or(i64::MAX));
    let n = if end == i64::MAX { 1 } else { (job.threads as i64).min((end - job.from) / PART_MS).max(1) };
    let span = if n == 1 { i64::MAX } else { (end - job.from) / n + 1 };
    let done = AtomicI64::new(0);
    let parts: Vec<Result<Reads>> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..n)
            .map(|i| {
                let (a, b) = (job.from + i * span, if n == 1 { job.to } else { (job.from + (i + 1) * span - 1).min(end) });
                let done = &done;
                sc.spawn(move || read_part(job, a, b, done, stop, progress))
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(anyhow!("a reader thread panicked")))).collect()
    });
    let mut all = Reads { last_t: job.base + job.from, ..Default::default() };
    for p in parts {
        let p = p?;
        all.observations.extend(p.observations);
        all.frames += p.frames;
        all.reads += p.reads;
        all.ocr_time += p.ocr_time;
        for (k, t) in p.spent {
            *all.spent.entry(k).or_default() += t;
        }
        all.last_t = all.last_t.max(p.last_t);
    }
    if all.frames == 0 {
        return Err(anyhow!("no pictures could be read from it"));
    }
    Ok(all)
}

/// The regions in reading order, the kill feed last: a straightened frame is
/// prepared for it alone.
fn regions(prof: &HudProfile) -> Vec<(String, RegionDef)> {
    let mut v = ocr::region_order(prof);
    // Who left and joined says nothing about your moments.
    v.retain(|(n, _)| n != "chat");
    v.sort_by_key(|(n, _)| n == "killfeed");
    v
}

fn read_part(job: &Job, from: i64, to: i64, done: &AtomicI64, stop: &(dyn Fn() -> bool + Sync), progress: &(dyn Fn(i64) + Sync)) -> Result<Reads> {
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let engine = Ocr::new()?;
    let regions = regions(job.prof);
    let pace = regions.iter().map(|(_, r)| r.boost_ms.unwrap_or(r.every_ms).min(r.every_ms)).min().unwrap_or(340) as i64;
    // Says when the scoreboard is up.
    let mut boost = Detector::new(job.prof.clone(), job.player);
    let mut last_run: HashMap<&str, i64> = HashMap::new();
    let mut out = Reads { last_t: job.base + from, ..Default::default() };
    let mut boost_until = 0i64;
    let mut prev = from;
    let mut next = from;
    // Until the end, or until there are too many readers: then this one lets
    // go of the video, which is most of its memory, and goes on from there later.
    loop {
        let shift = match job.crew {
            Some(c) => Some(c.start(stop).ok_or_else(|| anyhow!("stopped"))?),
            None => None,
        };
        let mut rest = false;
        let mut away = Instant::now();
        video::sample(job.file, next, to, pace, &mut |t, img| {
            if stop() {
                return Err(anyhow!("stopped"));
            }
            let mut spend = |k: &str, t: Duration| *out.spent.entry(k.to_string()).or_default() += t;
            spend("video", away.elapsed());
            let t0 = Instant::now();
            let t_abs = job.base + t;
            out.last_t = t_abs;
            out.frames += 1;
            let raw = Arc::new(img);
            let frame = ocr::prepare(&raw, &job.layout);
            spend("picture", t0.elapsed());
            let boosted = boost_until > t_abs;
            // Fewer pictures than asked for: the kill feed, which is read in two
            // ways in turn, is read both ways in each.
            let sparse = t - prev > pace * 5 / 4;
            for (name, r) in &regions {
                let every = if boosted { r.boost_ms.unwrap_or(r.every_ms) } else { r.every_ms } as i64;
                if t_abs - last_run.get(name.as_str()).copied().unwrap_or(i64::MIN / 2) < every - 60 {
                    continue;
                }
                last_run.insert(name, t_abs);
                let t0 = Instant::now();
                let o = if name == "killfeed" && let Some(net) = job.net {
                    let flat = if job.feed == Feed::Tilted { Arc::new(oldfeed::level(&raw)) } else { raw.clone() };
                    let frame = ocr::prepare_part(&flat, &job.layout, FEED_PART);
                    match ocr::observe_feed_on(net, r, &frame, t_abs, job.feed) {
                        Ok(o) => o,
                        Err(e) => {
                            log::warn!("the graphics card reader failed: {e:#}");
                            ocr::observe_feed(&engine, job.prof, r, &frame, t_abs, job.feed)?
                        }
                    }
                } else if name == "killfeed" && job.feed == Feed::Tilted {
                    let flat = Arc::new(oldfeed::level(&raw));
                    let frame = ocr::prepare_part(&flat, &job.layout, FEED_PART);
                    if sparse {
                        out.observations.push(ocr::observe_feed(&engine, job.prof, r, &frame, t_abs, job.feed)?);
                    }
                    ocr::observe_feed(&engine, job.prof, r, &frame, t_abs, job.feed)?
                } else {
                    if sparse && name == "killfeed" {
                        out.observations.push(ocr::observe(&engine, job.prof, name, r, &frame, t_abs)?);
                    }
                    ocr::observe(&engine, job.prof, name, r, &frame, t_abs)?
                };
                out.ocr_time += t0.elapsed();
                *out.spent.entry(name.clone()).or_default() += t0.elapsed();
                out.reads += 1;
                let _ = boost.feed(&o);
                if boost.scoreboard_active(t_abs) {
                    boost_until = t_abs + 2_000;
                }
                out.observations.push(o);
            }
            progress(done.fetch_add(t - prev, Ordering::Relaxed) + (t - prev));
            if let Some(c) = job.crew {
                c.note(job.kind, t - prev, away.elapsed());
            }
            prev = t;
            next = t + pace;
            away = Instant::now();
            rest = shift.as_ref().is_some_and(Shift::over);
            Ok(!rest)
        })?;
        drop(shift);
        ocr::clear_prepared();
        if !rest {
            break;
        }
    }
    Ok(out)
}

/// Frames looked at to tell how the kill feed is drawn, over the whole video.
const LOOKS: i64 = 60;
/// An icon that is surely a known weapon's.
const SURE: f32 = 0.85;
/// This many of them say so.
const ENOUGH: usize = 6;

/// How the video's kill feed is drawn: the way its icons are known ones. None
/// when too few were seen to tell.
pub fn feed_of(file: &Path, prof: &HudProfile, layout: &HudLayout, stop: &dyn Fn() -> bool) -> Result<Option<Feed>> {
    let mut reader = VideoReader::open(file)?;
    let engine = Ocr::new()?;
    let Some(r) = prof.def.regions.get("killfeed") else { return Ok(None) };
    let dur = reader.duration_ms.unwrap_or(60_000);
    let n = LOOKS.min(dur / 500).max(1);
    let at: Vec<i64> = (0..n).map(|i| dur * (2 * i + 1) / (2 * n)).collect();
    let mut seen = [0usize; 2];
    let settled = Cell::new(false);
    let looked = reader.frames_at(&at, &|| settled.get() || stop(), &mut |_, t, img| {
        let raw = Arc::new(img);
        for (i, feed) in [Feed::Level, Feed::Tilted].into_iter().enumerate() {
            let raw = if feed == Feed::Tilted { Arc::new(oldfeed::level(&raw)) } else { raw.clone() };
            let frame = ocr::prepare_part(&raw, layout, FEED_PART);
            let o = ocr::observe_feed(&engine, prof, r, &frame, t, feed)?;
            seen[i] += o.icons.iter().filter(|x| x.best.first().is_some_and(|(name, s)| !name.is_empty() && *s >= SURE)).count();
        }
        settled.set(seen.iter().any(|n| *n >= ENOUGH));
        Ok(())
    });
    ocr::clear_prepared();
    if !settled.get() {
        looked?;
    }
    log::debug!("kill feed of {}: {} level, {} tilted", file.display(), seen[0], seen[1]);
    Ok(match seen {
        [0, 0] => None,
        [a, b] if a == b => None,
        [a, b] => Some(if a > b { Feed::Level } else { Feed::Tilted }),
    })
}

/// Detection and game grouping over reads in time order, as the engine runs
/// them live.
pub struct Analysis<'a> {
    det: Detector,
    pub mgr: SessionManager,
    pub sessions: Vec<Session>,
    last_tick: i64,
    /// Sees every signal before it is used.
    saw: Option<Box<dyn FnMut(&Signal) + 'a>>,
}

impl<'a> Analysis<'a> {
    pub fn new(prof: HudProfile, player: &str) -> Self {
        Self { det: Detector::new(prof, player), mgr: SessionManager::new(player), sessions: Vec::new(), last_tick: 0, saw: None }
    }

    pub fn watched(mut self, saw: impl FnMut(&Signal) + 'a) -> Self {
        self.saw = Some(Box::new(saw));
        self
    }

    fn handle(&mut self, s: Signal) {
        if let Some(saw) = &mut self.saw {
            saw(&s);
        }
        // Post-match screens after the report was saved (as the engine does).
        if matches!(s, Signal::FinalStats { .. } | Signal::FinalBoard { .. } | Signal::RsUpdate { .. }) && self.mgr.session.is_none() {
            if let Some(last) = self.sessions.last_mut() {
                let recent = last.ended_ms.is_some_and(|e| s.t() >= e && s.t() - e < 20 * 60_000);
                if recent {
                    match s {
                        Signal::RsUpdate { .. } => crate::session::apply_rs_update(last, &s),
                        _ => crate::session::apply_final(last, &s),
                    };
                }
            }
            return;
        }
        for a in self.mgr.on_signal(&s) {
            if let Action::FinalizeRequested(r) = a {
                if let Some(x) = self.mgr.finalize(s.t(), r) {
                    self.sessions.push(x);
                }
            }
        }
    }

    pub fn feed(&mut self, o: &Observation) {
        for s in self.det.feed(o) {
            self.handle(s);
        }
        if o.t_ms - self.last_tick > 1000 {
            self.last_tick = o.t_ms;
            for a in self.mgr.tick(o.t_ms) {
                if let Action::FinalizeRequested(r) = a {
                    for s in self.det.flush(i64::MAX) {
                        let _ = self.mgr.on_signal(&s);
                    }
                    if let Some(x) = self.mgr.finalize(o.t_ms, r) {
                        self.sessions.push(x);
                    }
                }
            }
        }
    }

    pub fn finish(mut self, last_t: i64) -> Vec<Session> {
        for s in self.det.flush(i64::MAX) {
            self.handle(s);
        }
        if let Some(x) = self.mgr.finalize(last_t, FinalizeReason::GameClosed) {
            self.sessions.push(x);
        }
        self.sessions
    }
}
