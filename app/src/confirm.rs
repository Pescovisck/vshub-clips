//! What the app isn't sure of in a match, as questions with a best guess, and
//! what becomes of the answers. Nothing here is asked while a game is on.
//!
//! An answer is kept with the event or kill feed row it's about, where it
//! wins over every read however often the match is worked out again, and it
//! teaches the app the same misread or icon elsewhere (`taught`).

use serde::Serialize;

use crate::lobby::{KillRec, LobbyPlayer, OWN_SLOT};
use crate::session::{Event, EventKind, EventStatus, Match, Session};
use crate::store::Store;
use crate::taught::{Taught, find_player};
use crate::text::{name_similarity, norm_alnum};
use crate::types::Source;
use crate::weapon::Cut;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    /// Who did you eliminate, who eliminated you.
    Elim,
    Death,
    /// One side of someone else's kill feed row.
    Killer,
    Victim,
    Reviver,
    Revived,
    /// Whose icon this is.
    Weapon,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Guess {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
}

/// Where on screen it can be seen: a moment, and a part of the frame.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Picture {
    pub at_ms: i64,
    /// x, y, width, height as fractions of a 16:9 frame.
    pub rect: [f32; 4],
}

#[derive(Debug, Clone, Serialize)]
pub struct Question {
    pub id: String,
    pub ask: Ask,
    pub round: usize,
    pub t_ms: i64,
    /// It's about one of your own elims or deaths.
    pub yours: bool,
    /// Your event it's about.
    pub event: Option<u32>,
    /// The kill feed rows it's about, as places in the match's `kills`.
    pub rows: Vec<usize>,
    /// What was read, when that says anything.
    pub read: Option<String>,
    /// The team its colour says.
    pub team: Option<String>,
    /// The likeliest answers, best first. May be empty.
    pub guesses: Vec<Guess>,
    pub picture: Option<Picture>,
    /// The icon in question (`weapon::Cut` as text).
    pub icon: Option<String>,
}

/// Something you answered, to take back.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Answered {
    pub id: String,
    pub ask: Ask,
    pub round: usize,
    pub t_ms: i64,
    pub answer: String,
    pub rows: usize,
}

pub enum Reply {
    /// A player's name, or a weapon ("" for no weapon).
    Is(String),
    Skip,
}

/// The feed and the other places an elim is read from are this far apart at most.
const NEAR_MS: i64 = 7_000;
/// Icons this alike are one question.
const SAME_ICON: f32 = 0.80;
/// A guess under this is no better than any other player.
const GUESS_MIN: f32 = 0.35;
/// Names are drawn in their team's colour: text without one has to look
/// more like a name.
const COLOURLESS_MIN: f32 = 0.5;
const YOU_MIN: f32 = 0.6;
const OFF_COLOUR_MIN: f32 = 0.8;
/// Of a weapon: less than what names one, but some likeness.
const WEAPON_GUESS_MIN: f32 = 0.6;
const GUESSES: usize = 3;

/// Places on screen: the kill feed and one row of it, the elimination popup,
/// the death screen.
const FEED: [f32; 4] = [0.72, 0.014, 0.28, 0.156];
const ROW_H: f32 = 0.042;
const POPUP: [f32; 4] = [0.32, 0.58, 0.36, 0.16];
const DEATH: [f32; 4] = [0.25, 0.3, 0.5, 0.5];

/// Kill feed rows go by their time, and their place among those of the same moment.
fn row_id(round: usize, m: &Match, i: usize) -> String {
    let t = m.kills[i].t_ms;
    format!("k{round}:{t}:{}", m.kills[..i].iter().filter(|k| k.t_ms == t).count())
}

fn known(m: &Match, name: &Option<String>) -> bool {
    name.as_ref().is_some_and(|n| m.lobby.players.iter().any(|p| p.name == *n))
}

/// Text of the game's own screens that strays into the feed.
fn screen_text(read: &str) -> bool {
    const WORDS: [&str; 10] = ["EXTRACTED", "SECONDPLAC", "FIRSTPLAC", "THIRDPLAC", "STANDARD", "ELIMINAT", "RESPAWN", "CASHOUT", "OVERTIME", "SCOREBOARD"];
    let u = crate::text::fold_confusables(&norm_alnum(read).to_uppercase());
    WORDS.iter().any(|w| u.contains(&crate::text::fold_confusables(w)))
        // Distances and clocks: "8m19m", "11:30AM".
        || read.split_whitespace().all(crate::text::is_distance)
        || (norm_alnum(read).chars().filter(|c| c.is_ascii_digit()).count() * 2 > norm_alnum(read).chars().count() && read.to_lowercase().ends_with('m'))
}

/// How well a misread fits a name: alike as a whole, or its letters in the
/// name's order ("pEr_HtIv" in CoPpEr_KeTtLe).
fn fit(read: &str, p: &LobbyPlayer) -> f32 {
    let low = |s: &str| norm_alnum(s).to_lowercase().chars().collect::<Vec<char>>();
    let r = low(read);
    if r.is_empty() {
        return 0.0;
    }
    std::iter::once((&p.name, 1.0))
        // Their other spellings are misreads themselves, some of someone else.
        .chain(p.aliases.iter().map(|a| (a, 0.85)))
        .map(|(a, worth)| {
            let n = low(a);
            let mut row = vec![0usize; n.len() + 1];
            for c in &r {
                let mut diagonal = 0;
                for j in 0..n.len() {
                    let up = row[j + 1];
                    row[j + 1] = if n[j] == *c { diagonal + 1 } else { up.max(row[j]) };
                    diagonal = up;
                }
            }
            // Two letters in order fit nearly any name.
            let sure = (r.len() as f32 / 5.0).min(1.0) * (n.len() as f32 / 5.0).min(1.0);
            worth * name_similarity(a, read).max(row[n.len()] as f32 / r.len() as f32 * 0.85 * sure)
        })
        // Their club's tag, in front of the name, taken for the name.
        .chain(p.club.iter().filter(|c| norm_alnum(c).len() >= 3).map(|c| 0.9 * name_similarity(c, read)))
        .fold(0.0, f32::max)
}

/// Only their club's tag was read: that says nothing about who it is next time.
fn is_club(read: &str, who: &str, players: &[LobbyPlayer]) -> bool {
    let club = find_player(who, players).and_then(|i| players[i].club.as_deref());
    club.is_some_and(|c| name_similarity(c, read) >= 0.6 && name_similarity(c, read) > name_similarity(who, read))
}

/// The players it can have been, best first.
fn guesses(read: &str, pool: Vec<&LobbyPlayer>, near: impl Fn(&LobbyPlayer) -> bool) -> Vec<Guess> {
    let mut v: Vec<(f32, &LobbyPlayer)> = pool.into_iter().map(|p| (fit(read, p) + if near(p) { 0.4 } else { 0.0 }, p)).filter(|(s, _)| *s >= GUESS_MIN).collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v.truncate(GUESSES);
    v.into_iter().map(|(_, p)| Guess { name: p.name.clone(), team: p.team.clone() }).collect()
}

fn row_picture(k: &KillRec) -> Picture {
    match k.seen {
        Some((at_ms, x, y)) => {
            // A misread's first letters can be missing.
            let x = (x - 0.02).clamp(FEED[0], 0.8);
            Picture { at_ms, rect: [x, (y - ROW_H / 2.0).max(0.0), 1.0 - x, ROW_H] }
        },
        None => Picture { at_ms: k.t_ms + 400, rect: FEED },
    }
}

/// Counts, and hasn't been taken for something else.
fn counts(e: &Event) -> bool {
    matches!(e.kind, EventKind::Elim | EventKind::Death) && matches!(e.status, EventStatus::Confirmed | EventStatus::Unverified)
}

fn is_you(m: &Match, name: &Option<String>) -> bool {
    m.lobby.players.iter().any(|p| p.is_player && Some(&p.name) == name.as_ref())
}

/// The kill feed row of one of your events: you on the right side of it, the
/// nearest in time. `other`: only a row whose other side passes this.
fn row_of(m: &Match, e: &Event, other: impl Fn(&KillRec) -> bool) -> Option<usize> {
    let mine = |k: &KillRec| if e.kind == EventKind::Elim { is_you(m, &k.killer) } else { is_you(m, &k.victim) };
    (0..m.kills.len())
        .filter(|&i| {
            let k = &m.kills[i];
            !k.duplicate && !k.team_wipe && !k.revive && !k.self_kill && (k.t_ms - e.t_ms).abs() <= NEAR_MS && mine(k) && other(k)
        })
        .min_by_key(|&i| (m.kills[i].t_ms - e.t_ms).abs())
}

/// Everything unsure in a finished match: about you first, then your team,
/// then the rest. What you skipped only with `skipped`.
pub fn questions(s: &Session, taught: &Taught, skipped: bool) -> Vec<Question> {
    if s.ended_ms.is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (round, m) in s.matches.iter().enumerate() {
        names(round, m, &mut out);
        weapons(round, m, taught, &mut out);
    }
    if !skipped {
        out.retain(|q| !s.skipped.contains(&q.id));
    }
    let team = |q: &Question| q.rows.iter().any(|&i| s.matches[q.round].kills[i].team_involved);
    // Of the others' icons, the ones seen most say the most.
    out.sort_by_key(|q| {
        let rows = if q.ask == Ask::Weapon && !q.yours { q.rows.len() } else { 0 };
        (!q.yours, q.ask == Ask::Weapon, !team(q), std::cmp::Reverse(rows), q.t_ms)
    });
    out
}

fn names(round: usize, m: &Match, out: &mut Vec<Question>) {
    let players = &m.lobby.players;
    let mut told: Vec<usize> = Vec::new();
    for e in m.events.iter().filter(|e| counts(e) && e.team.is_none() && e.user_who.is_none() && e.source != Source::Manual) {
        let other = |k: &KillRec| if e.kind == EventKind::Elim { !known(m, &k.victim) } else { !known(m, &k.killer) };
        let row = row_of(m, e, other);
        told.extend(row);
        let read = e.raw_detail.clone().filter(|r| !screen_text(r)).unwrap_or_default();
        let colour = row.and_then(|i| if e.kind == EventKind::Elim { m.kills[i].victim_team.clone() } else { m.kills[i].killer_team.clone() });
        let pool = pool(players, colour.as_deref(), |p| p.team.as_deref() != Some(OWN_SLOT));
        // With nothing read, whoever went down at that moment.
        let down = |p: &LobbyPlayer| e.kind == EventKind::Elim && read.is_empty() && m.kills.iter().any(|k| !k.duplicate && !k.revive && k.victim.as_ref() == Some(&p.name) && !known(m, &k.killer) && (k.t_ms - e.t_ms).abs() <= NEAR_MS);
        let picture = match (e.source, row) {
            (_, Some(i)) => row_picture(&m.kills[i]),
            (Source::Killfeed, None) => Picture { at_ms: e.t_ms, rect: FEED },
            (_, None) if e.kind == EventKind::Elim => Picture { at_ms: e.t_ms, rect: POPUP },
            _ => Picture { at_ms: e.t_ms, rect: DEATH },
        };
        out.push(Question {
            id: format!("e{}", e.id),
            ask: if e.kind == EventKind::Elim { Ask::Elim } else { Ask::Death },
            round,
            t_ms: e.t_ms,
            yours: true,
            event: Some(e.id),
            rows: row.into_iter().collect(),
            guesses: guesses(&read, pool, down),
            read: Some(read).filter(|r| !r.is_empty()),
            team: colour,
            picture: Some(picture),
            icon: None,
        });
    }
    for (i, k) in m.kills.iter().enumerate().filter(|(i, k)| !told.contains(i) && !k.duplicate && !k.team_wipe && !k.self_kill) {
        let (killer, victim) = (known(m, &k.killer) || k.killer_user.is_some(), known(m, &k.victim) || k.victim_user.is_some());
        // With neither side known it's hardly a row at all.
        if killer == victim {
            continue;
        }
        let (read, rgb, team, other, side) = if victim { (&k.killer_raw, k.killer_rgb, &k.killer_team, &k.victim, "killer") } else { (&k.victim_raw, k.victim_rgb, &k.victim_team, &k.killer, "victim") };
        let ask = match (k.revive, victim) {
            (false, true) => Ask::Killer,
            (false, false) => Ask::Victim,
            (true, true) => Ask::Reviver,
            (true, false) => Ask::Revived,
        };
        let other_team = players.iter().find(|p| Some(&p.name) == other.as_ref()).and_then(|p| p.team.clone());
        let team = team.clone().filter(|_| rgb.is_some());
        let pool = pool(players, team.as_deref(), |p| Some(&p.name) != other.as_ref() && (p.team == other_team) == k.revive);
        // You, or someone it plainly says, in the wrong colour.
        let off: Vec<&LobbyPlayer> = players.iter().filter(|p| Some(&p.name) != other.as_ref() && !pool.iter().any(|x| x.name == p.name) && name_similarity(&p.name, read) >= if p.is_player { YOU_MIN } else { OFF_COLOUR_MIN }).collect();
        let guesses = guesses(read, pool.into_iter().chain(off).collect(), |_| false);
        // No colour and like nobody: text from somewhere else on the screen.
        let like_someone = || guesses.iter().filter_map(|g| players.iter().find(|p| p.name == g.name)).any(|p| fit(read, p) >= COLOURLESS_MIN);
        if screen_text(read) || (team.is_none() && !like_someone()) {
            continue;
        }
        out.push(Question {
            id: format!("{}:{side}", row_id(round, m, i)),
            ask,
            round,
            t_ms: k.t_ms,
            yours: is_you(m, other),
            event: None,
            rows: vec![i],
            read: Some(read.clone()),
            team,
            guesses,
            picture: Some(row_picture(k)),
            icon: None,
        });
    }
}

/// Who it can have been: on the team its colour says, if anyone is.
fn pool<'a>(players: &'a [LobbyPlayer], colour: Option<&str>, fits: impl Fn(&LobbyPlayer) -> bool) -> Vec<&'a LobbyPlayer> {
    let all: Vec<&LobbyPlayer> = players.iter().filter(|p| !p.is_player && p.team.is_some() && fits(p)).collect();
    let on = |c: Option<&str>| all.iter().copied().filter(|p| p.team.as_deref() == c).collect::<Vec<_>>();
    // Purple where nobody is purple is pink.
    let on = Some(on(colour)).filter(|v| !v.is_empty() || colour != Some("purple")).unwrap_or_else(|| on(Some("pink")));
    if on.is_empty() { all } else { on }
}

fn weapons(round: usize, m: &Match, taught: &Taught, out: &mut Vec<Question>) {
    struct Group {
        like: Vec<f32>,
        cut: Cut,
        rows: Vec<usize>,
    }
    let mut groups: Vec<Group> = Vec::new();
    for (i, k) in m.kills.iter().enumerate() {
        if k.duplicate || k.team_wipe || k.revive || k.self_kill || k.weapon.is_some() || k.weapon_user.is_some() {
            continue;
        }
        let Some(cut) = k.icon.as_deref().and_then(Cut::from_text) else { continue };
        if cut.is_nothing(taught.icons()) {
            continue;
        }
        match groups.iter_mut().map(|g| (cut.likeness(&g.like), g)).filter(|(s, _)| *s >= SAME_ICON).max_by(|a, b| a.0.total_cmp(&b.0)) {
            Some((_, g)) => g.rows.push(i),
            None => {
                if let Some(like) = cut.features() {
                    groups.push(Group { like, cut, rows: vec![i] });
                }
            }
        }
    }
    for g in groups {
        // Shown by one of your own rows, if it has any.
        let i = g.rows.iter().copied().find(|&i| m.kills[i].player_involved).unwrap_or(g.rows[0]);
        let k = &m.kills[i];
        let event = m.events.iter().filter(|e| counts(e) && k.player_involved && (e.t_ms - k.t_ms).abs() <= NEAR_MS).filter(|e| row_of(m, e, |r| if e.kind == EventKind::Elim { r.victim == e.detail } else { r.killer == e.detail }) == Some(i)).map(|e| e.id).next();
        let guesses = g.cut.guesses(taught.icons()).into_iter().filter(|(n, s)| !n.is_empty() && *s >= WEAPON_GUESS_MIN).take(GUESSES).map(|(name, _)| Guess { name, team: None }).collect();
        out.push(Question {
            id: format!("{}:weapon", row_id(round, m, i)),
            ask: Ask::Weapon,
            round,
            t_ms: k.t_ms,
            yours: k.player_involved,
            event,
            rows: g.rows,
            read: None,
            team: None,
            guesses,
            picture: Some(row_picture(k)),
            icon: k.icon.clone(),
        });
    }
}

/// What you answered in this match, latest moment last.
pub fn answered(s: &Session) -> Vec<Answered> {
    let mut out: Vec<Answered> = Vec::new();
    for (round, m) in s.matches.iter().enumerate() {
        for e in &m.events {
            if let Some(n) = &e.user_who {
                out.push(Answered { id: format!("e{}", e.id), ask: if e.kind == EventKind::Elim { Ask::Elim } else { Ask::Death }, round, t_ms: e.t_ms, answer: n.clone(), rows: 1 });
            }
        }
        for (i, k) in m.kills.iter().enumerate() {
            let by_event = |n: &String| m.events.iter().any(|e| e.user_who.as_ref() == Some(n) && (e.t_ms - k.t_ms).abs() <= NEAR_MS);
            for (said, side, ask) in [(&k.killer_user, "killer", if k.revive { Ask::Reviver } else { Ask::Killer }), (&k.victim_user, "victim", if k.revive { Ask::Revived } else { Ask::Victim })] {
                if let Some(n) = said.as_ref().filter(|n| !by_event(n)) {
                    out.push(Answered { id: format!("{}:{side}", row_id(round, m, i)), ask, round, t_ms: k.t_ms, answer: n.clone(), rows: 1 });
                }
            }
            if let Some(w) = &k.weapon_user {
                let id = format!("w{round}:{w}");
                match out.iter_mut().find(|a| a.id == id) {
                    Some(a) => a.rows += 1,
                    None => out.push(Answered { id, ask: Ask::Weapon, round, t_ms: k.t_ms, answer: w.clone(), rows: 1 }),
                }
            }
        }
    }
    out.sort_by_key(|a| a.t_ms);
    out
}

/// Answer one question. The match is worked out again with it.
pub fn answer(s: &mut Session, taught: &mut Taught, id: &str, reply: Reply) -> Result<(), String> {
    let q = questions(s, taught, true).into_iter().find(|q| q.id == id).ok_or("That's already been answered.")?;
    match reply {
        Reply::Skip => s.skipped.push(q.id),
        Reply::Is(what) => {
            let what = what.trim();
            if q.ask == Ask::Weapon {
                let (key, icon) = (format!("{}/w{}:{what}", s.id, q.round), q.icon.unwrap_or_default());
                taught.add_icon(what, &icon, &key);
                for i in q.rows {
                    s.matches[q.round].kills[i].weapon_user = Some(what.into());
                }
            } else if what.is_empty() {
                return Err("No name was given.".into());
            } else if let Some(e) = q.event {
                name_event(s, taught, e, Some(what))?;
            } else {
                let key = format!("{}/{id}", s.id);
                let k = &mut s.matches[q.round].kills[q.rows[0]];
                let (said, read) = if matches!(q.ask, Ask::Killer | Ask::Reviver) { (&mut k.killer_user, &k.killer_raw) } else { (&mut k.victim_user, &k.victim_raw) };
                let read = &read.clone();
                *said = Some(what.into());
                if !is_club(read, what, &s.matches[q.round].lobby.players) {
                    taught.add_name(read, what, &key);
                }
            }
        }
    }
    s.recompute_with(taught);
    Ok(())
}

/// Name the other player of one of your elims or deaths. None takes it back.
pub fn name_event(s: &mut Session, taught: &mut Taught, event: u32, who: Option<&str>) -> Result<(), String> {
    let key = format!("{}/e{event}", s.id);
    taught.forget(&key);
    let m = s.matches.iter_mut().find(|m| m.events.iter().any(|e| e.id == event && matches!(e.kind, EventKind::Elim | EventKind::Death))).ok_or("Event not found")?;
    let at = m.events.iter().position(|e| e.id == event).unwrap();
    let (e, elim) = (m.events[at].clone(), m.events[at].kind == EventKind::Elim);
    // Its kill feed row says the same, so it keeps its weapon.
    if let Some(old) = &e.user_who {
        for k in m.kills.iter_mut().filter(|k| (k.t_ms - e.t_ms).abs() <= NEAR_MS) {
            let said = if elim { &mut k.victim_user } else { &mut k.killer_user };
            if said.as_ref() == Some(old) {
                *said = None;
            }
        }
    }
    let row = row_of(m, &e, |k| {
        let other = if elim { &k.victim } else { &k.killer };
        *other == e.detail || !known(m, other)
    });
    if let Some(who) = who {
        // Yourself (the void, your own explosives) or a teammate isn't a misread.
        let foe = find_player(who, &m.lobby.players).is_some_and(|i| !m.lobby.players[i].is_player);
        if let Some(i) = row.filter(|_| foe) {
            let k = &mut m.kills[i];
            *(if elim { &mut k.victim_user } else { &mut k.killer_user }) = Some(who.into());
        }
        if let Some(read) = e.raw_detail.as_deref().filter(|r| foe && !is_club(r, who, &m.lobby.players)) {
            taught.add_name(read, who, &key);
        }
    }
    let e = &mut m.events[at];
    match who {
        // It happened, then: the scoreboard's count doesn't take it away.
        Some(_) if e.status != EventStatus::Confirmed => e.user_locked = true,
        Some(_) => {}
        None => e.detail = e.raw_detail.clone(),
    }
    e.user_who = who.map(String::from);
    Ok(())
}

/// Take an answer back (`Answered::id`): the match is as it was read, and
/// the app forgets what it learned from it.
pub fn undo(s: &mut Session, taught: &mut Taught, id: &str) -> Result<(), String> {
    taught.forget(&format!("{}/{id}", s.id));
    if let Some(e) = id.strip_prefix('e').and_then(|n| n.parse().ok()) {
        name_event(s, taught, e, None)?;
    } else if let Some((round, w)) = id.strip_prefix('w').and_then(|x| x.split_once(':')) {
        let m = round.parse().ok().and_then(|r: usize| s.matches.get_mut(r)).ok_or("Not found")?;
        for k in m.kills.iter_mut().filter(|k| k.weapon_user.as_deref() == Some(w)) {
            k.weapon_user = None;
        }
    } else {
        let mut found = false;
        for (r, m) in s.matches.iter_mut().enumerate() {
            for i in 0..m.kills.len() {
                let row = row_id(r, m, i);
                let k = &mut m.kills[i];
                if id.strip_prefix(&row) == Some(":killer") {
                    found |= k.killer_user.take().is_some();
                } else if id.strip_prefix(&row) == Some(":victim") {
                    found |= k.victim_user.take().is_some();
                }
            }
        }
        if !found {
            return Err("Not found".into());
        }
    }
    s.recompute_with(taught);
    Ok(())
}

/// Would this match come out differently with what's known now?
fn stale(s: &Session, taught: &Taught) -> bool {
    s.matches.iter().any(|m| {
        let icon = |k: &KillRec| {
            let known_now = || k.icon.as_deref().and_then(Cut::from_text).and_then(|c| c.weapon(taught.icons()));
            k.weapon_user.is_none() && !k.duplicate && !k.revive && !k.self_kill && !k.team_wipe && k.icon.is_some() && (k.weapon.is_none() || k.weapon_taught) && known_now() != k.weapon
        };
        let players = &m.lobby.players;
        let name = |read: &str, now: &Option<String>, said: &Option<String>| {
            said.is_none() && !known(m, now) && taught.who(read, None, players).is_some()
        };
        m.kills.iter().any(|k| icon(k) || name(&k.killer_raw, &k.killer, &k.killer_user) || name(&k.victim_raw, &k.victim, &k.victim_user))
            || m.events.iter().any(|e| counts(e) && e.team.is_none() && e.raw_detail.as_deref().is_some_and(|r| name(r, &e.detail, &e.user_who)))
    })
}

/// Held while a match is changed by an answer, here or further down.
pub fn editing() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Bring the other matches up to date with what you just taught the app, or
/// took back (`gone`: a misread that no longer says anything). Returns the
/// ones that changed.
pub fn spread(store: &Store, except: &str, gone: &[String]) -> Vec<String> {
    let taught = crate::taught::current();
    let uses = |s: &Session| {
        let was = |raw: &str| gone.iter().any(|g| norm_alnum(g).eq_ignore_ascii_case(&norm_alnum(raw)));
        s.matches.iter().any(|m| m.kills.iter().any(|k| was(&k.killer_raw) || was(&k.victim_raw)) || m.events.iter().any(|e| e.raw_detail.as_deref().is_some_and(was)))
    };
    let mut changed = Vec::new();
    for s in store.list_sessions().into_iter().filter(|s| s.id != except && s.ended_ms.is_some() && (uses(s) || stale(s, &taught))) {
        // Someone else is at it: that ends with a rebuild of its own.
        let _one = editing();
        let Some(_claim) = crate::postmatch::Claim::take(&s.id) else { continue };
        let Ok(mut now) = store.load_session(&s.id) else { continue };
        let before = serde_json::to_value(&now).ok();
        now.recompute_with(&taught);
        if serde_json::to_value(&now).ok() == before {
            continue;
        }
        match store.save_session(&now) {
            Ok(()) => changed.push(s.id),
            Err(e) => log::warn!("{}: {e:#}", s.id),
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lobby::{RosterRead, RosterRow};

    const BLUE: [u8; 3] = [26, 140, 185];
    const PINK: [u8; 3] = [208, 58, 150];
    const ORANGE: [u8; 3] = [211, 116, 28];

    fn row(t_ms: i64, killer: (&str, [u8; 3]), victim: (&str, [u8; 3])) -> KillRec {
        KillRec { t_ms, killer_raw: killer.0.into(), victim_raw: victim.0.into(), killer_rgb: Some(killer.1), victim_rgb: Some(victim.1), ..Default::default() }
    }

    /// A match of three teams of three, all on the scoreboard. You're Ranger.
    fn game(kills: Vec<KillRec>, elims: &[(u32, i64, Option<&str>)]) -> Session {
        let mut s = Session::new(0, "Ranger");
        let m = serde_json::json!({"index": 1, "label": "Match 1", "started_ms": 0, "ended_ms": 600_000, "end_kind": null, "events": [], "scoreboards": [], "stats": s.totals});
        s.matches.push(serde_json::from_value(m).unwrap());
        let board = |names: [&str; 3], rgb| names.map(|n| -> RosterRow { serde_json::from_value(serde_json::json!({"name": n, "rgb": rgb, "own": n == "RANGER", "stats": {}})).unwrap() });
        let rows = [board(["RANGER", "MOSS", "OKAPI"], BLUE), board(["COPPERKETTLE", "HARROW", "LANTERN"], PINK), board(["JUNIPER", "SALTBUSH", "TUNDRA"], ORANGE)].concat();
        for t_ms in [50_000, 500_000] {
            s.matches[0].roster_reads.push(RosterRead { t_ms, rows: rows.clone(), teams: vec![] });
        }
        for &(id, t_ms, read) in elims {
            let e = serde_json::json!({"id": id, "t_ms": t_ms, "kind": "elim", "detail": read, "source": "popup", "confidence": 0.8, "status": "unverified"});
            s.matches[0].events.push(serde_json::from_value(e).unwrap());
        }
        s.next_event_id = 100;
        s.matches[0].kills = kills;
        s.ended_ms = Some(600_000);
        s.recompute_with(&Taught::default());
        s
    }
    fn as_json(s: &Session) -> serde_json::Value {
        serde_json::to_value(s).unwrap()
    }
    fn is(s: &str) -> Reply {
        Reply::Is(s.into())
    }

    /// An icon nobody knows: bars, or a zigzag of dots.
    fn icon(bars: bool) -> String {
        use base64::{Engine, prelude::BASE64_STANDARD};
        let on = |x: usize, y: usize| if bars { x % 12 < 5 } else { (x / 6 + y / 6) % 2 == 0 && (y / 6) % 3 != 1 };
        BASE64_STANDARD.encode((0..Cut::W * Cut::H).map(|i| if on(i % Cut::W, i / Cut::W) { 255u8 } else { 20 }).collect::<Vec<_>>())
    }

    #[test]
    fn a_misread_name_is_asked_about_with_the_likeliest_player_first() {
        let s = game(vec![row(100_000, ("pEr_HtIv", PINK), ("Moss", BLUE)), row(200_000, ("EXTRACTED", ORANGE), ("Moss", BLUE)), row(300_000, ("Harrow", PINK), ("Moss", BLUE))], &[]);
        let q = questions(&s, &Taught::default(), false);
        assert_eq!(q.len(), 1, "{q:?}");
        assert_eq!((q[0].ask, q[0].guesses[0].name.to_uppercase().as_str(), q[0].yours), (Ask::Killer, "COPPERKETTLE", false));
        assert!(q[0].guesses.iter().all(|g| g.team.as_deref() == Some("pink")));
    }

    #[test]
    fn one_answer_names_the_same_misread_and_can_be_taken_back() {
        let mut s = game(vec![row(100_000, ("pEr_HtIv", PINK), ("Moss", BLUE)), row(200_000, ("pEr_HtIv", PINK), ("Okapi", BLUE))], &[]);
        let before = as_json(&s);
        let mut t = Taught::default();
        let q = questions(&s, &t, false);
        assert_eq!(q.len(), 2);
        let name = q[0].guesses[0].name.clone();
        answer(&mut s, &mut t, &q[0].id, is(&name)).unwrap();
        assert!(s.matches[0].kills.iter().all(|k| k.killer.as_ref() == Some(&name) && k.killer_team.as_deref() == Some("pink")));
        assert!(questions(&s, &t, false).is_empty());
        // Worked out again, it stands.
        let after = as_json(&s);
        s.recompute_with(&t);
        assert_eq!(as_json(&s), after);
        let a = answered(&s);
        assert_eq!((a.len(), a[0].answer.as_str()), (1, name.as_str()));
        undo(&mut s, &mut t, &a[0].id).unwrap();
        assert!(as_json(&s) == before && t.names.is_empty());
    }

    #[test]
    fn a_club_tag_taken_for_a_name_suggests_its_wearer_and_teaches_nothing() {
        let mut players = game(vec![], &[]).matches[0].lobby.players.clone();
        let harrow = players.iter_mut().find(|p| p.name.eq_ignore_ascii_case("harrow")).unwrap();
        harrow.club = Some("SNKRD".into());
        let name = harrow.name.clone();
        assert_eq!(guesses("SNKRC", players.iter().collect(), |_| false)[0].name, name);
        assert!(is_club("SNKRC", &name, &players) && !is_club("Harow", &name, &players) && !is_club("SNKRC", "Moss", &players));
    }

    #[test]
    fn your_nameless_elim_takes_the_name_and_keeps_its_weapon() {
        let mut kills = vec![row(100_000, ("Ranger", BLUE), ("t\u{f8}\u{f8}w", PINK))];
        kills[0].weapon = Some("AKM".into());
        let mut s = game(kills, &[(1, 100_500, None), (2, 300_000, None)]);
        s.recompute_with(&Taught::default());
        let before = as_json(&s);
        let mut t = Taught::default();
        let q = questions(&s, &t, false);
        assert_eq!(q.iter().map(|q| (q.ask, q.event)).collect::<Vec<_>>(), [(Ask::Elim, Some(1)), (Ask::Elim, Some(2))]);
        answer(&mut s, &mut t, "e1", is("HARROW")).unwrap();
        for _ in 0..2 {
            let e = &s.matches[0].events[0];
            assert_eq!((e.detail.as_deref().map(str::to_uppercase).as_deref(), e.team.as_deref(), e.weapon.as_deref()), (Some("HARROW"), Some("pink"), Some("AKM")));
            s.recompute_with(&t);
        }
        assert_eq!(answered(&s).len(), 1);
        undo(&mut s, &mut t, "e1").unwrap();
        assert_eq!(s.matches[0].events[0].detail, None);
        s.matches[0].events[0].user_locked = false;
        assert_eq!(as_json(&s), before);
    }

    #[test]
    fn icons_that_look_alike_are_one_question_and_teach_the_app() {
        let with = |t, who: &str, bars| KillRec { icon: Some(icon(bars)), ..row(t, (who, PINK), ("Moss", BLUE)) };
        let mut s = game(vec![with(100_000, "Harrow", true), with(200_000, "Lantern", false), with(300_000, "Lantern", true)], &[]);
        let before = as_json(&s);
        let mut t = Taught::default();
        let q = questions(&s, &t, false);
        assert_eq!(q.iter().map(|q| (q.ask, q.rows.clone())).collect::<Vec<_>>(), [(Ask::Weapon, vec![0, 2]), (Ask::Weapon, vec![1])]);
        answer(&mut s, &mut t, &q[0].id, is("Goo Gun")).unwrap();
        let arms = |s: &Session| s.matches[0].kills.iter().map(|k| k.weapon.clone()).collect::<Vec<_>>();
        let goo = Some("Goo Gun".to_string());
        assert_eq!(arms(&s), [goo.clone(), None, goo.clone()]);
        // Another match knows it by itself, for as long as you stand by it.
        let mut other = game(vec![with(100_000, "Harrow", true)], &[]);
        assert!(stale(&other, &t));
        other.recompute_with(&t);
        assert!(arms(&other) == [goo] && !stale(&other, &t) && answered(&other).is_empty());
        let a = answered(&s);
        assert_eq!((a.len(), a[0].rows), (1, 2));
        undo(&mut s, &mut t, &a[0].id).unwrap();
        assert_eq!(as_json(&s), before);
        assert!(stale(&other, &t));
        other.recompute_with(&t);
        assert_eq!(arms(&other), [None]);
        // No weapon is an answer too.
        answer(&mut s, &mut t, &q[0].id, is("")).unwrap();
        assert_eq!((arms(&s), questions(&s, &t, false).len()), (vec![None, None, None], 1));
    }

    #[test]
    fn a_skipped_question_stays_away_until_asked_for() {
        let mut s = game(vec![row(100_000, ("pEr_HtIv", PINK), ("Moss", BLUE))], &[]);
        let mut t = Taught::default();
        let id = questions(&s, &t, false)[0].id.clone();
        answer(&mut s, &mut t, &id, Reply::Skip).unwrap();
        assert_eq!((questions(&s, &t, false).len(), questions(&s, &t, true).len()), (0, 1));
        s.ended_ms = None;
        assert!(questions(&s, &t, true).is_empty(), "never while it's played");
    }
}
