//! Reads saved matches again from their footage, for what older versions of
//! the app didn't read live. Each `Part` says which moments it needs; the
//! footage is gone through once for all of them. Runs in the background while
//! THE FINALS is closed, once per part and report.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;

use crate::detector::{Detector, parse_rows};
use crate::hud::HudProfile;
use crate::lobby::{KillRec, RosterRead, RosterRow};
use crate::ocr::{self, Image, Ocr};
use crate::session::{Match, ScoreSnapshot, Session, row_likeness};
use crate::store::Store;
use crate::types::{Observation, OcrLine, Signal};
use crate::video::VideoReader;

/// Moments to read, and what to read in them. `from_ms == to_ms` is one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    pub regions: &'static [&'static str],
    pub from_ms: i64,
    pub to_ms: i64,
    pub every_ms: i64,
}

/// Something to fill in from the footage. A new one is made for each report.
pub trait Part {
    /// Its key in `Session::rewatched`.
    fn name(&self) -> &'static str;
    /// Raise it to have every report read again.
    fn version(&self) -> u32;
    /// What it needs to see; empty when the report lacks nothing.
    fn wants(&self, s: &Session) -> Vec<Want>;
    /// Every frame asked for, in order: the prepared (1080p) frame, and what
    /// was read in it (another part's regions too, if it asked for the same frame).
    fn look(&mut self, img: &Image, seen: &[Observation]);
    /// Puts what was found on the report as it is now (it may have been
    /// edited meanwhile). True if that changed it.
    fn apply(&mut self, s: &mut Session) -> bool;
}

fn parts() -> Vec<Box<dyn Part>> {
    vec![Box::new(Weapons::default()), Box::new(Unsure::default()), Box::new(Boards::default())]
}

/// The parts this report hasn't had, with what each needs.
fn due(s: &Session, footage: &[(i64, i64)]) -> Vec<(Box<dyn Part>, Vec<Want>)> {
    if s.footage_deleted || s.ended_ms.is_none() {
        return Vec::new();
    }
    let filmed = |w: &Want| footage.iter().any(|&(a, b)| w.from_ms < b && w.to_ms >= a);
    parts()
        .into_iter()
        .filter(|p| s.rewatched.get(p.name()).copied().unwrap_or(0) < p.version())
        .map(|p| {
            let wants = p.wants(s).into_iter().filter(filmed).collect::<Vec<_>>();
            (p, wants)
        })
        .filter(|(_, w)| !w.is_empty())
        .collect()
}

fn footage(store: &Store, s: &Session) -> Vec<(i64, i64, PathBuf)> {
    let mut v: Vec<_> = s.chunks.iter().map(|c| (c.start_ms, c.end_ms, store.chunk_path(&c.file))).filter(|(_, _, p)| p.exists()).collect();
    v.sort();
    v
}

fn spans(footage: &[(i64, i64, PathBuf)]) -> Vec<(i64, i64)> {
    footage.iter().map(|f| (f.0, f.1)).collect()
}

/// Is there anything to fill in for this report, and footage to do it from?
pub fn pending(store: &Store, s: &Session) -> bool {
    !due(s, &spans(&footage(store, s))).is_empty()
}

/// One frame to read: when, which regions, and for which parts.
#[derive(Debug, PartialEq)]
struct Stop {
    t: i64,
    regions: Vec<&'static str>,
    parts: Vec<usize>,
}

/// Frames this close together are read once.
const SAME_FRAME_MS: i64 = 40;

/// Every frame the parts want, in order.
fn stops(wants: &[Vec<Want>]) -> Vec<Stop> {
    let mut all: Vec<(i64, &'static [&'static str], usize)> = Vec::new();
    for (i, ws) in wants.iter().enumerate() {
        for w in ws {
            let mut t = w.from_ms;
            while t <= w.to_ms {
                all.push((t, w.regions, i));
                t += w.every_ms.max(1);
            }
        }
    }
    all.sort_by_key(|x| (x.0, x.2));
    let mut out: Vec<Stop> = Vec::new();
    for (t, regions, part) in all {
        if out.last().is_none_or(|s| t - s.t > SAME_FRAME_MS) {
            out.push(Stop { t, regions: Vec::new(), parts: Vec::new() });
        }
        let s = out.last_mut().unwrap();
        s.regions.extend(regions.iter().filter(|r| !s.regions.contains(r)).copied().collect::<Vec<_>>());
        if !s.parts.contains(&part) {
            s.parts.push(part);
        }
    }
    out
}

/// Fills in one report. The updated report if anything changed. An error when
/// `stop` said so: nothing is saved then, and it starts over another time.
pub fn run(store: &Store, id: &str, stop: &dyn Fn() -> bool) -> Result<Option<Session>> {
    let s = store.load_session(id)?;
    let film = footage(store, &s);
    let (mut parts, wants): (Vec<_>, Vec<_>) = due(&s, &spans(&film)).into_iter().unzip();
    if parts.is_empty() {
        return Ok(None);
    }
    let Some(_claim) = crate::postmatch::Claim::take(id) else { anyhow::bail!("another pass over it is running") };
    let started = std::time::Instant::now();
    let read = watch(&s, &film, &stops(&wants), &mut parts, stop)?;
    // Not while an answer of yours is being saved.
    let _one = crate::confirm::editing();
    let mut cur = store.load_session(id)?;
    let mut changed = false;
    for p in &mut parts {
        changed |= p.apply(&mut cur);
        cur.rewatched.insert(p.name().into(), p.version());
    }
    if changed {
        cur.recompute();
    }
    store.save_session(&cur)?;
    log::info!("rewatch {id}: {read} frames read in {:.0} s, {}", started.elapsed().as_secs_f32(), if changed { "report filled in" } else { "nothing new" });
    Ok(changed.then_some(cur))
}

fn watch(s: &Session, film: &[(i64, i64, PathBuf)], stops: &[Stop], parts: &mut [Box<dyn Part>], stop: &dyn Fn() -> bool) -> Result<usize> {
    let prof = HudProfile::default_profile();
    let engine = Ocr::new()?;
    let regions = ocr::region_order(&prof);
    let layout = crate::layout::current();
    let mut read = 0;
    let mut next = 0;
    for (start, end, path) in film {
        while stops.get(next).is_some_and(|x| x.t < *start) {
            next += 1; // between two files: not recorded
        }
        let here = stops[next..].iter().take_while(|x| x.t < *end).count();
        let mine = &stops[next..next + here];
        next += here;
        if mine.is_empty() {
            continue;
        }
        let mut video = match VideoReader::open(path) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("rewatch: {e:#}");
                continue;
            }
        };
        let at: Vec<i64> = mine.iter().map(|x| x.t - start).collect();
        video.frames_at(&at, stop, &mut |i, t, img| {
            let raw = std::sync::Arc::new(img);
            let frame = ocr::prepare(&raw, &layout);
            let want = &mine[i];
            let mut seen = Vec::new();
            for (name, r) in regions.iter().filter(|(n, _)| want.regions.contains(&n.as_str())) {
                seen.push(ocr::observe(&engine, &prof, name, r, &frame, start + t)?);
            }
            for p in &want.parts {
                parts[*p].look(&frame, &seen);
            }
            read += 1;
            Ok(())
        })?;
    }
    ocr::clear_prepared();
    log::debug!("rewatch {}: {} of {} frames", s.id, read, stops.len());
    Ok(read)
}

// ------------------------------------------------------------- weapons

/// The weapon of each kill, in matches recorded before the app read them.
#[derive(Default)]
struct Weapons {
    det: Option<Detector>,
    /// Kill feed rows with a weapon: (first read, killer, victim) and weapon.
    rows: BTreeMap<(i64, String, String), String>,
    /// Where every row was on screen, and its icon if that had no name.
    left: BTreeMap<(i64, String, String), ((i64, f32, f32), Option<String>)>,
}

/// A kill needing its weapon.
fn lacks_weapon(k: &KillRec) -> bool {
    k.weapon.is_none() && !k.revive && !k.duplicate && !k.team_wipe && !k.self_kill
}
/// Read as often as live. A row stays up for about six seconds.
const FEED_EVERY_MS: i64 = 340;
const FEED_BEFORE_MS: i64 = 700;
const FEED_AFTER_MS: i64 = 5_000;
/// The same row read live and here starts this close together.
const SAME_ROW_MS: i64 = 5_000;

impl Part for Weapons {
    fn name(&self) -> &'static str {
        "weapons"
    }
    fn version(&self) -> u32 {
        1
    }
    fn wants(&self, s: &Session) -> Vec<Want> {
        // A match with weapons was read live, better than its video can be.
        let old = |m: &&Match| m.kills.iter().all(|k| k.weapon.is_none());
        feed_at(s.matches.iter().filter(old).flat_map(|m| &m.kills).filter(|k| lacks_weapon(k)).map(|k| k.t_ms).collect())
    }
    fn look(&mut self, _img: &Image, seen: &[Observation]) {
        // Who you are doesn't matter here: every row counts the same.
        let det = self.det.get_or_insert_with(|| Detector::new(HudProfile::default_profile(), ""));
        let sigs: Vec<Signal> = seen.iter().filter(|o| o.region == "killfeed").flat_map(|o| det.feed(o)).collect();
        self.take(sigs);
    }
    fn apply(&mut self, s: &mut Session) -> bool {
        let last = self.det.as_mut().map(|d| d.flush(i64::MAX)).unwrap_or_default();
        self.take(last);
        let mut changed = false;
        for (key, weapon) in &self.rows {
            if let Some(k) = same_row(s, key).filter(|k| (k.weapon.is_none() || k.weapon_taught) && !k.revive && !k.team_wipe && !k.self_kill) {
                (k.weapon, k.weapon_taught) = (Some(weapon.clone()), false);
                changed = true;
            }
        }
        for (key, (seen, icon)) in &self.left {
            if let Some(k) = same_row(s, key).filter(|k| k.seen.is_none()) {
                k.seen = Some(*seen);
                k.icon = icon.clone().filter(|_| k.weapon.is_none());
                changed = true;
            }
        }
        changed
    }
}

/// Out of every row then, the one it's most like: a revive or a row that has
/// its weapon takes it away from the others.
fn same_row<'a>(s: &'a mut Session, (t, killer, victim): &(i64, String, String)) -> Option<&'a mut KillRec> {
    s.matches
        .iter_mut()
        .flat_map(|m| &mut m.kills)
        .filter(|k| (k.t_ms - t).abs() <= SAME_ROW_MS)
        .map(|k| (row_likeness(k, killer, victim), (k.t_ms - t).abs(), k))
        .filter(|(like, ..)| *like >= 1.2)
        .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
        .map(|(_, _, k)| k)
}

impl Weapons {
    fn take(&mut self, sigs: Vec<Signal>) {
        for sig in sigs {
            match sig {
                Signal::Weapon { t, killer, victim, weapon: Some(w) } => drop(self.rows.insert((t, killer, victim), w)),
                Signal::Weapon { t, killer, victim, weapon: None } => drop(self.rows.remove(&(t, killer, victim))),
                Signal::Row { t, killer, victim, at, x, y, icon } => drop(self.left.insert((t, killer, victim), ((at, x, y), icon))),
                _ => {}
            }
        }
    }
}

/// The moments of the kill feed around these times.
fn feed_at(mut at: Vec<i64>) -> Vec<Want> {
    at.sort();
    let mut out: Vec<Want> = Vec::new();
    for t in at {
        let (from_ms, to_ms) = (t - FEED_BEFORE_MS, t + FEED_AFTER_MS);
        match out.last_mut() {
            Some(w) if from_ms <= w.to_ms + FEED_EVERY_MS => w.to_ms = to_ms,
            _ => out.push(Want { regions: &["killfeed"], from_ms, to_ms, every_ms: FEED_EVERY_MS }),
        }
    }
    out
}

/// Rows with a name or an icon nobody could make out, in matches recorded
/// before the app kept where they were and what they looked like, so it can
/// ask you (`confirm`).
#[derive(Default)]
struct Unsure(Weapons);

impl Part for Unsure {
    fn name(&self) -> &'static str {
        "unsure"
    }
    fn version(&self) -> u32 {
        1
    }
    fn wants(&self, s: &Session) -> Vec<Want> {
        let unsure = |m: &Match, k: &KillRec| {
            let known = |n: &Option<String>| m.lobby.players.iter().any(|p| Some(&p.name) == n.as_ref());
            k.seen.is_none() && !k.duplicate && !k.team_wipe && !k.self_kill && ((k.weapon.is_none() && !k.revive) || known(&k.killer) != known(&k.victim))
        };
        feed_at(s.matches.iter().flat_map(|m| m.kills.iter().filter(move |k| unsure(m, k))).map(|k| k.t_ms).collect())
    }
    fn look(&mut self, img: &Image, seen: &[Observation]) {
        self.0.look(img, seen);
    }
    fn apply(&mut self, s: &mut Session) -> bool {
        self.0.apply(s)
    }
}

// ---------------------------------------------------------- scoreboards

/// Everyone's revives, club and ID, in matches recorded before the app read
/// them. The scoreboard was seen then, so its moments are known.
#[derive(Default)]
struct Boards {
    reads: Vec<(i64, Vec<OcrLine>)>,
}

/// Reads this far apart are of two openings of the scoreboard.
const OPENING_MS: i64 = 3_000;
/// Openings read a match: the last ones for the final numbers, the others
/// spread over it for whoever left early.
const LAST_OPENINGS: usize = 4;
const OTHER_OPENINGS: usize = 10;

/// The moment to read in each opening of a match's scoreboard worth reading.
fn openings(m: &Match) -> Vec<i64> {
    let mut at: Vec<i64> = m.roster_reads.iter().map(|r| r.t_ms).chain(m.scoreboards.iter().map(|s| s.t_ms)).collect();
    at.sort();
    // The last read of each: by then the board has stopped sliding in.
    let mut last: Vec<i64> = Vec::new();
    for t in at {
        match last.last_mut() {
            Some(l) if t - *l < OPENING_MS => *l = t,
            _ => last.push(t),
        }
    }
    let tail = last.split_off(last.len().saturating_sub(LAST_OPENINGS));
    let n = last.len();
    let mut out: Vec<i64> = if n <= OTHER_OPENINGS { last } else { (0..OTHER_OPENINGS).map(|i| last[i * n / OTHER_OPENINGS]).collect() };
    out.extend(tail);
    out
}

/// Puts one read of the board on the match it was seen in. `no_revives`: the
/// matches (by place) whose live reads never got your own.
fn add_board(s: &mut Session, t: i64, rows: Vec<RosterRow>, no_revives: &[usize]) -> bool {
    // Another panel in its place ("Earn 20,000 Support Score") has no IDs.
    if rows.len() < 2 || rows.iter().filter(|r| r.id.is_some()).count() * 2 <= rows.len() {
        return false;
    }
    let seen = |m: &Match| m.roster_reads.iter().map(|r| r.t_ms).chain(m.scoreboards.iter().map(|x| x.t_ms)).any(|x| (x - t).abs() <= SAME_FRAME_MS);
    let Some((i, m)) = s.matches.iter_mut().enumerate().find(|(_, m)| seen(m)) else { return false };
    // Your own numbers too, where the live reads never got your revives.
    let mut own = false;
    if let Some(me) = rows.iter().find(|r| r.own && r.id.is_some() && r.stats.revives.is_some()) {
        if no_revives.contains(&i) {
            m.scoreboards.push(ScoreSnapshot { t_ms: t, row: me.stats.clone(), rejected: false, final_screen: false });
            m.scoreboards.sort_by_key(|x| x.t_ms);
            own = true;
        }
    }
    // The same picture read live: this one takes its place, unless it saw less.
    let live = m.roster_reads.iter().position(|r| (r.t_ms - t).abs() <= SAME_FRAME_MS && r.rows.iter().any(|x| x.cells));
    match live {
        Some(i) if m.roster_reads[i].rows.len() > rows.len() || m.roster_reads[i].rows.iter().any(|r| r.id.is_some()) => return own,
        Some(i) => m.roster_reads[i].rows = rows,
        None => {
            m.roster_reads.push(RosterRead { t_ms: t, rows, teams: Vec::new() });
            m.roster_reads.sort_by_key(|r| r.t_ms);
        }
    }
    true
}

impl Part for Boards {
    fn name(&self) -> &'static str {
        "boards"
    }
    fn version(&self) -> u32 {
        1
    }
    fn wants(&self, s: &Session) -> Vec<Want> {
        let old = |m: &&Match| m.roster_reads.iter().flat_map(|r| &r.rows).all(|r| r.id.is_none());
        let mut at: Vec<i64> = s.matches.iter().filter(old).flat_map(openings).collect();
        at.sort();
        // The whole screen first: it says where the board is.
        at.into_iter().map(|t| Want { regions: &["full", "sb_rows"], from_ms: t, to_ms: t, every_ms: 1 }).collect()
    }
    fn look(&mut self, _img: &Image, seen: &[Observation]) {
        self.reads.extend(seen.iter().filter(|o| o.region == "sb_rows").map(|o| (o.t_ms, o.lines.clone())));
    }
    fn apply(&mut self, s: &mut Session) -> bool {
        let prof = HudProfile::default_profile();
        let no_revives: Vec<usize> = (0..s.matches.len()).filter(|&i| s.matches[i].scoreboards.iter().all(|x| x.row.revives.is_none())).collect();
        let mut changed = false;
        for (t, lines) in &self.reads {
            if let Some(rows) = parse_rows(&prof, &s.player_name, lines) {
                changed |= add_board(s, *t, rows, &no_revives);
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kill(t_ms: i64, killer: &str, victim: &str) -> KillRec {
        KillRec { t_ms, killer_raw: killer.into(), victim_raw: victim.into(), killer: Some(killer.into()), victim: Some(victim.into()), ..Default::default() }
    }
    fn game(kills: Vec<KillRec>) -> Session {
        let mut s = Session::new(0, "Ranger");
        let m = serde_json::json!({"index": 1, "label": "Match 1", "started_ms": 0, "ended_ms": 600_000, "end_kind": null, "events": [], "scoreboards": [], "stats": s.totals});
        s.matches.push(serde_json::from_value(m).unwrap());
        s.matches[0].kills = kills;
        s.ended_ms = Some(600_000);
        s
    }

    #[test]
    fn frames_wanted_twice_are_read_once() {
        let feed = Want { regions: &["killfeed"], from_ms: 1_000, to_ms: 1_700, every_ms: 340 };
        let board = |t| Want { regions: &["full", "sb_rows"], from_ms: t, to_ms: t, every_ms: 1 };
        let s = stops(&[vec![feed], vec![board(1_350), board(9_000)]]);
        assert_eq!(s.iter().map(|x| x.t).collect::<Vec<_>>(), [1_000, 1_340, 1_680, 9_000]);
        assert_eq!((s[1].regions.as_slice(), s[1].parts.as_slice()), (&["killfeed", "full", "sb_rows"][..], &[0, 1][..]));
        assert_eq!((s[3].regions.as_slice(), s[3].parts.as_slice()), (&["full", "sb_rows"][..], &[1][..]));
    }

    #[test]
    fn only_matches_without_weapons_are_watched() {
        let mut s = game(vec![kill(100_000, "Ranger", "Harrow"), kill(103_000, "Moss", "Okapi"), kill(300_000, "Harrow", "Moss"), KillRec { revive: true, ..kill(400_000, "Moss", "Ranger") }]);
        let w = Weapons::default().wants(&s);
        assert_eq!(w.iter().map(|w| (w.from_ms, w.to_ms)).collect::<Vec<_>>(), [(99_300, 108_000), (299_300, 305_000)]);
        // Only what has footage, and only once.
        let due_in = |s: &Session, film: &[(i64, i64)]| due(s, film).iter().find(|d| d.0.name() == "weapons").map_or(0, |d| d.1.len());
        assert_eq!((due_in(&s, &[(0, 200_000)]), due_in(&s, &[(0, 600_000)]), due_in(&s, &[(310_000, 600_000)])), (1, 2, 0));
        s.rewatched.insert("weapons".into(), 1);
        assert_eq!(due_in(&s, &[(0, 600_000)]), 0);
        s.rewatched.clear();
        s.matches[0].kills[2].weapon = Some("AKM".into());
        assert_eq!(due_in(&s, &[(0, 600_000)]), 0);
    }

    #[test]
    fn rows_to_ask_about_are_watched_once_more() {
        let seen = Some((100_500, 0.8, 0.05));
        // No weapon and never placed; no weapon but placed; all there.
        let mut s = game(vec![kill(100_000, "Ranger", "Harrow"), KillRec { seen, ..kill(200_000, "Moss", "Okapi") }, KillRec { weapon: Some("AKM".into()), ..kill(300_000, "Harrow", "Moss") }]);
        let w = Unsure::default().wants(&s);
        assert_eq!(w.iter().map(|w| w.from_ms).collect::<Vec<_>>(), [99_300]);
        let due = |s: &Session| due(s, &[(0, 600_000)]).iter().any(|d| d.0.name() == "unsure");
        assert!(due(&s));
        s.rewatched.insert("unsure".into(), 1);
        assert!(!due(&s));
    }

    #[test]
    fn a_weapon_goes_to_the_row_it_was_read_in() {
        let mut s = game(vec![kill(100_000, "Ranger", "Harrow"), kill(101_000, "Ranger", "Okapi"), KillRec { revive: true, ..kill(102_000, "Moss", "Juno") }, kill(200_000, "Ranger", "Harrow")]);
        let row = |t, a: &str, b: &str, w: &str| ((t, a.to_string(), b.to_string()), w.to_string());
        let mut p = Weapons { det: None, left: BTreeMap::new(), rows: BTreeMap::from([row(100_400, "Ranqer", "Harrow", "AKM"), row(101_900, "Moss", "Juno", "Defibrillator"), row(150_000, "Ranger", "Harrow", "Bow")]) };
        assert!(p.apply(&mut s));
        let got: Vec<_> = s.matches[0].kills.iter().map(|k| k.weapon.as_deref()).collect();
        assert_eq!(got, [Some("AKM"), None, None, None]);
        assert!(!p.apply(&mut s), "twice changes nothing");
    }
    fn board(t_ms: i64, id: Option<&str>, names: &[&str]) -> RosterRead {
        let row = |n: &&str| serde_json::from_value(serde_json::json!({"name": n, "own": false, "stats": {}, "cells": true, "id": id})).unwrap();
        RosterRead { t_ms, rows: names.iter().map(row).collect(), teams: vec![] }
    }

    #[test]
    fn the_scoreboard_is_read_once_an_opening() {
        let mut s = game(vec![]);
        // Twenty openings of three reads each.
        s.matches[0].roster_reads = (0..60).map(|i| board(20_000 * (i / 3 + 1) + 500 * (i % 3), None, &["HARROW", "OKAPI"])).collect();
        let w: Vec<i64> = Boards::default().wants(&s).iter().map(|w| w.from_ms).collect();
        assert_eq!(w.len(), LAST_OPENINGS + OTHER_OPENINGS);
        assert_eq!((w[0], &w[10..]), (21_000, &[341_000, 361_000, 381_000, 401_000][..]));
        s.matches[0].roster_reads.push(board(500_000, Some("1470"), &["HARROW", "OKAPI"]));
        assert!(Boards::default().wants(&s).is_empty(), "read live with IDs");
    }

    #[test]
    fn a_new_read_takes_the_old_ones_place_unless_it_saw_less() {
        let mut s = game(vec![]);
        s.matches[0].roster_reads = vec![board(10_000, None, &["HARROW", "OKAPI"]), board(20_000, None, &["HARROW", "OKAPI", "JUNO"])];
        let new = |t, id, names: &[&str]| board(t, id, names).rows;
        assert!(add_board(&mut s, 10_000, new(10_000, Some("1470"), &["HARROW", "OKAPI"]), &[]));
        assert!(!add_board(&mut s, 20_000, new(20_000, Some("1470"), &["HARROW", "OKAPI"]), &[]));
        assert!(!add_board(&mut s, 10_000, new(10_000, None, &["HARROW", "OKAPI"]), &[]), "no board there");
        assert!(!add_board(&mut s, 90_000, new(90_000, Some("1470"), &["HARROW", "OKAPI"]), &[]), "never seen then");
        let r = &s.matches[0].roster_reads;
        assert_eq!((r.len(), r[0].rows[0].id.as_deref(), r[1].rows.len()), (2, Some("1470"), 3));
    }

    #[test]
    fn your_own_revives_come_from_the_new_reads() {
        let mut s = game(vec![]);
        s.matches[0].roster_reads = vec![board(10_000, None, &["RANGER", "OKAPI"])];
        let mut rows = board(10_000, Some("1470"), &["RANGER", "OKAPI"]).rows;
        rows[0].own = true;
        rows[0].stats.revives = Some(5);
        let mut other = s.clone();
        assert!(add_board(&mut s, 10_000, rows.clone(), &[0]) && add_board(&mut other, 10_000, rows, &[]));
        assert_eq!(s.matches[0].scoreboards.iter().map(|x| x.row.revives).collect::<Vec<_>>(), [Some(5)]);
        assert!(other.matches[0].scoreboards.is_empty(), "read live already");
    }

    #[test]
    fn another_panel_in_the_boards_place_isnt_one() {
        let mut s = game(vec![]);
        s.matches[0].roster_reads = vec![board(10_000, None, &["HARROW", "OKAPI"])];
        let mut rows = board(10_000, None, &["VISOR", "UMBRA"]).rows;
        rows[0].id = Some("1470".into());
        assert!(!add_board(&mut s, 10_000, rows, &[]));
    }
}
