//! The best moments of a match, found from the events already read off the
//! screen: elims close together, team wipes, paybacks, revives, the elim that
//! won it; and from the player laughing or shouting. Each comes with the stretch of footage to show; nothing is stored,
//! so a corrected report has corrected moments.

use serde::Serialize;

use crate::lobby::{LobbyEvent, LobbyEventKind, DEAD_MS, OWN_SLOT};
use crate::session::{Event, EventKind, EventStatus, Match, Session};
use crate::types::EndKind;
use crate::voice::{Reaction, ReactionKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MomentKind {
    /// A whole team down, two or more of them by you.
    TeamWipe,
    /// Elims one after another.
    Elims,
    /// The last elim before a win.
    Winner,
    /// Got back at the player who took you out.
    Payback,
    /// Teammates picked up one after another.
    Revives,
    /// The player laughed, or got loud, at something.
    Laugh,
    Shout,
    /// Marked by the player.
    Marked,
    /// One elim on its own, from an old recording.
    Elim,
    /// A clip nothing was read from.
    Clip,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Moment {
    pub kind: MomentKind,
    /// How many elims or revives.
    pub count: u32,
    /// How many teams went down in it.
    pub wipes: u32,
    /// From the first of them (or the death paid back) to the last.
    pub span_ms: i64,
    /// The other player, for a payback.
    pub who: Option<String>,
    /// What else happened in it.
    pub also: Vec<MomentKind>,
    /// The weapon of each of your elims in it, in order (None: not known).
    pub weapons: Vec<Option<String>>,
    /// The part of the footage to show.
    pub from_ms: i64,
    pub to_ms: i64,
    /// Better moments score higher.
    pub score: u32,
    /// Your last elim in it, for slow motion and a zoom in a reel.
    pub big_ms: Option<i64>,
    /// When each thing that counts in it happened, in order.
    #[serde(skip)]
    at: Vec<i64>,
}

impl Moment {
    /// When the last of it happened.
    pub fn peak_ms(&self) -> i64 {
        self.at[self.at.len() - 1]
    }
}

/// Elims this close together belong to one moment.
const ELIM_GAP: i64 = 10_000;
const REVIVE_GAP: i64 = 12_000;
/// A kill feed row stays up this long, and can be read again until then.
const REREAD: i64 = 8_000;
/// Your elims this long before a wipe were part of it: a little longer than a
/// player stays down.
const WIPE_BEFORE: i64 = DEAD_MS + 15_000;
/// The kill feed says a team is down within this of its last player.
const WIPE_ROW: i64 = 20_000;
const PAYBACK: i64 = 30_000;
/// Two of you taking each other out at once: the feed can say it either way
/// round, and it isn't a payback.
const TRADE: i64 = 1_000;
/// A win this soon after your elim.
const WIN_AFTER: i64 = 30_000;
/// Shown before the first event, for the fight that led to it, and after the
/// last.
const LEAD: i64 = 8_000;
const TAIL: i64 = 4_000;
/// A win is shown too: WINNERS comes up 5 to 11 s after the last elim.
const WIN_TAIL: i64 = 14_000;
/// Shown before you laughed or shouted, for what it was about, and after.
const REACT_LEAD: i64 = 10_000;
const REACT_TAIL: i64 = 2_000;
/// A match has at most this many moments that are only a reaction.
const REACTIONS: usize = 3;
/// Moments that share footage become one, up to this long.
const LONGEST: i64 = 60_000;

/// The moments of a game that can be watched, best first. `footage` is the
/// start and end of each file still there.
pub fn moments(s: &Session, footage: &[(i64, i64)]) -> Vec<Moment> {
    let mut out: Vec<Moment> = s.matches.iter().flat_map(|m| of_match(m, &s.reactions, s.settled)).filter(|m| shown(m, footage)).collect();
    out.sort_by_key(|m| (std::cmp::Reverse(m.score), m.from_ms));
    out
}

/// Your elims with a known weapon that are in none of the moments `found`, each
/// on its own: for a video about one weapon.
pub fn singles(s: &Session, footage: &[(i64, i64)], found: &[Moment]) -> Vec<Moment> {
    let mut out: Vec<Moment> = Vec::new();
    let mut shown_to = i64::MIN;
    for e in own_elims(s) {
        if e.weapon.is_none() || found.iter().any(|m| (m.from_ms..=m.to_ms).contains(&e.t_ms)) {
            continue;
        }
        let mut x = moment(MomentKind::Elim, 1, vec![e.t_ms], 5);
        if !shown(&x, footage) {
            continue;
        }
        x.weapons = vec![e.weapon.clone()];
        x.big_ms = Some(e.t_ms);
        // Nothing is shown twice.
        x.from_ms = x.from_ms.max(shown_to);
        shown_to = x.to_ms;
        out.push(x);
    }
    out
}

/// A clip someone cut already: all of it, named after the best thing in it.
pub fn whole(s: &Session, (from_ms, to_ms): (i64, i64)) -> Moment {
    let footage = [(from_ms, to_ms)];
    let elims: Vec<Event> = own_elims(s).into_iter().filter(|e| (from_ms..=to_ms).contains(&e.t_ms)).collect();
    let mut best = moments(s, &footage).into_iter().next().unwrap_or_else(|| match elims.last() {
        Some(e) => moment(MomentKind::Elim, 1, vec![e.t_ms], 25),
        None => moment(MomentKind::Clip, 1, vec![(from_ms + to_ms) / 2], 20),
    });
    // Every elim in it counts, also the ones too far apart for one moment.
    if elims.len() > 1 && matches!(best.kind, MomentKind::Elim | MomentKind::Elims) {
        (best.kind, best.count, best.at) = (MomentKind::Elims, elims.len() as u32, elims.iter().map(|e| e.t_ms).collect());
        best.span_ms = best.at[best.at.len() - 1] - best.at[0];
    }
    Moment { from_ms, to_ms, big_ms: elims.last().map(|e| e.t_ms), weapons: elims.iter().map(|e| e.weapon.clone()).collect(), ..best }
}

/// Whether most of your elims have a weapon: then your name was found in the
/// kill feed.
pub fn mostly_known(found: &[Session]) -> bool {
    let all: Vec<Event> = found.iter().flat_map(own_elims).collect();
    all.iter().filter(|e| e.weapon.is_some()).count() * 2 > all.len()
}

/// In order.
pub(crate) fn own_elims(s: &Session) -> Vec<Event> {
    let mut v: Vec<Event> = s.matches.iter().flat_map(|m| elims_of(m, s.settled)).collect();
    v.sort_by_key(|e| e.t_ms);
    v
}

/// Your elims in a match, in order, each once. One read twice stays in the
/// match when the scoreboard's count leaves room for it (another was missed
/// then), but it's no second elim to show. Two in a row on the same player
/// have two rows in the kill feed.
fn elims_of(m: &Match, settled: bool) -> Vec<Event> {
    let mut all: Vec<&Event> = m.events.iter().filter(|e| e.kind == EventKind::Elim).filter(counts).collect();
    all.sort_by_key(|e| e.t_ms);
    if settled {
        return all.into_iter().cloned().collect();
    }
    let mut same: Vec<Vec<&Event>> = Vec::new();
    for e in all {
        let last = |g: &Vec<&Event>| e.detail.is_some() && g[0].detail == e.detail && e.t_ms - g[g.len() - 1].t_ms <= REREAD;
        match same.iter_mut().rev().find(|g| last(g)) {
            Some(g) => g.push(e),
            None => same.push(vec![e]),
        }
    }
    let me = m.lobby.players.iter().find(|p| p.is_player).map(|p| p.name.as_str());
    let mut out: Vec<Event> = Vec::new();
    for g in same {
        let (first, last) = (g[0].t_ms, g[g.len() - 1].t_ms);
        let rows = m
            .kills
            .iter()
            .filter(|k| !k.duplicate && !k.revive && !k.team_wipe && !k.self_kill && k.victim == g[0].detail)
            .filter(|k| k.player_involved || me.is_some_and(|me| crate::text::name_similarity(&k.killer_raw, me) >= 0.78))
            .filter(|k| (first - 3_000..=last + 3_000).contains(&k.t_ms))
            .count();
        if g.len() == 1 || rows >= g.len() {
            out.extend(g.into_iter().cloned());
            continue;
        }
        // The first read is the closest to when it happened; the weapon may
        // be on another. What you confirmed yourself is never left out.
        let mut keep: Vec<Event> = g.iter().enumerate().filter(|(i, e)| *i < rows.max(1) || e.user_locked).map(|(_, e)| (*e).clone()).collect();
        if keep.iter().all(|e| e.weapon.is_none()) {
            keep[0].weapon = g.iter().find_map(|e| e.weapon.clone());
        }
        out.extend(keep);
    }
    out.sort_by_key(|e| e.t_ms);
    out
}

/// Whether everything that counts in the moment was recorded.
fn shown(m: &Moment, footage: &[(i64, i64)]) -> bool {
    let recorded = |t: i64| footage.iter().any(|&(a, b)| t >= a && t <= b);
    m.at.iter().all(|&t| recorded(t))
}

/// Read off the screen at a known time, and still counted.
pub(crate) fn counts(e: &&Event) -> bool {
    matches!(e.status, EventStatus::Confirmed | EventStatus::Unverified)
}

/// Runs of events with no more than `gap` between one and the next.
fn runs<'a>(events: &[&'a Event], gap: i64) -> Vec<Vec<&'a Event>> {
    let mut out: Vec<Vec<&Event>> = Vec::new();
    for e in events {
        match out.last_mut() {
            Some(r) if e.t_ms - r[r.len() - 1].t_ms <= gap => r.push(e),
            _ => out.push(vec![e]),
        }
    }
    out
}

/// `at` is when each thing that counts happened, in order.
fn moment(kind: MomentKind, count: usize, at: Vec<i64>, score: u32) -> Moment {
    let (first, last) = (at[0], at[at.len() - 1]);
    Moment { kind, count: count as u32, wipes: 0, span_ms: last - first, who: None, also: Vec::new(), weapons: Vec::new(), from_ms: first - LEAD, to_ms: last + TAIL, score, big_ms: None, at }
}

fn times(events: &[&Event]) -> Vec<i64> {
    events.iter().map(|e| e.t_ms).collect()
}

/// Teams your team finished off that the kill feed says went down. One worked
/// out only from who seemed to be dead can be wrong. In order.
fn wipes(m: &Match) -> Vec<&LobbyEvent> {
    let said = |w: &LobbyEvent| m.kills.iter().any(|k| k.team_wipe && (k.t_ms - w.t_ms).abs() <= WIPE_ROW);
    let mut v: Vec<_> = m.lobby.events.iter().filter(|w| w.kind == LobbyEventKind::Wipe && w.by_team.as_deref() == Some(OWN_SLOT) && said(w)).collect();
    v.sort_by_key(|w| w.t_ms);
    v
}

/// Laughter ranks by how long and how clear it is, but below two elims.
fn reaction(r: &Reaction) -> Moment {
    let kind = match r.kind {
        ReactionKind::Laugh => MomentKind::Laugh,
        ReactionKind::Shout => MomentKind::Shout,
    };
    let secs = ((r.end_ms - r.start_ms) / 1000).clamp(0, 6) as u32;
    let score = 18 + (r.strength.clamp(0.0, 1.0) * 10.0) as u32 + secs;
    Moment { from_ms: r.start_ms - REACT_LEAD, to_ms: r.end_ms + REACT_TAIL, ..moment(kind, 1, vec![r.start_ms, r.end_ms], score) }
}

fn of_match(m: &Match, reactions: &[Reaction], settled: bool) -> Vec<Moment> {
    let of = |kind: EventKind| {
        let mut v: Vec<&Event> = m.events.iter().filter(|e| e.kind == kind).filter(counts).collect();
        v.sort_by_key(|e| e.t_ms);
        v
    };
    let once = elims_of(m, settled);
    let elims: Vec<&Event> = once.iter().collect();
    let (deaths, revives) = (of(EventKind::Death), of(EventKind::Revive));
    let mut found = Vec::new();

    // Your elims in each wipe, which is read from the same kill feed line as
    // its last one. An elim counts for the first wipe after it only.
    let mut taken: Vec<&Event> = Vec::new();
    let mut of_wipes: Vec<(&LobbyEvent, Vec<&Event>)> = Vec::new();
    for w in wipes(m) {
        let mine: Vec<&Event> = elims
            .iter()
            .copied()
            .filter(|e| e.team.is_some() && e.team == w.team && (w.t_ms - WIPE_BEFORE..=w.t_ms + 1_000).contains(&e.t_ms))
            .filter(|e| !taken.iter().any(|t| std::ptr::eq(*t, *e)))
            .collect();
        taken.extend(&mine);
        of_wipes.push((w, mine));
    }

    for r in runs(&elims, ELIM_GAP).into_iter().filter(|r| r.len() >= 2) {
        let n = r.len();
        let mut x = moment(MomentKind::Elims, n, times(&r), [0, 0, 40, 70, 90][n.min(4)] + 15 * n.saturating_sub(4) as u32);
        // Teams finished off along the way with one elim each; with more it's
        // a moment of its own.
        x.wipes = of_wipes.iter().filter(|(w, mine)| mine.len() == 1 && (r[0].t_ms - 1_000..=r[n - 1].t_ms + 1_000).contains(&w.t_ms)).count() as u32;
        x.score += 20 * x.wipes;
        found.push(x);
    }
    for (w, mine) in &of_wipes {
        if mine.len() >= 2 {
            let mut x = moment(MomentKind::TeamWipe, mine.len(), times(mine), 60 + 20 * mine.len() as u32);
            // Someone else may have had the last one.
            x.to_ms = x.to_ms.max(w.t_ms + TAIL);
            x.wipes = 1;
            found.push(x);
        }
    }
    let same = |a: &Event, b: &Event| a.detail.is_some() && a.detail == b.detail;
    for d in &deaths {
        if let Some(e) = elims.iter().find(|e| same(e, d) && (TRADE..=PAYBACK).contains(&(e.t_ms - d.t_ms))) {
            let mut x = moment(MomentKind::Payback, 1, vec![d.t_ms, e.t_ms], 30);
            x.who = e.detail.clone();
            found.push(x);
        }
    }
    if let (Some(EndKind::Victory), Some(end), Some(e)) = (m.end_kind, m.ended_ms, elims.last()) {
        if end >= e.t_ms && end - e.t_ms <= WIN_AFTER {
            // Not past the end of the match, which is read a little late.
            let to_ms = (e.t_ms + WIN_TAIL).min(end + TAIL);
            found.push(Moment { to_ms, ..moment(MomentKind::Winner, 1, vec![e.t_ms], 50) });
        }
    }
    for r in runs(&revives, REVIVE_GAP).into_iter().filter(|r| r.len() >= 2) {
        let n = r.len();
        found.push(moment(MomentKind::Revives, n, times(&r), 15 + 10 * n as u32));
    }
    // Marks are made just after something happened.
    for b in of(EventKind::Bookmark) {
        found.push(Moment { from_ms: b.t_ms - 15_000, ..moment(MomentKind::Marked, 1, vec![b.t_ms], 100) });
    }
    let during = |r: &&Reaction| r.start_ms >= m.started_ms && m.ended_ms.is_none_or(|e| r.start_ms <= e + TAIL);
    found.extend(reactions.iter().filter(during).map(reaction));
    let mut out = joined(found);
    // Best first: the rest of a match spent laughing is left out.
    let mut alone = 0;
    out.retain(|m| {
        alone += matches!(m.kind, MomentKind::Laugh | MomentKind::Shout) as usize;
        alone <= REACTIONS || !matches!(m.kind, MomentKind::Laugh | MomentKind::Shout)
    });
    for x in &mut out {
        x.weapons = elims.iter().filter(|e| x.at.contains(&e.t_ms)).map(|e| e.weapon.clone()).collect();
        // One that counts in it, or else any that's shown: you marked it, or laughed.
        let last = |own: &dyn Fn(i64) -> bool| elims.iter().map(|e| e.t_ms).filter(|t| own(*t)).max();
        x.big_ms = last(&|t| x.at.contains(&t)).or_else(|| last(&|t| (x.from_ms..=x.to_ms).contains(&t)));
    }
    out
}

/// Moments that show mostly the same footage become one, named after the best.
fn joined(mut found: Vec<Moment>) -> Vec<Moment> {
    found.sort_by_key(|m| (std::cmp::Reverse(m.score), m.from_ms));
    let mut out: Vec<Moment> = Vec::new();
    for m in found {
        let same = |a: &&mut Moment| {
            let shared = a.to_ms.min(m.to_ms) - a.from_ms.max(m.from_ms);
            if a.kind == MomentKind::TeamWipe && m.kind == a.kind {
                // One team right after another.
                return shared > 0 && a.to_ms.max(m.to_ms) - a.from_ms.min(m.from_ms) <= LONGEST;
            }
            shared * 2 >= (a.to_ms - a.from_ms).min(m.to_ms - m.from_ms)
        };
        let Some(a) = out.iter_mut().find(same) else {
            out.push(m);
            continue;
        };
        if m.kind != a.kind && !a.also.contains(&m.kind) {
            a.also.push(m.kind);
            a.score += m.score / 2;
        }
        if m.kind == MomentKind::TeamWipe && a.kind == m.kind {
            // One team after another.
            a.at.extend(&m.at);
            a.at.sort();
            a.count = a.at.len() as u32;
            a.span_ms = a.at[a.at.len() - 1] - a.at[0];
            a.wipes += 1;
            a.score += m.score / 2;
        }
        // The best one's own events stay the ones counted; the footage grows
        // to show both.
        let (from, to) = (a.from_ms.min(m.from_ms), a.to_ms.max(m.to_ms));
        if to - from <= LONGEST {
            (a.from_ms, a.to_ms) = (from, to);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lobby::LobbyEvent;
    use crate::types::Source;

    fn ev(t_ms: i64, kind: EventKind, who: &str, team: &str) -> Event {
        Event {
            id: 0,
            t_ms,
            kind,
            detail: (!who.is_empty()).then(|| who.into()),
            raw_detail: None,
            team: (!team.is_empty()).then(|| team.into()),
            weapon: None,
            source: Source::Killfeed,
            confidence: 1.0,
            status: EventStatus::Confirmed,
            range_start_ms: None,
            user_locked: false,
            user_who: None,
        }
    }
    fn elim(t: i64, who: &str, team: &str) -> Event {
        ev(t, EventKind::Elim, who, team)
    }
    fn game(events: Vec<Event>, wipes: &[(i64, &str, &str)], end: Option<(i64, EndKind)>) -> Session {
        let mut s = Session::new(0, "P");
        let mut lobby = crate::lobby::Lobby::default();
        let kills = wipes
            .iter()
            .map(|(t, ..)| serde_json::from_value(serde_json::json!({"t_ms": t, "killer_raw": "THE A", "victim_raw": "THE B", "killer_rgb": null, "victim_rgb": null, "revive": false, "team_wipe": true})).unwrap())
            .collect();
        lobby.events = wipes
            .iter()
            .map(|&(t_ms, team, by)| LobbyEvent { t_ms, kind: LobbyEventKind::Wipe, team: Some(team.into()), player: None, by_team: Some(by.into()), source: "killfeed".into() })
            .collect();
        s.matches.push(Match {
            index: 1,
            label: "Round 1".into(),
            started_ms: 0,
            ended_ms: end.map(|e| e.0),
            end_kind: end.map(|e| e.1),
            end_text: None,
            events,
            scoreboards: vec![],
            stats: Default::default(),
            kills,
            roster_reads: vec![],
            chat: vec![],
            own_wipes: vec![],
            lobby,
            map: None,
        });
        s
    }
    fn find(s: &Session) -> Vec<Moment> {
        moments(s, &[(0, 2_000_000)])
    }

    #[test]
    fn elims_close_together_are_one_moment() {
        let m = find(&game(vec![elim(100_000, "A", "pink"), elim(106_000, "B", "orange"), elim(115_000, "C", "pink"), elim(130_000, "D", "pink")], &[], None));
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!((m[0].kind, m[0].count, m[0].span_ms), (MomentKind::Elims, 3, 15_000));
        assert_eq!((m[0].from_ms, m[0].to_ms, m[0].big_ms), (92_000, 119_000, Some(115_000)));
    }

    #[test]
    fn an_elim_read_twice_is_shown_once() {
        let row = |t: i64| -> crate::lobby::KillRec { serde_json::from_value(serde_json::json!({"t_ms": t, "killer_raw": "P", "victim_raw": "A", "victim": "A", "player_involved": true})).unwrap() };
        let gun = |t| Event { weapon: Some("AKM".into()), ..elim(t, "A", "pink") };
        let with = |events: Vec<Event>, rows: &[i64]| {
            let mut s = game(events, &[], None);
            s.matches[0].kills = rows.iter().map(|t| row(*t)).collect();
            s
        };
        // One row, read three times: the first time, with the weapon of a later read.
        let s = with(vec![elim(100_000, "A", "pink"), gun(105_800), elim(106_100, "A", "pink")], &[105_800]);
        assert!(find(&s).is_empty());
        let one = own_elims(&s);
        assert_eq!((one.len(), one[0].t_ms, one[0].weapon.as_deref()), (1, 100_000, Some("AKM")));
        // Back up at once and taken out again: two rows.
        let s = with(vec![gun(100_000), gun(107_000)], &[100_000, 107_000]);
        assert_eq!(find(&s)[0].count, 2);
        // Later than a row stays up, or confirmed by you.
        assert_eq!(own_elims(&with(vec![gun(100_000), gun(109_000)], &[100_000])).len(), 2);
        assert_eq!(own_elims(&with(vec![gun(100_000), Event { user_locked: true, ..gun(103_000) }], &[100_000])).len(), 2);
        // No name read: they may be two players.
        let nobody = |t| Event { detail: None, ..elim(t, "", "pink") };
        assert_eq!(own_elims(&with(vec![nobody(100_000), nobody(103_000)], &[])).len(), 2);
    }

    #[test]
    fn a_moment_knows_its_weapons() {
        let with = |t, who: &str, weapon: Option<&str>| Event { weapon: weapon.map(String::from), ..elim(t, who, "pink") };
        let m = find(&game(vec![with(100_000, "A", Some("AKM")), with(106_000, "B", None), with(300_000, "C", Some("Sword"))], &[], None));
        assert_eq!(m[0].weapons, [Some("AKM".to_string()), None]);
    }

    #[test]
    fn what_was_not_real_or_has_no_exact_time_is_left_out() {
        for status in [EventStatus::Disputed, EventStatus::Removed, EventStatus::Duplicate, EventStatus::Inferred] {
            let mut b = elim(104_000, "B", "pink");
            b.status = status;
            assert!(find(&game(vec![elim(100_000, "A", "pink"), b], &[], None)).is_empty(), "{status:?}");
        }
    }

    #[test]
    fn a_wipe_you_finished_beats_the_elims_in_it() {
        let events = || vec![elim(100_000, "A", "pink"), elim(107_000, "B", "pink"), elim(113_000, "C", "pink")];
        let m = find(&game(events(), &[(113_000, "pink", "blue")], None));
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!((m[0].kind, m[0].count, m[0].span_ms, m[0].also.as_slice()), (MomentKind::TeamWipe, 3, 13_000, &[MomentKind::Elims][..]));
        // Another team finished them, or one elim of it was yours.
        assert_eq!(find(&game(events(), &[(113_000, "pink", "orange")], None))[0].kind, MomentKind::Elims);
        assert!(find(&game(vec![elim(100_000, "A", "pink")], &[(101_000, "pink", "blue")], None)).is_empty());
    }

    #[test]
    fn a_wipe_only_worked_out_does_not_count() {
        let mut s = game(vec![elim(100_000, "A", "pink"), elim(130_000, "B", "pink")], &[(130_000, "pink", "blue")], None);
        assert_eq!(find(&s)[0].kind, MomentKind::TeamWipe);
        s.matches[0].kills.clear();
        assert!(find(&s).is_empty());
    }

    #[test]
    fn two_teams_in_a_row_beat_one() {
        let events = vec![elim(100_000, "A", "pink"), elim(107_000, "B", "pink"), elim(113_000, "C", "orange"), elim(121_000, "D", "orange")];
        let m = find(&game(events, &[(107_000, "pink", "blue"), (122_000, "orange", "blue")], None));
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!((m[0].kind, m[0].wipes, m[0].count, m[0].span_ms, m[0].to_ms), (MomentKind::TeamWipe, 2, 4, 21_000, 126_000));
        // Two at the same moment, then a teammate finishes the same team again.
        let m = find(&game(vec![elim(100_000, "A", "pink"), elim(100_000, "B", "pink")], &[(100_000, "pink", "blue"), (137_000, "pink", "blue")], None));
        assert_eq!((m.len(), m[0].kind, m[0].wipes, m[0].count, m[0].to_ms), (1, MomentKind::TeamWipe, 1, 2, 104_000));
        // One elim on each of two teams that went down.
        let last = |w| find(&game(vec![elim(100_000, "A", "pink"), elim(103_700, "C", "orange")], w, None))[0].clone();
        let (with, without) = (last(&[(100_000, "pink", "blue"), (103_700, "orange", "blue")]), last(&[]));
        assert_eq!((with.kind, with.wipes, without.wipes), (MomentKind::Elims, 2, 0));
        assert!(with.score > without.score);
    }

    #[test]
    fn payback_names_the_player() {
        let died = |t| ev(t, EventKind::Death, "Harrow", "orange");
        let m = find(&game(vec![died(100_000), elim(119_000, "Harrow", "orange")], &[], None));
        assert_eq!((m[0].kind, m[0].who.as_deref(), m[0].span_ms), (MomentKind::Payback, Some("Harrow"), 19_000));
        // Both at once, too late, or someone else.
        assert!(find(&game(vec![died(100_000), elim(100_200, "Harrow", "orange")], &[], None)).is_empty());
        assert!(find(&game(vec![died(100_000), elim(140_000, "Harrow", "orange")], &[], None)).is_empty());
        assert!(find(&game(vec![died(100_000), elim(110_000, "Okapi", "orange")], &[], None)).is_empty());
    }

    #[test]
    fn the_last_elim_counts_only_before_a_win() {
        let e = || vec![elim(100_000, "A", "pink")];
        // Long enough to see WINNERS, but not the podium after it.
        let win = |end| find(&game(e(), &[], Some((end, EndKind::Victory)))).remove(0);
        assert_eq!((win(125_000).kind, win(125_000).peak_ms(), win(125_000).to_ms), (MomentKind::Winner, 100_000, 114_000));
        assert_eq!(win(106_000).to_ms, 110_000);
        assert!(find(&game(e(), &[], Some((110_000, EndKind::Out)))).is_empty());
        assert!(find(&game(e(), &[], Some((190_000, EndKind::Victory)))).is_empty());
    }

    fn react(kind: ReactionKind, from: i64, to: i64, strength: f32) -> Reaction {
        Reaction { kind, start_ms: from, end_ms: to, strength }
    }

    #[test]
    fn a_laugh_shows_what_came_before_it() {
        let mut s = game(vec![elim(500_000, "A", "pink"), elim(505_000, "B", "orange")], &[], None);
        s.reactions = vec![react(ReactionKind::Laugh, 100_000, 104_000, 0.9)];
        let m = find(&s);
        assert_eq!(m.iter().map(|m| m.kind).collect::<Vec<_>>(), [MomentKind::Elims, MomentKind::Laugh]);
        assert_eq!((m[1].from_ms, m[1].to_ms, m[1].span_ms), (90_000, 106_000, 4_000));
        // Its footage is gone, or it was in the menus.
        assert_eq!(moments(&s, &[(102_000, 2_000_000)]).len(), 1);
        s.matches[0].started_ms = 200_000;
        assert_eq!(find(&s).len(), 1);
    }

    #[test]
    fn a_shout_at_two_elims_is_part_of_them() {
        let mut s = game(vec![elim(100_000, "A", "pink"), elim(105_000, "B", "orange")], &[], None);
        let alone = find(&s)[0].score;
        s.reactions = vec![react(ReactionKind::Shout, 105_500, 107_500, 0.6)];
        let m = find(&s);
        assert_eq!((m.len(), m[0].kind, m[0].also.as_slice()), (1, MomentKind::Elims, &[MomentKind::Shout][..]));
        assert!(m[0].score > alone);
        assert_eq!((m[0].count, m[0].from_ms, m[0].to_ms), (2, 92_000, 109_500));
    }

    #[test]
    fn a_match_spent_laughing_keeps_the_best_three() {
        let mut s = game(vec![], &[], None);
        s.reactions = (0..8).map(|i| react(ReactionKind::Laugh, 100_000 + i * 60_000, 102_000 + i * 60_000, i as f32 / 10.0)).collect();
        assert_eq!(find(&s).iter().map(|m| m.from_ms).collect::<Vec<_>>(), [510_000, 450_000, 390_000]);
    }

    #[test]
    fn elims_on_their_own_are_kept_for_weapon_videos() {
        let with = |t, who: &str, weapon: Option<&str>| Event { weapon: weapon.map(String::from), ..elim(t, who, "pink") };
        let s = game(vec![with(100_000, "A", Some("AKM")), with(106_000, "B", Some("AKM")), with(300_000, "C", Some("Sword")), with(311_000, "D", Some("Sword")), with(500_000, "E", None)], &[], None);
        let all = find(&s);
        let one = singles(&s, &[(0, 2_000_000)], &all);
        assert_eq!(one.iter().map(|m| (m.kind, m.from_ms, m.to_ms)).collect::<Vec<_>>(), [(MomentKind::Elim, 292_000, 304_000), (MomentKind::Elim, 304_000, 315_000)]);
        assert!(singles(&s, &[(0, 200_000)], &all).is_empty());
    }

    #[test]
    fn a_whole_clip_is_named_after_the_best_in_it() {
        let s = |events| game(events, &[], None);
        let two = whole(&s(vec![elim(10_000, "A", "pink"), elim(14_000, "B", "pink")]), (0, 30_000));
        assert_eq!((two.kind, two.count, two.from_ms, two.to_ms), (MomentKind::Elims, 2, 0, 30_000));
        assert_eq!(whole(&s(vec![elim(10_000, "A", "pink")]), (0, 30_000)).kind, MomentKind::Elim);
        let apart = whole(&s(vec![elim(2_000, "A", "pink"), elim(4_000, "B", "pink"), elim(25_000, "C", "pink")]), (0, 30_000));
        assert_eq!((apart.kind, apart.count, apart.span_ms), (MomentKind::Elims, 3, 23_000));
        let none = whole(&s(vec![]), (0, 30_000));
        assert_eq!((none.kind, none.peak_ms(), none.weapons.len()), (MomentKind::Clip, 15_000, 0));
    }

    #[test]
    fn best_first_and_only_what_can_be_watched() {
        let mut events = vec![elim(100_000, "A", "pink"), elim(105_000, "B", "pink")];
        events.extend([elim(500_000, "A", "pink"), elim(504_000, "B", "pink"), elim(508_000, "C", "pink")]);
        events.extend([ev(300_000, EventKind::Revive, "Moss", "blue"), ev(306_000, EventKind::Revive, "Juno", "blue")]);
        let s = game(events, &[], None);
        assert_eq!(find(&s).iter().map(|m| (m.kind, m.count)).collect::<Vec<_>>(), [(MomentKind::Elims, 3), (MomentKind::Elims, 2), (MomentKind::Revives, 2)]);
        // Only the first two minutes are still there.
        assert_eq!(moments(&s, &[(0, 120_000)]).len(), 1);
        assert!(moments(&s, &[(103_000, 120_000)]).is_empty());
    }
}
