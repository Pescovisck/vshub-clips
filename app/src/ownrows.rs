//! Your own rows in the kill feed, followed while they're on screen.
//!
//! A row stays up for about seven seconds and is read twenty times. Over a
//! busy picture the other player's name comes out differently each time, and
//! by name alone that looks like one elim after another. But a row never
//! changes width, so your name in it starts and ends at the same place all the
//! time (of a name read only in part, one of the two is right), and
//! it only ever moves down, when a newer row comes in above it. That is enough
//! to tell the rows apart without reading the other name at all.

use crate::session::{Event, EventKind, EventStatus, Session};
use crate::text::name_similarity;
use crate::types::{Observation, OcrWord, Source};

/// Your name is this much like the word read.
const ME: f32 = 0.55;
/// At least one read of a row was this much like it, and nearly as long: the
/// start of another name can pass for the start of yours.
const SURELY_ME: f32 = 0.7;
const LONG_ENOUGH: f32 = 0.6;
/// Two reads of a name this much alike are of the same one.
const SAME_NAME: f32 = 0.7;
/// How far your name may move sideways within a row.
const SIDEWAYS: f32 = 0.0045;
/// Two words this close in height are in the same row; half of what's between
/// two rows.
const SAME_ROW: f32 = 0.012;
const HALF_ROW: f32 = 0.017;
/// A row is on screen for at most this long, and unread in between for less.
const LIFE_MS: i64 = 9_500;
const UNREAD_MS: i64 = 6_000;
/// A row up in a video's first moments, and gone this soon, is an older one: a
/// new one stays for about seven seconds.
const START_MS: i64 = 700;
const OLD_MS: i64 = 5_000;
/// An icon that is surely a known one.
const SURE: f32 = 0.75;
/// The colours of two teams are at least this far apart, of one team less.
const OTHER_TEAM: f32 = 70.0;
/// Your team keeps its color at least this long.
const SAME_COLOUR_MS: i64 = 60_000;
/// The popup in the middle of the screen comes with the row, or this long
/// before it could be read.
const POPUP_MS: i64 = 3_500;

/// One row with your name on the left, from when it came up.
#[derive(Debug, Clone)]
pub struct Row {
    pub first_ms: i64,
    pub last_ms: i64,
    /// The other name, every way it was read.
    pub names: Vec<String>,
    pub weapon: Option<String>,
    /// Whether it's an elim; false for a revive. None: no telling.
    pub kill: Option<bool>,
    /// It was up already when the video began, and for a while: what it shows
    /// happened before.
    pub before: bool,
    pub reads: usize,
    x: f32,
    /// Where your name ends.
    end: f32,
    /// Its height in the last two reads.
    y: [f32; 2],
    mine: bool,
    icons: Vec<String>,
    /// The colors of your name and of the other's.
    me_in: Vec<[u8; 3]>,
    other_in: Vec<[u8; 3]>,
}

struct Seen {
    x: f32,
    end: f32,
    y: f32,
    mine: bool,
    name: String,
    icon: Option<String>,
    me_in: Option<[u8; 3]>,
    other_in: Vec<[u8; 3]>,
}

fn middle(w: &OcrWord) -> f32 {
    w.y + w.h / 2.0
}

fn seen(o: &Observation, me: &str) -> Vec<Seen> {
    let long = me.split('#').next().unwrap_or(me).trim().chars().count() as f32;
    let words = || o.lines.iter().flat_map(|l| &l.words);
    let mut out: Vec<Seen> = words()
        // On the right it's you who went down.
        .filter(|w| w.x + w.w < 0.93 && name_similarity(&w.text, me) >= ME)
        .map(|w| {
            let mut other: Vec<&OcrWord> = words().filter(|x| (middle(x) - middle(w)).abs() < SAME_ROW && x.x > w.x + w.w + 0.01 && (x.w > 0.012 || x.text.chars().filter(|c| c.is_alphanumeric()).count() > 1)).collect();
            other.sort_by(|a, b| a.x.total_cmp(&b.x));
            Seen {
                x: w.x,
                end: w.x + w.w,
                y: middle(w),
                mine: name_similarity(&w.text, me) >= SURELY_ME && w.text.chars().count() as f32 >= LONG_ENOUGH * long,
                name: other.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join(" "),
                icon: o.icons.iter().filter(|i| (i.y - middle(w)).abs() < 0.014).find_map(|i| i.best.first().filter(|b| b.1 >= SURE)).map(|b| b.0.clone()),
                me_in: w.rgb,
                other_in: other.iter().filter_map(|x| x.rgb).collect(),
            }
        })
        .collect();
    out.sort_by(|a, b| b.y.total_cmp(&a.y));
    // Read in two pieces, your name is still there only once.
    out.dedup_by(|b, a| {
        let same = (a.y - b.y).abs() < SAME_ROW;
        if same && (b.mine, b.end - b.x) > (a.mine, a.end - a.x) {
            std::mem::swap(a, b);
        }
        same
    });
    out
}

impl Row {
    fn new(t: i64, s: &Seen) -> Self {
        Row { first_ms: t, last_ms: t, names: Vec::new(), weapon: None, kill: None, before: false, reads: 0, x: s.x, end: s.end, y: [s.y; 2], mine: false, icons: Vec::new(), me_in: Vec::new(), other_in: Vec::new() }
    }
    fn add(&mut self, t: i64, s: Seen) {
        (self.last_ms, self.y, self.reads) = (t, [self.y[1], s.y], self.reads + 1);
        self.mine |= s.mine;
        self.names.extend(Some(s.name).filter(|n| !n.is_empty()));
        self.icons.extend(s.icon);
        self.me_in.extend(s.me_in);
        self.other_in.extend(s.other_in);
    }
    /// How far sideways a name there is from this row's.
    fn beside(&self, x: f32, end: f32) -> f32 {
        (self.x - x).abs().min((self.end - end).abs())
    }
    fn likeness(&self, name: &str) -> f32 {
        self.names.iter().map(|n| name_similarity(n, name)).fold(0.0, f32::max)
    }
    /// What its reads make of it together; `team`: your team's color.
    fn weigh(&mut self, team: Option<[u8; 3]>) {
        let mut count: Vec<(&String, usize)> = Vec::new();
        for i in &self.icons {
            match count.iter_mut().find(|(n, _)| *n == i) {
                Some(c) => c.1 += 1,
                None => count.push((i, 1)),
            }
        }
        let icon = count.iter().rev().max_by_key(|c| c.1).map(|c| c.0.clone());
        let revive = |i: &String| i == "Defibrillator";
        self.weapon = icon.clone().filter(|i| !i.is_empty());
        let apart = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).map(|(p, q)| (*p as f32 - q as f32).powi(2)).sum::<f32>().sqrt();
        let mut far: Vec<f32> = team.map(|a| self.other_in.iter().map(|b| apart(a, *b)).collect()).unwrap_or_default();
        far.sort_by(f32::total_cmp);
        self.kill = match (far.get(far.len() / 2), &icon) {
            (Some(d), _) => Some(*d >= OTHER_TEAM),
            (None, Some(i)) if !i.is_empty() => Some(!revive(i)),
            _ => None,
        };
    }
}

fn middle_colour(seen: Vec<[u8; 3]>) -> Option<[u8; 3]> {
    let mid = |c: usize| {
        let mut v: Vec<u8> = seen.iter().map(|s| s[c]).collect();
        v.sort_unstable();
        v.get(v.len() / 2).copied()
    };
    Some([mid(0)?, mid(1)?, mid(2)?])
}

/// Your rows in these reads, in order.
pub fn rows(reads: &[Observation], me: &str) -> Vec<Row> {
    let mut all: Vec<Row> = Vec::new();
    // Which rows were seen at the same time: those are never the same one.
    let mut together: Vec<(usize, usize)> = Vec::new();
    for o in reads.iter().filter(|o| o.region == "killfeed") {
        let t = o.t_ms;
        let mut used: Vec<usize> = Vec::new();
        // The lowest is the oldest.
        for s in seen(o, me) {
            let fits = |r: &Row| t - r.first_ms <= LIFE_MS && t - r.last_ms <= UNREAD_MS && s.y >= r.y[0].min(r.y[1]) - HALF_ROW && r.beside(s.x, s.end) <= SIDEWAYS;
            // The one with that other name, or else the oldest.
            let fit: Vec<usize> = (0..all.len()).rev().take_while(|&k| t - all[k].first_ms <= LIFE_MS).filter(|k| !used.contains(k) && fits(&all[*k])).collect();
            let k = fit.iter().rev().copied().find(|&k| !s.name.is_empty() && all[k].likeness(&s.name) >= SAME_NAME).or(fit.last().copied());
            let k = k.unwrap_or_else(|| {
                all.push(Row::new(t, &s));
                all.len() - 1
            });
            together.extend(used.iter().map(|&u| (u.min(k), u.max(k))));
            used.push(k);
            all[k].add(t, s);
        }
    }
    // The whole feed sways while you turn, and a club tag can be read as part
    // of your name: the same name again elsewhere is the same row. (Taken out
    // again within one row's time, a player is there twice at once.)
    let mut into: Vec<usize> = (0..all.len()).collect();
    for b in 0..all.len() {
        for a in (0..b).rev() {
            if all[b].first_ms - all[a].first_ms > LIFE_MS {
                break;
            }
            let a = into[a];
            let (p, q) = (&all[a], &all[b]);
            let same = a != b && p.last_ms.max(q.last_ms) - p.first_ms <= LIFE_MS && !together.contains(&(a.min(b), a.max(b))) && (q.names.iter().any(|n| p.likeness(n) >= 0.6) || ((p.names.is_empty() || q.names.is_empty()) && p.beside(q.x, q.end) <= 2.0 * SIDEWAYS));
            if same {
                let q = all[b].clone();
                let p = &mut all[a];
                p.last_ms = p.last_ms.max(q.last_ms);
                p.reads += q.reads;
                p.mine |= q.mine;
                p.names.extend(q.names);
                p.icons.extend(q.icons);
                p.me_in.extend(q.me_in);
                p.other_in.extend(q.other_in);
                into[b] = a;
                let more: Vec<_> = together.iter().filter(|(x, y)| *x == b || *y == b).map(|&(x, y)| if x == b { y } else { x }).map(|o| (a.min(o), a.max(o))).collect();
                together.extend(more);
                break;
            }
        }
    }
    let mut n = 0;
    all.retain(|r| {
        n += 1;
        into[n - 1] == n - 1 && r.mine
    });
    // What's behind your name shines through a single read of it, so its color
    // is taken from all your rows around that time.
    for k in 0..all.len() {
        let near = |r: &&Row| (r.first_ms - all[k].first_ms).abs() <= SAME_COLOUR_MS;
        let team = middle_colour(all.iter().filter(near).flat_map(|r| r.me_in.iter().copied()).collect());
        all[k].weigh(team);
    }
    all.sort_by_key(|r| r.first_ms);
    let feed = || reads.iter().filter(|o| o.region == "killfeed").map(|o| o.t_ms);
    if let (Some(a), Some(z)) = (feed().min(), feed().max()) {
        for r in &mut all {
            r.before = r.first_ms - a <= START_MS && r.last_ms - r.first_ms < OLD_MS && z - r.last_ms > START_MS * 2;
        }
    }
    all
}

/// Makes your elims fit your rows in the kill feed: one for each, when it came
/// up, with its weapon. What's sure is confirmed; what rests on a single
/// misreadable read is left unverified.
pub fn settle(found: &mut [Session], rows: &[Row]) {
    let mut taken = vec![false; rows.len()];
    found.iter_mut().for_each(|s| s.settled = true);
    for m in found.iter_mut().flat_map(|s| &mut s.matches) {
        let live = |e: &Event| e.kind == EventKind::Elim && matches!(e.status, EventStatus::Confirmed | EventStatus::Unverified) && !e.user_locked;
        let mut order: Vec<usize> = (0..m.events.len()).filter(|&i| live(&m.events[i])).collect();
        // The ones with a name find their row first.
        order.sort_by_key(|&i| (m.events[i].detail.is_none(), m.events[i].t_ms));
        for i in order {
            let e = &mut m.events[i];
            let t = e.t_ms;
            let near = |r: &Row| (r.first_ms - POPUP_MS..=r.last_ms + 1_000).contains(&t);
            let read = e.raw_detail.as_deref().or(e.detail.as_deref());
            let named = read.and_then(|n| (0..rows.len()).filter(|&k| near(&rows[k])).map(|k| (k, rows[k].likeness(n))).filter(|x| x.1 >= 0.5).max_by(|a, b| a.1.total_cmp(&b.1).then((!taken[a.0]).cmp(&!taken[b.0])).then((rows[b.0].first_ms - t).abs().cmp(&(rows[a.0].first_ms - t).abs()))).map(|x| x.0));
            let elim = |k: &usize| rows[*k].kill != Some(false);
            let row = named.or_else(|| {
                if e.source == Source::Killfeed {
                    // Its name was only ever read like that once.
                    return (0..rows.len()).filter(|&k| (rows[k].first_ms..=rows[k].last_ms + 400).contains(&t)).filter(elim).max_by_key(|&k| (taken[k], rows[k].first_ms));
                }
                let at = |k: &usize| (rows[*k].first_ms - t).abs();
                (0..rows.len()).filter(|&k| !taken[k] && at(&k) <= POPUP_MS).filter(elim).min_by_key(at).or_else(|| (0..rows.len()).filter(|&k| taken[k] && at(&k) <= 1_000).min_by_key(at))
            });
            let Some(k) = row else {
                // No row of yours: a popup says it well enough alone.
                e.status = if e.source == Source::Killfeed { EventStatus::Unverified } else { EventStatus::Confirmed };
                continue;
            };
            let r = &rows[k];
            if r.before {
                e.status = EventStatus::Duplicate;
                continue;
            }
            if r.kill == Some(false) && e.source == Source::Killfeed {
                e.status = EventStatus::Misread;
                continue;
            }
            if taken[k] {
                // Two rows as wide as each other can swap reads. One that's
                // there all along with nothing else readable is this one.
                let spare = (0..rows.len()).find(|&j| !taken[j] && rows[j].kill.is_none() && rows[j].reads >= 5 && near(&rows[j]) && e.weapon.is_some());
                e.status = if spare.is_some() { EventStatus::Unverified } else { EventStatus::Duplicate };
                spare.into_iter().for_each(|j| taken[j] = true);
                continue;
            }
            taken[k] = true;
            e.t_ms = t.min(r.first_ms);
            e.weapon = r.weapon.clone().or(e.weapon.take());
            e.status = if r.reads > 1 || e.source != Source::Killfeed { EventStatus::Confirmed } else { EventStatus::Unverified };
        }
    }
    // Elims the names were never read well enough for.
    let mut next = found.iter().flat_map(|s| &s.matches).flat_map(|m| &m.events).map(|e| e.id).max().unwrap_or(0) + 1;
    for (k, r) in rows.iter().enumerate().filter(|(_, r)| r.kill == Some(true) && !r.before) {
        if taken[k] || (r.reads < 3 && r.names.is_empty()) || (r.reads < 2 && r.weapon.is_none()) {
            continue;
        }
        let Some(m) = found.iter_mut().flat_map(|s| &mut s.matches).min_by_key(|m| {
            let (a, b) = (m.started_ms, m.ended_ms.unwrap_or(i64::MAX));
            (a - r.first_ms).max(r.first_ms - b).max(0)
        }) else { continue };
        let who = m.lobby.players.iter().filter(|p| !p.is_player && p.team.as_deref() != Some(crate::lobby::OWN_SLOT)).map(|p| (p, r.likeness(&p.name))).filter(|x| x.1 >= 0.6).max_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0);
        let name = who.map(|p| p.name.clone()).or_else(|| r.names.iter().max_by_key(|n| n.len()).cloned());
        let team = who.and_then(|p| p.team.clone());
        m.events.push(Event { id: next, t_ms: r.first_ms, kind: EventKind::Elim, detail: name, raw_detail: None, team, weapon: r.weapon.clone(), source: Source::Killfeed, confidence: 0.7, status: if r.reads >= 3 { EventStatus::Confirmed } else { EventStatus::Unverified }, range_start_ms: None, user_locked: false, user_who: None });
        next += 1;
    }
    for m in found.iter_mut().flat_map(|s| &mut s.matches) {
        m.events.sort_by_key(|e| e.t_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::OcrLine;
    use crate::weapon::IconRead;

    const RED: [u8; 3] = [230, 60, 60];
    const BLUE: [u8; 3] = [60, 120, 230];

    /// One read of the kill feed: (your x, height, the other name, its color, weapon).
    fn read(t_ms: i64, rows: &[(f32, f32, &str, [u8; 3], &str)]) -> Observation {
        let word = |text: &str, x: f32, y: f32, w: f32, rgb| OcrWord { text: text.into(), x, y: y - 0.008, w, h: 0.016, rgb: Some(rgb) };
        Observation {
            t_ms,
            region: "killfeed".into(),
            lines: rows.iter().map(|r| OcrLine::from_words(vec![word("Lanternfish", r.0, r.1, 0.06, BLUE), word(r.2, 0.92, r.1, 0.05, r.3)])).collect(),
            icons: rows.iter().map(|r| IconRead { y: r.1, best: vec![(r.4.into(), 0.9)], cut: None }).collect(),
        }
    }

    fn game(elims: &[(i64, &str)]) -> Vec<Session> {
        let mut s = Session::new(0, "Lanternfish");
        let mut m = crate::import::blank(0, 60_000);
        m.events = elims.iter().enumerate().map(|(i, (t, who))| Event { id: i as u32, t_ms: *t, kind: EventKind::Elim, detail: Some((*who).into()), raw_detail: None, team: None, weapon: None, source: Source::Killfeed, confidence: 0.8, status: EventStatus::Confirmed, range_start_ms: None, user_locked: false, user_who: None }).collect();
        s.matches.push(m);
        vec![s]
    }

    fn elims(s: &[Session]) -> Vec<(i64, Option<&str>)> {
        s[0].matches[0].events.iter().filter(|e| e.kind == EventKind::Elim && matches!(e.status, EventStatus::Confirmed | EventStatus::Unverified)).map(|e| (e.t_ms, e.weapon.as_deref())).collect()
    }

    #[test]
    fn a_row_read_in_many_ways_is_one_elim() {
        let names = ["Copperhead", "C0pp3rhcad", "Gqzcrhxxo", "Copperhead", "Wmmrnh"];
        let reads: Vec<_> = names.iter().enumerate().map(|(i, n)| read(1_000 + i as i64 * 400, &[(0.80, if i < 3 { 0.041 } else { 0.075 }, n, RED, "SH1900")])).collect();
        let r = rows(&reads, "Lanternfish");
        assert_eq!((r.len(), r[0].reads, r[0].kill, r[0].weapon.as_deref()), (1, 5, Some(true), Some("SH1900")));
        let mut s = game(&[(1_000, "Copperhead"), (1_800, "Gqzcrhxxo"), (2_600, "Wmmrnh")]);
        settle(&mut s, &r);
        assert!(s[0].settled);
        assert_eq!(elims(&s), [(1_000, Some("SH1900"))]);
    }

    #[test]
    fn the_same_player_again_is_another_elim() {
        let mut reads: Vec<_> = (0..4).map(|i| read(1_000 + i * 400, &[(0.80, 0.041, "Copperhead", RED, "SH1900")])).collect();
        reads.extend((0..4).map(|i| read(2_600 + i * 400, &[(0.80, 0.075, "Copperhead", RED, "SH1900"), (0.80, 0.041, "Copperhead", RED, "M11")])));
        let r = rows(&reads, "Lanternfish");
        assert_eq!(r.len(), 2);
        // The second was never told from the first by name.
        let mut s = game(&[(1_000, "Copperhead")]);
        settle(&mut s, &r);
        assert_eq!(elims(&s), [(1_000, Some("SH1900")), (2_600, Some("M11"))]);
    }

    #[test]
    fn a_teammate_brought_back_is_no_elim() {
        let reads: Vec<_> = (0..4).map(|i| read(1_000 + i * 400, &[(0.80, 0.041, "Juniper", BLUE, "Defibrillator")])).collect();
        let r = rows(&reads, "Lanternfish");
        assert_eq!((r.len(), r[0].kill), (1, Some(false)));
        let mut s = game(&[(1_000, "Juniper")]);
        settle(&mut s, &r);
        assert_eq!(elims(&s), []);
    }

    #[test]
    fn an_elim_without_a_row_is_left_to_check() {
        let mut s = game(&[(5_000, "Copperhead")]);
        settle(&mut s, &[]);
        assert_eq!(s[0].matches[0].events[0].status, EventStatus::Unverified);
    }
}
