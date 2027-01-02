//! Who a game was played with: your build, your teammates, and how it went
//! against each opponent and with each weapon. For the stats across games.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::lobby::OWN_SLOT;
use crate::session::{Event, EventKind, EventStatus, Session};
use crate::text::{fold_confusables, name_similarity, norm_alnum, strip_tag_fuzzy};

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Company {
    /// L, M or H: the one your row on the scoreboard showed most. Not from a
    /// single read, which can be wrong.
    pub build: Option<char>,
    pub mates: Vec<String>,
    pub foes: Vec<Foe>,
    /// Your elims with each weapon that could be told.
    pub weapons: BTreeMap<String, u32>,
}

/// An opponent you took out, or who took you out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Foe {
    pub name: String,
    pub elims: u32,
    pub deaths: u32,
}

/// Still counted, and with a name read off the screen.
fn counts(e: &&Event) -> bool {
    matches!(e.status, EventStatus::Confirmed | EventStatus::Unverified)
}

/// Not a counter off the screen ("Mode :3/3").
fn a_name(n: &str) -> bool {
    !n.contains([':', '/'])
}

pub fn company(s: &Session) -> Company {
    let mut out = Company::default();
    let mut builds: BTreeMap<char, usize> = BTreeMap::new();
    for m in &s.matches {
        for b in m.roster_reads.iter().flat_map(|r| &r.rows).filter(|r| r.own).filter_map(|r| r.build) {
            *builds.entry(b).or_default() += 1;
        }
        // Teammates the scoreboard missed too, as long as the kill feed had
        // them: a garbled name doesn't come back in another game.
        for p in m.lobby.players.iter().filter(|p| !p.is_player && p.team.as_deref() == Some(OWN_SLOT) && a_name(&p.name)) {
            let name = strip_tag_fuzzy(&p.name);
            if !out.mates.contains(&name) {
                out.mates.push(name);
            }
        }
        for e in m.events.iter().filter(counts) {
            if let (EventKind::Elim, Some(w)) = (e.kind, &e.weapon) {
                *out.weapons.entry(w.clone()).or_default() += 1;
            }
            let Some(foe) = m.lobby.players.iter().find(|p| a_name(&p.name) && !p.is_player && p.team.as_deref() != Some(OWN_SLOT) && Some(&p.name) == e.detail.as_ref()) else { continue };
            let (elims, deaths) = match e.kind {
                EventKind::Elim => (1, 0),
                EventKind::Death => (0, 1),
                _ => continue,
            };
            let name = strip_tag_fuzzy(&foe.name);
            match out.foes.iter_mut().find(|f| f.name == name) {
                Some(f) => (f.elims, f.deaths) = (f.elims + elims, f.deaths + deaths),
                None => out.foes.push(Foe { name, elims, deaths }),
            }
        }
    }
    out.build = builds.into_iter().max_by_key(|b| b.1).filter(|b| b.1 >= 2).map(|b| b.0);
    out
}

/// Two spellings of a name in different games are the same player from here.
const SAME: f32 = 0.88;
/// Shorter names have to match letter for letter.
const SHORT: usize = 5;

/// One spelling per player across games: the one read in most of them.
pub fn one_spelling(all: &mut [Company]) {
    let plain = |n: &str| fold_confusables(&norm_alnum(n));
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for c in all.iter() {
        for n in c.mates.iter().chain(c.foes.iter().map(|f| &f.name)) {
            *seen.entry(n.clone()).or_default() += 1;
        }
    }
    let mut names: Vec<(String, usize)> = seen.into_iter().collect();
    names.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut kept: Vec<(String, String)> = Vec::new();
    let mut to: BTreeMap<String, String> = BTreeMap::new();
    for (n, _) in names {
        let p = plain(&n);
        let len = p.chars().count();
        let same = kept.iter().find(|(k, kp)| *kp == p || (len.min(kp.chars().count()) >= SHORT && len.abs_diff(kp.chars().count()) <= 2 && name_similarity(k, &n) >= SAME));
        match same {
            Some((k, _)) => {
                to.insert(n, k.clone());
            }
            None => kept.push((n, p)),
        }
    }
    for c in all.iter_mut() {
        for n in c.mates.iter_mut() {
            if let Some(k) = to.get(n) {
                *n = k.clone();
            }
        }
        c.mates.sort();
        c.mates.dedup();
        for f in std::mem::take(&mut c.foes) {
            let name = to.get(&f.name).cloned().unwrap_or(f.name);
            match c.foes.iter_mut().find(|x| x.name == name) {
                Some(x) => (x.elims, x.deaths) = (x.elims + f.elims, x.deaths + f.deaths),
                None => c.foes.push(Foe { name, ..f }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lobby::{RosterRead, RosterRow};

    fn game() -> Session {
        let player = |name: &str, team: &str, build: &str, me: bool, confirmed: bool| serde_json::json!({"name": name, "team": team, "first_seen_ms": 0, "last_seen_ms": 0, "confirmed": confirmed, "is_player": me, "build": build});
        let event = |id: u32, kind: &str, who: &str, status: &str| serde_json::json!({"id": id, "t_ms": id * 1000, "kind": kind, "detail": who, "source": "killfeed", "confidence": 1.0, "status": status});
        let lobby = serde_json::json!({"players": [
            player("Me", "blue", "L", true, true), player("Moss", "blue", "H", false, true), player("Juno#1234", "blue", "H", false, false), player("Mode :3/3", "blue", "H", false, true),
            player("Harrow", "pink", "M", false, true), player("Okapi", "orange", "M", false, true)], "teams": [], "events": [], "team_count": 3});
        let m = serde_json::json!({"index": 1, "label": "Match 1", "started_ms": 0, "ended_ms": 60_000, "end_kind": null, "end_text": null, "events": [
            event(1, "elim", "Harrow", "confirmed"), event(2, "elim", "Harrow", "unverified"), event(3, "elim", "Harrow", "duplicate"),
            event(4, "death", "Harrow", "confirmed"), event(5, "death", "Okapi", "confirmed"), event(6, "elim", "Hxrrzw", "confirmed"), event(7, "assist", "Okapi", "confirmed")],
            "scoreboards": [], "stats": Session::new(0, "Me").totals, "lobby": lobby});
        let mut s = Session::new(0, "Me");
        s.matches.push(serde_json::from_value(m).unwrap());
        let row = |own: bool, build: char| RosterRow { name: "X".into(), rgb: None, own, stats: Default::default(), build: Some(build), tag: None, rs: None, cells: false, id: None, console: None };
        s.matches[0].roster_reads = [(true, 'H'), (true, 'L'), (true, 'L'), (false, 'M'), (false, 'M'), (false, 'M')].map(|(own, b)| RosterRead { t_ms: 0, rows: vec![row(own, b)], teams: vec![] }).to_vec();
        s
    }

    #[test]
    fn build_teammates_and_opponents() {
        let c = company(&game());
        assert_eq!((c.build, c.mates.as_slice()), (Some('L'), &["Moss".to_string(), "Juno".to_string()][..]));
        let mut once = game();
        once.matches[0].roster_reads.truncate(2);
        assert_eq!(company(&once).build, None);
        assert_eq!(c.foes, [Foe { name: "Harrow".into(), elims: 2, deaths: 1 }, Foe { name: "Okapi".into(), elims: 0, deaths: 1 }]);
    }

    #[test]
    fn weapons_count_your_real_elims_only() {
        let mut s = game();
        for e in &mut s.matches[0].events {
            e.weapon = (e.id != 2).then(|| "AKM".into());
        }
        // 1 and 6; not 2 (no weapon), 3 (a duplicate), 4 and 5 (deaths).
        assert_eq!(company(&s).weapons, BTreeMap::from([("AKM".to_string(), 2)]));
    }

    #[test]
    fn one_player_keeps_one_spelling_across_games() {
        let with = |mates: &[&str], foe: &str| Company { build: None, mates: mates.iter().map(|m| m.to_string()).collect(), foes: vec![Foe { name: foe.into(), elims: 1, deaths: 0 }], weapons: BTreeMap::new() };
        let mut all = [with(&["TreeFiddler", "Moss"], "Harrowgate"), with(&["TreeFiddler"], "Harrowgate"), with(&["TREEFIDDlER", "Mossy"], "Harrowgat3"), with(&["TreeFidd1er"], "Lantern")];
        one_spelling(&mut all);
        assert!(all.iter().all(|c| c.mates.contains(&"TreeFiddler".to_string())), "{all:?}");
        assert_eq!(all[2].foes[0].name, "Harrowgate");
        assert!(all[2].mates.contains(&"Mossy".to_string()) && all[3].foes[0].name == "Lantern");
    }
}
