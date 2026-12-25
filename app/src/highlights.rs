//! The best moments of a match, found from the events already read off the
//! screen: elims close together, team wipes, paybacks, revives, the elim that
//! won it. Each comes with the stretch of footage to show; nothing is stored,
//! so a corrected report has corrected moments.

use serde::Serialize;

use crate::lobby::{LobbyEventKind, OWN_SLOT};
use crate::session::{Event, EventKind, EventStatus, Match, Session};
use crate::types::EndKind;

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
    /// Marked by the player.
    Marked,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Moment {
    pub kind: MomentKind,
    /// How many elims or revives.
    pub count: u32,
    /// From the first of them (or the death paid back) to the last.
    pub span_ms: i64,
    /// The other player, for a payback.
    pub who: Option<String>,
    /// What else happened in it.
    pub also: Vec<MomentKind>,
    /// The part of the footage to show.
    pub from_ms: i64,
    pub to_ms: i64,
    /// Better moments score higher.
    pub score: u32,
}

impl Moment {
    /// When the last of it happened.
    pub fn peak_ms(&self) -> i64 {
        self.to_ms - TAIL
    }
}

/// Elims this close together belong to one moment.
const ELIM_GAP: i64 = 10_000;
const REVIVE_GAP: i64 = 12_000;
/// Your elims this long before a wipe were part of it.
const WIPE_BEFORE: i64 = 30_000;
const PAYBACK: i64 = 30_000;
/// A win this soon after your elim.
const WIN_AFTER: i64 = 30_000;
/// Shown before the first event, for the fight that led to it, and after the
/// last.
const LEAD: i64 = 8_000;
const TAIL: i64 = 4_000;
/// Moments that share footage become one, up to this long.
const LONGEST: i64 = 60_000;

/// The moments of a game that can be watched, best first. `footage` is the
/// start and end of each file still there.
pub fn moments(s: &Session, footage: &[(i64, i64)]) -> Vec<Moment> {
    let mut out: Vec<Moment> = s.matches.iter().flat_map(of_match).filter(|m| shown(m, footage)).collect();
    out.sort_by_key(|m| (std::cmp::Reverse(m.score), m.from_ms));
    out
}

/// Whether everything that counts in the moment was recorded.
fn shown(m: &Moment, footage: &[(i64, i64)]) -> bool {
    let recorded = |t: i64| footage.iter().any(|&(a, b)| t >= a && t <= b);
    recorded(m.peak_ms()) && recorded(m.peak_ms() - m.span_ms)
}

/// Read off the screen at a known time, and still counted.
fn counts(e: &&Event) -> bool {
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

fn moment(kind: MomentKind, count: usize, first: i64, last: i64, score: u32) -> Moment {
    Moment { kind, count: count as u32, span_ms: last - first, who: None, also: Vec::new(), from_ms: first - LEAD, to_ms: last + TAIL, score }
}

fn of_match(m: &Match) -> Vec<Moment> {
    let of = |kind: EventKind| {
        let mut v: Vec<&Event> = m.events.iter().filter(|e| e.kind == kind).filter(counts).collect();
        v.sort_by_key(|e| e.t_ms);
        v
    };
    let (elims, deaths, revives) = (of(EventKind::Elim), of(EventKind::Death), of(EventKind::Revive));
    let mut found = Vec::new();

    for r in runs(&elims, ELIM_GAP).into_iter().filter(|r| r.len() >= 2) {
        let n = r.len();
        found.push(moment(MomentKind::Elims, n, r[0].t_ms, r[n - 1].t_ms, [0, 0, 40, 70, 90][n.min(4)] + 15 * n.saturating_sub(4) as u32));
    }
    for w in m.lobby.events.iter().filter(|w| w.kind == LobbyEventKind::Wipe && w.by_team.as_deref() == Some(OWN_SLOT)) {
        // The wipe is read from the same kill feed line as its last elim.
        let mine: Vec<&&Event> = elims.iter().filter(|e| e.team.is_some() && e.team == w.team && (w.t_ms - WIPE_BEFORE..=w.t_ms + 1_000).contains(&e.t_ms)).collect();
        if let (Some(first), true) = (mine.first(), mine.len() >= 2) {
            found.push(moment(MomentKind::TeamWipe, mine.len(), first.t_ms, w.t_ms, 60 + 20 * mine.len() as u32));
        }
    }
    let same = |a: &Event, b: &Event| a.detail.is_some() && a.detail == b.detail;
    for d in &deaths {
        if let Some(e) = elims.iter().find(|e| same(e, d) && e.t_ms > d.t_ms && e.t_ms - d.t_ms <= PAYBACK) {
            let mut x = moment(MomentKind::Payback, 1, d.t_ms, e.t_ms, 30);
            x.who = e.detail.clone();
            found.push(x);
        }
    }
    if let (Some(EndKind::Victory), Some(end), Some(e)) = (m.end_kind, m.ended_ms, elims.last()) {
        if end >= e.t_ms && end - e.t_ms <= WIN_AFTER {
            found.push(moment(MomentKind::Winner, 1, e.t_ms, e.t_ms, 50));
        }
    }
    for r in runs(&revives, REVIVE_GAP).into_iter().filter(|r| r.len() >= 2) {
        let n = r.len();
        found.push(moment(MomentKind::Revives, n, r[0].t_ms, r[n - 1].t_ms, 15 + 10 * n as u32));
    }
    // Marks are made just after something happened.
    for b in of(EventKind::Bookmark) {
        found.push(Moment { from_ms: b.t_ms - 15_000, ..moment(MomentKind::Marked, 1, b.t_ms, b.t_ms, 100) });
    }
    joined(found)
}

/// Moments that show mostly the same footage become one, named after the best.
fn joined(mut found: Vec<Moment>) -> Vec<Moment> {
    found.sort_by_key(|m| (std::cmp::Reverse(m.score), m.from_ms));
    let mut out: Vec<Moment> = Vec::new();
    for m in found {
        let same = |a: &&mut Moment| {
            let shared = a.to_ms.min(m.to_ms) - a.from_ms.max(m.from_ms);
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
            kills: vec![],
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
        assert_eq!((m[0].from_ms, m[0].to_ms), (92_000, 119_000));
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
    fn payback_names_the_player() {
        let died = |t| ev(t, EventKind::Death, "Harrow", "orange");
        let m = find(&game(vec![died(100_000), elim(119_000, "Harrow", "orange")], &[], None));
        assert_eq!((m[0].kind, m[0].who.as_deref(), m[0].span_ms), (MomentKind::Payback, Some("Harrow"), 19_000));
        // Too late, or someone else.
        assert!(find(&game(vec![died(100_000), elim(140_000, "Harrow", "orange")], &[], None)).is_empty());
        assert!(find(&game(vec![died(100_000), elim(110_000, "Okapi", "orange")], &[], None)).is_empty());
    }

    #[test]
    fn the_last_elim_counts_only_before_a_win() {
        let e = || vec![elim(100_000, "A", "pink")];
        assert_eq!(find(&game(e(), &[], Some((110_000, EndKind::Victory))))[0].kind, MomentKind::Winner);
        assert!(find(&game(e(), &[], Some((110_000, EndKind::Out)))).is_empty());
        assert!(find(&game(e(), &[], Some((190_000, EndKind::Victory)))).is_empty());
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
