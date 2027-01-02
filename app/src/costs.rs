//! What went wrong in a match: your team going down together, fights you lost,
//! falling in the last minute, falling again and again, and the player who
//! kept getting you. Found from what was already read off the screen; like
//! the best moments, nothing is stored.

use serde::Serialize;

use crate::highlights::counts;
use crate::lobby::{LobbyEventKind, DEAD_MS, OWN_SLOT};
use crate::session::{Event, EventKind, Match, Session};
use crate::types::EndKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CostKind {
    /// Your whole team was down at once.
    Wiped,
    /// You and a teammate went down in a fight that got you fewer elims.
    LostFight,
    /// You went down as the match was being lost.
    Late,
    /// The same player eliminated you three times or more.
    SamePlayer,
    /// Down again soon after coming back, without an elim in between.
    Again,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cost {
    pub kind: CostKind,
    /// Which of the game's matches it's in, from 0.
    pub round: usize,
    /// How many of your team went down, or how many times you did.
    pub count: u32,
    /// Everybody's death was read, so `count` is the whole team.
    pub all: bool,
    /// Elims your team got in a lost fight.
    pub elims: u32,
    /// From the first death to the last.
    pub span_ms: i64,
    /// Who eliminated you, or the teammates who went down with you.
    pub who: Vec<String>,
    /// The team of the player who did.
    pub by: Option<String>,
    /// In the last minute of a match you lost.
    pub late: bool,
    /// When you, or your team, went down, in order.
    pub at: Vec<i64>,
    /// Where to start watching.
    pub from_ms: i64,
    /// What hurt more scores higher.
    pub score: u32,
}

/// Shown before the first death, for how it came to it.
const LEAD: i64 = 8_000;
/// Deaths this close together are one fight.
const FIGHT_GAP: i64 = 12_000;
/// Elims this long before the first death of a fight were part of it.
const FIGHT_BEFORE: i64 = 5_000;
/// And this long after its last one: some are read late.
const FIGHT_AFTER: i64 = 6_000;
/// A death can be read this long after the wipe it was part of. Nobody is
/// back from one that soon.
const WIPE_AFTER: i64 = 12_000;
/// Picked up this soon, a death cost little.
const PICKED_UP: i64 = 10_000;
/// Down again this soon: up to 25 s out, then 20 s back in the match.
const AGAIN: i64 = DEAD_MS + 20_000;
const LAST_MINUTE: i64 = 60_000;
/// A match is saved as over once its results are read, 25 to 42 s after play
/// stopped (measured on 12 lost matches).
const RESULTS: (i64, i64) = (25_000, 42_000);
/// At most this many of a kind, and in all, for each match.
const OF_A_KIND: usize = 2;
const IN_ALL: usize = 5;

/// What went wrong in each match of a game, the worst first.
pub fn costs(s: &Session) -> Vec<Cost> {
    let mut out: Vec<Cost> = s.matches.iter().enumerate().flat_map(|(i, m)| of_match(i, m, &s.clock_marks)).collect();
    out.sort_by_key(|c| (std::cmp::Reverse(c.score), c.from_ms));
    out
}

/// How often one kind of thing went wrong in a game, and the worst of them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Trouble {
    pub kind: CostKind,
    pub times: u32,
    pub worst: Cost,
}

/// Everything that went wrong in a game by kind, also what `costs` leaves out
/// to keep its list short: these are for counting.
pub fn troubles(s: &Session) -> Vec<Trouble> {
    let mut out: Vec<Trouble> = Vec::new();
    for c in s.matches.iter().enumerate().flat_map(|(i, m)| found_in(i, m, &s.clock_marks)) {
        match out.iter_mut().find(|t| t.kind == c.kind) {
            Some(t) => {
                t.times += 1;
                if c.score > t.worst.score {
                    t.worst = c;
                }
            }
            None => out.push(Trouble { kind: c.kind, times: 1, worst: c }),
        }
    }
    out
}

/// Someone on your team going down.
struct Down {
    t: i64,
    /// None: you.
    mate: Option<String>,
}

/// When play stopped: when the match clock ran out, if that fits the results.
/// Overtime goes on past it, and a match can be over before it.
fn play_end(m: &Match, clock: &[(i64, u32)]) -> Option<i64> {
    let latest = m.ended_ms? - RESULTS.0;
    let ran_out = clock.iter().filter(|(t, _)| (m.started_ms..=latest).contains(t)).next_back().map(|(t, left)| t + *left as i64 * 1000);
    Some(ran_out.map_or(latest, |t| t.clamp(latest - (RESULTS.1 - RESULTS.0), latest)))
}

/// The worst of a match, not too many of a kind.
fn of_match(round: usize, m: &Match, clock: &[(i64, u32)]) -> Vec<Cost> {
    let mut out: Vec<Cost> = Vec::new();
    for c in found_in(round, m, clock) {
        if out.len() < IN_ALL && out.iter().filter(|x| x.kind == c.kind).count() < OF_A_KIND {
            out.push(c);
        }
    }
    out
}

/// All that went wrong in a match, the worst first.
fn found_in(round: usize, m: &Match, clock: &[(i64, u32)]) -> Vec<Cost> {
    let mine = |kind: EventKind| {
        let mut v: Vec<&Event> = m.events.iter().filter(|e| e.kind == kind).filter(counts).collect();
        v.sort_by_key(|e| e.t_ms);
        v
    };
    let (deaths, elims) = (mine(EventKind::Death), mine(EventKind::Elim));
    let own = |slot: &Option<String>| slot.as_deref() == Some(OWN_SLOT);
    let feed = || m.kills.iter().filter(|k| !k.duplicate && !k.team_wipe);

    let mut downs: Vec<Down> = deaths.iter().map(|d| Down { t: d.t_ms, mate: None }).collect();
    downs.extend(feed().filter(|k| !k.revive && !k.player_involved && own(&k.victim_team)).filter_map(|k| Some(Down { t: k.t_ms, mate: Some(k.victim.clone()?) })));
    downs.sort_by_key(|d| d.t);

    let mut our_elims: Vec<i64> = elims.iter().map(|e| e.t_ms).collect();
    our_elims.extend(feed().filter(|k| !k.revive && !k.player_involved && own(&k.killer_team) && !own(&k.victim_team)).map(|k| k.t_ms));
    let elims_in = |a: i64, b: i64| our_elims.iter().filter(|t| (a..=b).contains(*t)).count();

    let me = m.lobby.players.iter().find(|p| p.is_player).map(|p| p.name.as_str());
    let picked_up = |d: &Down, within: i64| {
        let name = d.mate.as_deref().or(me);
        name.is_some() && feed().any(|k| k.revive && k.victim.as_deref() == name && k.t_ms > d.t && k.t_ms - d.t <= within)
    };
    let team_at = |t: i64| m.lobby.players.iter().filter(|p| own(&p.team) && p.left_ms.is_none_or(|l| l > t) && p.joined_ms.is_none_or(|j| j <= t)).count();
    let lost = play_end(m, clock).filter(|_| m.end_kind == Some(EndKind::Out));
    let late = |t: i64| lost.is_some_and(|end| t >= end - LAST_MINUTE);

    let cost = |kind: CostKind, at: Vec<i64>, score: u32| {
        let (first, last) = (at[0], at[at.len() - 1]);
        let late = late(last) && kind != CostKind::SamePlayer;
        Cost { kind, round, count: at.len() as u32, all: false, elims: 0, span_ms: last - first, who: Vec::new(), by: None, late, from_ms: first - LEAD, score: score + if late { 25 } else { 0 }, at }
    };
    let mut found: Vec<Cost> = Vec::new();
    // Each of your deaths is told once, by the worst it was part of.
    let mut told: Vec<i64> = Vec::new();

    let wipes: Vec<_> = m.lobby.events.iter().filter(|e| e.kind == LobbyEventKind::Wipe && own(&e.team)).collect();
    for (i, w) in wipes.iter().enumerate() {
        // The last time each of you went down before it, and not picked up
        // since. What the wipe before it took isn't part of this one.
        let from = wipes[..i].iter().map(|x| x.t_ms + WIPE_AFTER + 1).fold(w.t_ms - DEAD_MS, i64::max);
        let mut of: Vec<&Down> = Vec::new();
        for d in downs.iter().filter(|d| (from..=w.t_ms + WIPE_AFTER).contains(&d.t)) {
            of.retain(|x| x.mate != d.mate);
            if !picked_up(d, (w.t_ms - d.t).max(0)) {
                of.push(d);
            }
        }
        told.extend(of.iter().filter(|d| d.mate.is_none()).map(|d| d.t));
        let at: Vec<i64> = if of.is_empty() { vec![w.t_ms] } else { of.iter().map(|d| d.t).collect() };
        let mut c = cost(CostKind::Wiped, at, 60);
        c.count = of.len() as u32;
        c.all = of.len() >= 2 && of.len() >= team_at(w.t_ms);
        c.by = w.by_team.clone().filter(|t| t != OWN_SLOT);
        // All at once is worse than one after the other.
        if c.all && c.span_ms <= FIGHT_GAP {
            c.score += 10;
        }
        found.push(c);
    }

    let mut fights: Vec<Vec<&Down>> = Vec::new();
    for d in &downs {
        match fights.last_mut() {
            Some(f) if d.t - f[f.len() - 1].t <= FIGHT_GAP => f.push(d),
            _ => fights.push(vec![d]),
        }
    }
    for f in fights {
        let you: Vec<i64> = f.iter().filter(|d| d.mate.is_none()).map(|d| d.t).collect();
        let mut mates: Vec<String> = f.iter().filter_map(|d| d.mate.clone()).collect();
        mates.sort();
        mates.dedup();
        if you.is_empty() || mates.is_empty() || you.iter().any(|t| told.contains(t)) {
            continue;
        }
        let at: Vec<i64> = f.iter().map(|d| d.t).collect();
        // The fight a wipe ended is that wipe, whoever's death wasn't read.
        if wipes.iter().any(|w| at[0] <= w.t_ms + WIPE_AFTER && at[at.len() - 1] >= w.t_ms - FIGHT_GAP) {
            told.extend(&you);
            continue;
        }
        let got = elims_in(at[0] - FIGHT_BEFORE, at[at.len() - 1] + FIGHT_AFTER);
        if got >= at.len() {
            continue;
        }
        told.extend(&you);
        let mut c = cost(CostKind::LostFight, at, 35 + 5 * (f.len() - got) as u32);
        c.count = mates.len() as u32 + 1;
        c.elims = got as u32;
        c.who = mates;
        found.push(c);
    }

    // The rest are yours alone. Picked up soon after, they cost little.
    let lasting: Vec<&&Event> = deaths.iter().filter(|d| !picked_up(&Down { t: d.t_ms, mate: None }, PICKED_UP)).collect();
    let by_them = |d: &Event| if d.team.is_some() && !own(&d.team) { d.detail.clone() } else { None };
    for d in &lasting {
        if late(d.t_ms) && !told.contains(&d.t_ms) {
            told.push(d.t_ms);
            let mut c = cost(CostKind::Late, vec![d.t_ms], 25);
            c.who = by_them(d).into_iter().collect();
            c.by = d.team.clone().filter(|_| !c.who.is_empty());
            found.push(c);
        }
    }

    let mut runs: Vec<Vec<i64>> = Vec::new();
    for d in &lasting {
        match runs.last_mut() {
            Some(r) if d.t_ms - r[r.len() - 1] <= AGAIN && !elims.iter().any(|e| (r[r.len() - 1]..=d.t_ms).contains(&e.t_ms)) => r.push(d.t_ms),
            _ => runs.push(vec![d.t_ms]),
        }
    }
    for r in runs.into_iter().filter(|r| r.len() >= 2) {
        // Two of them already told say nothing new; three in a row do.
        if r.len() == 2 && r.iter().any(|t| told.contains(t)) {
            continue;
        }
        told.extend(&r);
        let score = 30 + 10 * (r.len() - 2) as u32;
        found.push(cost(CostKind::Again, r, score));
    }

    let mut names: Vec<(&str, Vec<&Event>)> = Vec::new();
    for d in &deaths {
        let Some(n) = d.detail.as_deref().filter(|_| by_them(d).is_some()) else { continue };
        match names.iter_mut().find(|(x, _)| *x == n) {
            Some((_, v)) => v.push(d),
            None => names.push((n, vec![d])),
        }
    }
    for (n, v) in names.into_iter().filter(|(_, v)| v.len() >= 3) {
        let mut c = cost(CostKind::SamePlayer, v.iter().map(|d| d.t_ms).collect(), 38 + 6 * (v.len() - 3) as u32);
        c.who = vec![n.into()];
        c.by = v[0].team.clone();
        found.push(c);
    }

    found.sort_by_key(|c| (std::cmp::Reverse(c.score), c.from_ms));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lobby::{KillRec, Lobby, LobbyEvent, LobbyPlayer};

    fn ev(t: i64, kind: &str, who: &str, team: &str) -> Event {
        let some = |x: &str| (!x.is_empty()).then(|| x.to_string());
        serde_json::from_value(serde_json::json!({"id": 0, "t_ms": t, "kind": kind, "detail": some(who), "team": some(team), "source": "killfeed", "confidence": 1.0, "status": "confirmed"})).unwrap()
    }
    fn died(t: i64, who: &str) -> Event {
        ev(t, "death", who, "pink")
    }
    fn row(t: i64, killer: &str, victim: &str, teams: (&str, &str)) -> KillRec {
        KillRec {
            t_ms: t,
            killer: Some(killer.into()),
            victim: Some(victim.into()),
            killer_team: Some(teams.0.into()),
            victim_team: Some(teams.1.into()),
            revive: teams == ("blue", "blue"),
            player_involved: killer == "P" || victim == "P",
            team_involved: true,
            ..Default::default()
        }
    }
    /// A teammate goes down.
    fn mate(t: i64, who: &str) -> KillRec {
        row(t, "X", who, ("pink", "blue"))
    }
    /// You, Moss and Juno against others, for ten minutes.
    fn game(events: Vec<Event>, kills: Vec<KillRec>, wipes: &[i64], end: Option<EndKind>) -> Session {
        let mut s = Session::new(0, "P");
        let player = |n: &str| LobbyPlayer { name: n.into(), team: Some("blue".into()), is_player: n == "P", ..Default::default() };
        let lobby = Lobby {
            players: ["P", "Moss", "Juno"].map(player).into(),
            events: wipes.iter().map(|&t| LobbyEvent { t_ms: t, kind: LobbyEventKind::Wipe, team: Some("blue".into()), player: None, by_team: Some("pink".into()), source: "killfeed".into() }).collect(),
            ..Default::default()
        };
        s.matches.push(Match {
            index: 1,
            label: "Match 1".into(),
            started_ms: 0,
            ended_ms: Some(600_000),
            end_kind: end,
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
            ..Default::default()
        });
        s
    }
    fn kinds(s: &Session) -> Vec<CostKind> {
        costs(s).iter().map(|c| c.kind).collect()
    }

    #[test]
    fn your_whole_team_down_is_one_thing() {
        let c = costs(&game(vec![died(104_000, "X")], vec![mate(100_000, "Moss"), mate(109_000, "Juno")], &[109_000], None));
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!((c[0].kind, c[0].count, c[0].all, c[0].span_ms, c[0].from_ms, c[0].by.as_deref()), (CostKind::Wiped, 3, true, 9_000, 92_000, Some("pink")));
        // One of the three wasn't read, or none were.
        let c = costs(&game(vec![died(104_000, "X")], vec![mate(100_000, "Moss")], &[109_000], None));
        assert_eq!((c[0].kind, c[0].count, c[0].all), (CostKind::Wiped, 2, false));
        let c = costs(&game(vec![], vec![], &[109_000], None));
        assert_eq!((c[0].kind, c[0].count, c[0].from_ms), (CostKind::Wiped, 0, 101_000));
    }

    #[test]
    fn someone_picked_up_and_down_again_counts_once_in_a_wipe() {
        let kills = vec![mate(90_000, "Moss"), row(94_000, "Juno", "Moss", ("blue", "blue")), mate(100_000, "Moss"), mate(106_000, "Juno")];
        let c = costs(&game(vec![died(103_000, "X")], kills, &[106_000], None));
        assert_eq!((c[0].count, c[0].all, c[0].at.as_slice()), (3, true, &[100_000, 103_000, 106_000][..]));
    }

    #[test]
    fn a_fight_is_lost_with_fewer_elims_than_deaths() {
        let kills = || vec![mate(100_000, "Moss")];
        let c = costs(&game(vec![died(107_000, "X"), ev(105_000, "elim", "Y", "pink")], kills(), &[], None));
        assert_eq!((c[0].kind, c[0].count, c[0].elims, c[0].who.as_slice(), c[0].span_ms), (CostKind::LostFight, 2, 1, &["Moss".to_string()][..], 7_000));
        // An even one isn't, nor one you weren't in.
        assert!(costs(&game(vec![died(107_000, "X"), ev(98_000, "elim", "Y", "pink"), ev(105_000, "elim", "Z", "pink")], kills(), &[], None)).is_empty());
        assert!(costs(&game(vec![], vec![mate(100_000, "Moss"), mate(105_000, "Juno")], &[], None)).is_empty());
    }

    #[test]
    fn the_last_minute_is_of_play_not_of_the_results() {
        // Play stopped at 575 s at the latest; the clock says 562 s.
        let mut s = game(vec![died(505_000, "X")], vec![], &[], Some(EndKind::Out));
        assert!(costs(&s).is_empty());
        s.clock_marks = vec![(400_000, 162), (552_000, 10)];
        assert_eq!(kinds(&s), [CostKind::Late]);
        // Overtime, or over with time left: the results say when.
        s.clock_marks = vec![(400_000, 60)];
        s.matches[0].events = vec![died(490_000, "X")];
        assert!(costs(&s).is_empty());
        s.matches[0].events = vec![died(505_000, "X")];
        s.clock_marks = vec![(552_000, 100)];
        assert!(costs(&s).is_empty());
        s.matches[0].events = vec![died(516_000, "X")];
        assert_eq!(kinds(&s), [CostKind::Late]);
    }

    /// From a match: wiped at 619 s and again at 645 s, with a death at 631 s.
    #[test]
    fn a_death_is_part_of_one_wipe() {
        let s = game(vec![died(603_000, "X"), died(645_000, "X")], vec![mate(631_000, "Moss")], &[619_000, 645_000], None);
        let mut at: Vec<Vec<i64>> = costs(&s).into_iter().filter(|c| c.kind == CostKind::Wiped).map(|c| c.at).collect();
        at.sort();
        assert_eq!(at, [vec![603_000, 631_000], vec![645_000]]);
    }

    #[test]
    fn a_wipe_is_not_told_again_as_a_fight() {
        // Your death was read nine seconds late.
        let c = costs(&game(vec![died(118_000, "X")], vec![mate(107_000, "Moss"), mate(109_000, "Juno")], &[109_000], None));
        assert_eq!((c.len(), c[0].kind, c[0].count, c[0].all), (1, CostKind::Wiped, 3, true));
        // Or you were picked up in it, as far as could be read.
        let kills = vec![mate(104_000, "Moss"), row(106_000, "Juno", "P", ("blue", "blue")), mate(109_000, "Juno")];
        assert_eq!(kinds(&game(vec![died(103_000, "X")], kills, &[109_000], None)), [CostKind::Wiped]);
    }

    #[test]
    fn the_last_minute_counts_only_when_you_lost() {
        let s = |end| game(vec![died(560_000, "X")], vec![], &[], Some(end));
        let c = costs(&s(EndKind::Out));
        assert_eq!((c[0].kind, c[0].late, c[0].who.as_slice()), (CostKind::Late, true, &["X".to_string()][..]));
        for end in [EndKind::Victory, EndKind::Advance, EndKind::Generic] {
            assert!(costs(&s(end)).is_empty(), "{end:?}");
        }
        // A wipe hurts more then.
        let wiped = |t| costs(&game(vec![], vec![], &[t], Some(EndKind::Out)))[0].score;
        assert!(wiped(560_000) > wiped(300_000));
    }

    #[test]
    fn down_again_without_an_elim_in_between() {
        let c = costs(&game(vec![died(100_000, "X"), died(131_000, "Y")], vec![], &[], None));
        assert_eq!((c.len(), c[0].kind, c[0].count, c[0].span_ms), (1, CostKind::Again, 2, 31_000));
        assert!(!kinds(&game(vec![died(100_000, "X"), ev(120_000, "elim", "Z", "pink"), died(131_000, "Y")], vec![], &[], None)).contains(&CostKind::Again));
        assert!(!kinds(&game(vec![died(100_000, "X"), died(150_000, "Y")], vec![], &[], None)).contains(&CostKind::Again));
    }

    #[test]
    fn the_same_player_three_times() {
        let deaths = |n: i64, who: &str, team: &str| (0..n).map(|i| ev(100_000 + i * 100_000, "death", who, team)).collect::<Vec<_>>();
        let c = costs(&game(deaths(3, "X", "pink"), vec![], &[], None));
        assert_eq!((c[0].kind, c[0].count, c[0].at.len(), c[0].by.as_deref()), (CostKind::SamePlayer, 3, 3, Some("pink")));
        assert!(!kinds(&game(deaths(2, "X", "pink"), vec![], &[], None)).contains(&CostKind::SamePlayer));
        // A teammate's gas, or nobody knows who.
        assert!(costs(&game(deaths(3, "Moss", "blue"), vec![], &[], None)).is_empty());
        assert!(costs(&game(deaths(3, "", ""), vec![], &[], None)).is_empty());
    }

    #[test]
    fn worst_first_and_not_too_many() {
        let deaths = (0..12).map(|i| died(50_000 + i * 48_000, &format!("P{i}"))).collect();
        let mut s = game(deaths, vec![], &[200_000, 300_000, 400_000], None);
        for i in [3, 6, 9] {
            let e = &mut s.matches[0].events[i];
            e.detail = Some("X".into());
        }
        let c = costs(&s);
        assert_eq!(c.iter().map(|c| c.kind).collect::<Vec<_>>(), [CostKind::Wiped, CostKind::Wiped, CostKind::SamePlayer]);
        assert!(c.windows(2).all(|w| w[0].score >= w[1].score));
        // Counting leaves none out.
        let t = troubles(&s);
        assert_eq!(t.iter().find(|t| t.kind == CostKind::Wiped).map(|t| t.times), Some(3));
        assert_eq!(t.iter().filter(|t| t.kind == CostKind::Wiped).count(), 1);
    }

    #[test]
    fn troubles_count_every_round_and_keep_the_worst() {
        let mut s = game(vec![], vec![], &[200_000], Some(EndKind::Advance));
        // The second round was lost, wiped in its last minute.
        let mut last = game(vec![], vec![], &[560_000], Some(EndKind::Out)).matches.remove(0);
        last.index = 2;
        s.matches.push(last);
        let t = troubles(&s);
        assert_eq!((t.len(), t[0].kind, t[0].times), (1, CostKind::Wiped, 2));
        assert_eq!((t[0].worst.round, t[0].worst.late), (1, true));
        assert!(troubles(&game(vec![], vec![], &[], None)).is_empty());
    }
}
