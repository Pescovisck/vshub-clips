//! The lobby model: who is in the match, on which team, and what happened
//! between teams (kills, revives, wipes, leavers, joiners).
//!
//! Everything here is *derived* from raw reads stored on the match (killfeed
//! entries, scoreboard rosters, chat lines, own-team wipe banners) and rebuilt
//! from scratch on every update. So a name misread in a messy killfeed early
//! on is corrected as soon as a clean scoreboard read arrives, and the final
//! rebuild at the end of the match uses everything that was seen.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::session::{EventKind, Match};
use crate::taught::find_player;
use crate::text::{fold_confusables, hsv, name_similarity, norm_alnum, strip_tag_fuzzy};
use crate::types::ScoreRow;

/// A killfeed entry as read, plus fields resolved against the lobby.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct KillRec {
    pub t_ms: i64,
    pub killer_raw: String,
    pub victim_raw: String,
    #[serde(default)]
    pub killer_rgb: Option<[u8; 3]>,
    #[serde(default)]
    pub victim_rgb: Option<[u8; 3]>,
    /// Same team colour on both sides: a revive, not a kill.
    #[serde(default)]
    pub revive: bool,
    /// Read as a second identical row while the first was still on screen:
    /// a real repeat (an instant revive and the same kill again), never a re-read.
    #[serde(default)]
    pub second: bool,
    /// The weapon or gadget, from the row's icon. None: couldn't tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon: Option<String>,
    /// `weapon` isn't from reading the row but from what you said it is, or
    /// taught the app. Worked out again on every rebuild.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub weapon_taught: bool,
    /// What the icon looked like, when it couldn't be named (`weapon::Cut`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// A moment the row was easy to see, its left edge and its middle then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<(i64, f32, f32)>,
    /// What you said they were. They win over every read; an empty weapon is
    /// no weapon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub killer_user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub victim_user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon_user: Option<String>,
    // ---- derived
    #[serde(default)]
    pub killer: Option<String>,
    #[serde(default)]
    pub victim: Option<String>,
    #[serde(default)]
    pub killer_team: Option<String>,
    #[serde(default)]
    pub victim_team: Option<String>,
    /// Your team was the killer or the victim.
    #[serde(default)]
    pub team_involved: bool,
    /// You were the killer or the victim.
    #[serde(default)]
    pub player_involved: bool,
    /// A "TEAM > TEAM" wipe announcement rather than a player kill.
    #[serde(default)]
    pub team_wipe: bool,
    /// The victim eliminated themselves (killfeed row with no killer).
    #[serde(default)]
    pub self_kill: bool,
    /// A revive of someone who eliminated themselves: shown, but the game
    /// doesn't credit the reviver.
    #[serde(default)]
    pub no_credit: bool,
    /// Duplicate read of another entry (e.g. a club tag read as the name).
    #[serde(default)]
    pub duplicate: bool,
    /// A teammate eliminated you (their gas, their explosives): a same-team
    /// row at the moment you died, not a revive.
    #[serde(default)]
    pub team_kill: bool,
    /// Headshot marker detected on this killfeed row.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub headshot: bool,
}

/// One player row from a scoreboard read.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RosterRow {
    pub name: String,
    /// Row background colour (team colour); None for your own white row.
    pub rgb: Option<[u8; 3]>,
    /// This is your highlighted row.
    pub own: bool,
    pub stats: ScoreRow,
    /// Build letter shown in front of the name: 'L', 'M' or 'H' (a skull
    /// replaces it while the player is dead).
    #[serde(default)]
    pub build: Option<char>,
    /// Club tag in the box before the name ("FFOLK"), if read.
    #[serde(default)]
    pub tag: Option<String>,
    /// Ranked score shown in front of the name (ranked only).
    #[serde(default)]
    pub rs: Option<i32>,
    /// Read cell by cell (`detector::parse_rows`): every number is in its own
    /// column, whatever the board.
    #[serde(default)]
    pub cells: bool,
    /// The "1234" of their "#1234". When it's there the club tag was read
    /// with it (`idents`), and no tag means they wear none.
    #[serde(default)]
    pub id: Option<String>,
    /// True if a console/crossplay platform marker was detected beside the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RosterTeam {
    pub name: Option<String>,
    pub rgb: Option<[u8; 3]>,
    pub cash: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosterRead {
    pub t_ms: i64,
    pub rows: Vec<RosterRow>,
    #[serde(default)]
    pub teams: Vec<RosterTeam>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChatKind {
    Left,
    Joined,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRec {
    pub t_ms: i64,
    pub kind: ChatKind,
    pub name_raw: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LobbyPlayer {
    pub name: String,
    pub team: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    #[serde(default)]
    pub joined_ms: Option<i64>,
    #[serde(default)]
    pub left_ms: Option<i64>,
    /// Latest scoreboard stats for this player.
    #[serde(default)]
    pub stats: Option<ScoreRow>,
    /// Seen on at least one scoreboard (high-confidence name).
    pub confirmed: bool,
    pub is_player: bool,
    /// Build (L/M/H), the letter read most often on the scoreboard.
    #[serde(default)]
    pub build: Option<char>,
    /// Club tag(s) read in front of the name. A killfeed side read as just
    /// the tag ("FFOLK") still identifies the player.
    #[serde(default)]
    pub tags: Vec<String>,
    /// The club tag they wear, the one read most.
    #[serde(default)]
    pub club: Option<String>,
    /// The "1234" of their "#1234".
    #[serde(default)]
    pub id: Option<String>,
    /// Platform hint from scoreboard marker (`Some(true)` = console/crossplay).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console: Option<bool>,
    /// Reserved for Phase 3B loadout-tax OCR.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specialization: Option<String>,
    /// Reserved for Phase 3B loadout-tax OCR.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gadgets: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LobbyTeam {
    pub slot: String,
    pub rgb: [u8; 3],
    pub own: bool,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub cash: Option<i64>,
    pub players: Vec<String>,
    pub wipes: u32,
    pub kills: u32,
    pub deaths: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LobbyEventKind {
    Wipe,
    Left,
    Joined,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LobbyEvent {
    pub t_ms: i64,
    pub kind: LobbyEventKind,
    pub team: Option<String>,
    #[serde(default)]
    pub player: Option<String>,
    /// For wipes: the team that finished it.
    #[serde(default)]
    pub by_team: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Lobby {
    pub players: Vec<LobbyPlayer>,
    pub teams: Vec<LobbyTeam>,
    pub events: Vec<LobbyEvent>,
    /// Number of teams in the match (3 for Quick Cash, 4 for Cashout/Ranked).
    pub team_count: usize,
    /// One side against the other (Point Break, Power Shift, Team
    /// Deathmatch): shown as blue against red, without team names.
    #[serde(default)]
    pub two_sides: bool,
}

/// Team slots as the game colours them. Your team is always blue.
pub const OWN_SLOT: &str = "blue";

/// Fallback colours measured from 1080p captures (used until the screen gives
/// better ones). Purple only appears in 4-team modes.
pub fn default_colour(slot: &str) -> [u8; 3] {
    match slot {
        "blue" => [26, 140, 185],
        "orange" => [211, 116, 28],
        "pink" => [208, 58, 150],
        "purple" => [140, 82, 214],
        _ => [150, 150, 150],
    }
}

/// Classify a team colour by hue.
pub fn slot_for(rgb: [u8; 3]) -> Option<&'static str> {
    let (h, s, v) = hsv(rgb);
    if s < 0.3 || v < 0.3 {
        return None;
    }
    Some(match h {
        h if (170.0..=245.0).contains(&h) => "blue",
        h if (10.0..=55.0).contains(&h) => "orange",
        h if (245.0..=290.0).contains(&h) => "purple",
        h if h >= 290.0 || h < 10.0 => "pink",
        _ => return None,
    })
}

/// Separate killfeed rows that make a name a player with no board to show it.
const REGULAR_ROWS: usize = 4;

/// Is the other team red? Only modes with two sides use it (Point Break
/// 2026-12: hue 349, against 322 for the pink of three-team modes). One
/// colour can be measured wrong, so most of the match has to agree.
fn plays_red(m: &Match) -> bool {
    let rows = m.roster_reads.iter().flat_map(|r| r.rows.iter()).filter(|r| !r.own).filter_map(|r| r.rgb);
    let feed = m.kills.iter().flat_map(|k| [k.killer_rgb, k.victim_rgb]).flatten();
    let hues: Vec<f32> = rows.chain(feed).filter(|c| slot_for(*c) == Some("pink")).map(|c| hsv(c).0).collect();
    let red = hues.iter().filter(|h| **h >= 337.0 || **h < 10.0).count();
    hues.len() >= 6 && red * 3 > hues.len() * 2
}

pub const DEAD_MS: i64 = 25_000;

/// Does what was read name one of your teammates?
pub(crate) fn names_teammate(players: &[LobbyPlayer], raw: &str) -> bool {
    let words: Vec<&str> = raw.split_whitespace().filter(|w| !crate::text::is_distance(w)).collect();
    players.iter().filter(|p| p.team.as_deref() == Some(OWN_SLOT) && !p.is_player).any(|p| {
        (0..words.len()).any(|k| {
            let c = words[k..].join(" ");
            std::iter::once(&p.name).chain(p.aliases.iter()).any(|a| name_similarity(a, &c) >= 0.75)
        })
    })
}

struct Builder {
    players: Vec<LobbyPlayer>,
    votes: Vec<BTreeMap<String, f32>>,
    variants: Vec<BTreeMap<String, (f32, bool)>>, // name -> (weight, from scoreboard)
}

impl Builder {
    fn find(&self, name: &str, min: f32, exclude: &[usize]) -> Option<usize> {
        self.find_sim(name, min, exclude).map(|b| b.0)
    }

    fn find_sim(&self, name: &str, min: f32, exclude: &[usize]) -> Option<(usize, f32)> {
        let mut best: Option<(usize, f32)> = None;
        for (i, p) in self.players.iter().enumerate().filter(|(i, _)| !exclude.contains(i)) {
            for a in std::iter::once(&p.name).chain(p.aliases.iter()) {
                let s = name_similarity(a, name);
                if s >= min && best.map(|b| s > b.1).unwrap_or(true) {
                    best = Some((i, s));
                }
            }
        }
        best
    }

    fn add(&mut self, name: &str, slot: Option<&str>, weight: f32, scoreboard: bool, t: i64, create: bool) -> Option<usize> {
        self.add_except(name, slot, weight, scoreboard, t, create, &[])
    }

    /// `exclude`: players this name can't be (others on the same scoreboard).
    #[allow(clippy::too_many_arguments)]
    fn add_except(&mut self, name: &str, slot: Option<&str>, weight: f32, scoreboard: bool, t: i64, create: bool, exclude: &[usize]) -> Option<usize> {
        let name = clean_min(name, if scoreboard { 2 } else { 3 })?;
        let min = if scoreboard { 0.72 } else { 0.6 };
        // A killfeed name in a team's colour is someone on that team: never
        // an alias of a player the board puts on another ("StepBr0_im_stuck"
        // in purple isn't blue Roxas, however a junk alias of his reads).
        let other_team: Vec<usize> = match slot.filter(|_| !scoreboard) {
            Some(s) => (0..self.players.len())
                .filter(|&i| self.votes[i].iter().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).is_some_and(|(k, _)| k != s))
                .collect(),
            None => Vec::new(),
        };
        let exclude: Vec<usize> = exclude.iter().copied().chain(other_team).collect();
        let exclude = exclude.as_slice();
        // Ranked summary rows lead with RS and a club tag ("29204 510P
        // FISHCAKES"): failing the whole read, try it without leading words.
        let words: Vec<&str> = name.split_whitespace().collect();
        let mut name = name.clone();
        let found = self.find(&name, min, exclude).or_else(|| {
            // The best fit of the shorter readings, not the first: "30,5N
            // BREEV SQUIRTNEY_SPEARS" is Squirtney, not a "BREEN" read once.
            let (s, i, _) = (1..words.len())
                .map(|k| words[k..].join(" "))
                .filter(|s| s.chars().filter(|c| c.is_alphanumeric()).count() >= 5)
                .filter_map(|s| self.find_sim(&s, min, exclude).map(|(i, sim)| (s, i, sim)))
                .max_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))?;
            // Keep the name as the part that matched, not the RS and tag.
            name = s;
            Some(i)
        });
        let idx = match found {
            Some(i) => i,
            None if create => {
                self.players.push(LobbyPlayer { name: name.clone(), first_seen_ms: t, last_seen_ms: t, ..Default::default() });
                self.votes.push(BTreeMap::new());
                self.variants.push(BTreeMap::new());
                self.players.len() - 1
            }
            None => return None,
        };
        let p = &mut self.players[idx];
        p.first_seen_ms = p.first_seen_ms.min(t);
        p.last_seen_ms = p.last_seen_ms.max(t);
        p.confirmed |= scoreboard;
        if !p.aliases.contains(&name) {
            p.aliases.push(name.clone());
        }
        let v = self.variants[idx].entry(name).or_insert((0.0, false));
        v.0 += weight;
        v.1 |= scoreboard;
        if let Some(s) = slot {
            *self.votes[idx].entry(s.to_string()).or_insert(0.0) += weight;
        }
        Some(idx)
    }
}

/// A name cell holding only a player's "#1234" discriminator, misread
/// ("OT*2128", "T2982"): digits, at most two letters.
fn discriminator_only(name: &str) -> bool {
    let digits = name.chars().filter(|c| c.is_ascii_digit()).count();
    let letters = name.chars().filter(|c| c.is_alphabetic()).count();
    (3..=5).contains(&digits) && letters <= 2
}

/// The board cuts a name short where its tag starts ("FRODO" and
/// "OT*2128" for FRODO_O#2128): a killfeed spelling that is the chosen one
/// plus up to three more characters, read at least twice and at least as
/// often, is the whole name.
fn longer_ending<'a>(name: &str, reads: impl Iterator<Item = (&'a str, f32)>) -> String {
    let reads: Vec<(&str, f32)> = reads.collect();
    let w = |n: &str| reads.iter().filter(|(k, _)| *k == n).map(|(_, w)| *w).sum::<f32>();
    let up = name.to_uppercase();
    reads
        .iter()
        .filter(|(k, wk)| {
            let extra = k.chars().count().saturating_sub(name.chars().count());
            (1..=3).contains(&extra) && k.to_uppercase().starts_with(&up) && *wk >= 2.0 && *wk >= w(name) && k.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
        })
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
        .map(|(k, _)| k.to_string())
        .unwrap_or_else(|| name.to_string())
}

/// Capital I and lowercase l are one glyph in the killfeed; the board's
/// capitals can tell them apart, though it misreads both ways. Board reads of
/// the same spelling vote at each such letter: "Humbug_DinkIage" against
/// HUMBUG_DINKLAGE is Humbug_Dinklage.
/// The game's team names, from the built-in HUD profile.
fn official_team_names() -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| crate::hud::HudProfile::default_profile().def.rules.team_names)
}

/// A board name that is just a club tag in its box: opening and closing
/// brackets (OCR swaps the kinds and adds a stray mark: "(CFIJ$]", "[LRG]")
/// around 2-6 letters or digits, nothing else. Gives the tag.
pub(crate) fn tag_box_only(name: &str) -> Option<String> {
    let t = name.trim();
    let open = t.chars().next().is_some_and(|c| matches!(c, '[' | '(' | '{'));
    let close = t.chars().last().is_some_and(|c| matches!(c, ']' | ')' | '}'));
    if !open || !close || t.contains(' ') {
        return None;
    }
    let inner = norm_alnum(t);
    (2..=6).contains(&inner.chars().count()).then_some(inner)
}

fn settle_i_l<'a>(kf: &str, boards: impl Iterator<Item = (&'a str, f32)>) -> String {
    let k: Vec<char> = kf.chars().collect();
    let ambiguous = |c: char| matches!(c, 'I' | 'l' | '|');
    let mut votes = vec![(0.0f32, 0.0f32); k.len()];
    for (sb, w) in boards {
        let b: Vec<char> = sb.chars().collect();
        if b.len() != k.len() {
            continue;
        }
        let aligned = k.iter().zip(&b).all(|(&x, &y)| x.to_uppercase().eq(std::iter::once(y)) || (ambiguous(x) && matches!(y, 'I' | 'L')));
        if !aligned {
            continue;
        }
        for (i, &y) in b.iter().enumerate() {
            if ambiguous(k[i]) {
                match y {
                    'I' => votes[i].0 += w,
                    'L' => votes[i].1 += w,
                    _ => {}
                }
            }
        }
    }
    // The board misreads both ways ("GREATJOUDLNL" for Greatjoudini,
    // "PIAYEDBY.NICK" for playedby.nick), so it only decides where the name
    // makes one likelier: a capital I inside a word the board shows as L
    // ("DinkIage"), and a lowercase l starting a word the board shows as I
    // ("lmBatmann" for ImBatmann).
    let starts_word = |p: usize| p == 0 || !k[p - 1].is_alphanumeric();
    k.iter()
        .enumerate()
        .zip(&votes)
        .map(|((p, &c), &(i, l))| match c {
            'I' if !starts_word(p) && l > i => 'l',
            'l' | '|' if starts_word(p) && i > l => 'I',
            _ => c,
        })
        .collect()
}

/// How alike a killfeed name must be to a player of the row's colour when
/// it read closer to someone on another team.
const TEAM_FALLBACK_SIM: f32 = 0.6;

/// How long after your nameless elim popup a row with no killer read can
/// still be that elim (frames are read about every two seconds).
const KILLERLESS_ROW_MS: i64 = 4_000;
/// A same-team row with you as the victim this close to one of your deaths
/// is the teammate who eliminated you: a revive takes longer than this
/// (the quickest seen, 5 s after the death).
const TEAM_KILL_MS: i64 = 3_000;

/// `frag` is what's left of `name` with its start or end cut off: a piece of
/// it (3+ letters), or 5+ of its letters in order.
fn cut_off_of(frag: &str, name: &str) -> bool {
    let f = norm_alnum(frag).to_lowercase();
    let n = norm_alnum(name).to_lowercase();
    if f.len() < 3 || f.len() >= n.len() {
        return false;
    }
    if n.contains(&f) {
        return true;
    }
    let mut it = n.chars();
    f.len() >= 5 && f.chars().all(|c| it.any(|h| h == c))
}

fn clean(name: &str) -> Option<String> {
    clean_min(name, 3)
}

/// The RS a ranked board row leads with ("25469", "*25469", "28,908"): a
/// word of digits (four or more) and punctuation, with no letters.
fn rs_word(w: &str) -> bool {
    w.chars().filter(|c| c.is_ascii_digit()).count() >= 4 && !w.chars().any(|c| c.is_alphabetic())
}

/// `clean`, keeping names down to `min` letters and digits (the board shows
/// two-letter names like "OH" whole; the killfeed's are mostly scraps).
fn clean_min(name: &str, min: usize) -> Option<String> {
    // A ranked row's RS in front of the club tag: "25469 EEP ZEAL" is
    // [JEEP] Zeal, not a player called "EEP ZEAL".
    let toks0: Vec<&str> = name.split_whitespace().collect();
    let name = if toks0.len() >= 2 && rs_word(toks0[0]) { &name[name.find(toks0[1]).unwrap_or(0)..] } else { name };
    let tagless = strip_tag_fuzzy(name);
    let s = tagless.trim().trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-').trim();
    // Drop a leading club tag glued on by OCR, e.g. "[FFOLK] El-Cascadero".
    let s = match s.rfind(']') {
        Some(i) => s[i + 1..].trim(),
        None => s,
    };
    // A leading club tag read as a word ("SÉÄÄI ICEBEAR", "FFOLK El-Cascadero").
    let toks: Vec<&str> = s.split_whitespace().collect();
    let s = if toks.len() >= 2 && toks[0].chars().count() <= 6 && toks[0].chars().all(|c| !c.is_lowercase()) && toks[1].chars().filter(|c| c.is_alphanumeric()).count() >= 3 {
        &s[s.find(toks[1]).unwrap_or(0)..]
    } else {
        s
    };
    let alnum = s.chars().filter(|c| c.is_alphanumeric()).count();
    // "CONTESTANT" fills an empty slot while a backfiller joins: not a player.
    if alnum < min || s.len() > 32 || s.eq_ignore_ascii_case("contestant") {
        return None;
    }
    Some(s.to_string())
}

/// Clean a killfeed side before resolving it: drop distance markers ("29m")
/// and your own name glued onto another player's by a neighbouring row
/// ("DedoNuKU El-Cascadero").
fn unspill(raw: &str, player: &str) -> String {
    let toks: Vec<&str> = raw
        .split_whitespace()
        .filter(|t| !crate::text::is_distance(t))
        .collect();
    if toks.len() >= 2 && !player.trim().is_empty() {
        let mine = |t: &&str| name_similarity(t, player) >= 0.8;
        let others = toks.iter().filter(|t| !mine(t) && t.chars().filter(|c| c.is_alphanumeric()).count() >= 3).count();
        if others >= 1 && toks.iter().any(mine) {
            return toks.into_iter().filter(|t| !mine(t)).collect::<Vec<_>>().join(" ");
        }
    }
    toks.join(" ")
}

/// Up to logic 20 the reader looked for a two-sided board's revives where its
/// deaths are: the rows it saved have the deaths as revives, with deaths
/// empty or the same number. Their revives were never read.
pub fn repair_sides_columns(m: &mut Match) {
    if !plays_red(m) {
        return;
    }
    let wrong = |s: &ScoreRow| s.revives.is_some() && s.deaths.is_none_or(|d| Some(d) == s.revives);
    let rows = || m.roster_reads.iter().flat_map(|r| r.rows.iter()).filter(|r| !r.cells && r.stats.revives.is_some());
    let (n, bad) = rows().fold((0, 0), |(n, b), r| (n + 1, b + wrong(&r.stats) as usize));
    if n < 6 || bad * 10 < n * 9 {
        return;
    }
    let fix = |s: &mut ScoreRow| {
        if wrong(s) {
            s.deaths = s.revives.take();
        }
    };
    m.roster_reads.iter_mut().flat_map(|r| r.rows.iter_mut()).filter(|r| !r.cells).for_each(|r| fix(&mut r.stats));
    m.scoreboards.iter_mut().filter(|s| !s.final_screen).for_each(|s| fix(&mut s.row));
}

/// Words the board's rows never hold as a name, though the reader finds them
/// around a two-sided one ("MODE 3/3", "READY!").
fn board_text(name: &str) -> bool {
    let u = name.trim().to_uppercase();
    matches!(norm_alnum(&u).as_str(), "READY" | "GAME" | "CASH" | "MODE") || u.starts_with("MODE ") || u.starts_with("MODE:")
}

/// The weather and time line at a round's start ("SANDSTORM", "11:30AM"),
/// read as a killfeed row.
fn time_text(s: &str) -> bool {
    let u = norm_alnum(s).to_uppercase();
    u.strip_suffix("AM").or_else(|| u.strip_suffix("PM")).is_some_and(|d| (3..=4).contains(&d.len()) && d.chars().all(|c| c.is_ascii_digit() || matches!(c, 'O' | 'I' | 'L')))
}

/// What was read most often, and how often.
fn most<T: Ord>(reads: impl Iterator<Item = T>) -> Option<(T, usize)> {
    let mut n: BTreeMap<T, usize> = BTreeMap::new();
    for r in reads {
        *n.entry(r).or_default() += 1;
    }
    n.into_iter().max_by_key(|x| x.1)
}

/// `name` is a piece of `whole`, give or take a misread letter ("nsioso" and
/// "ichine" of longer names).
fn piece_of(name: &str, whole: &str) -> bool {
    let (p, w): (Vec<char>, Vec<char>) = (norm_alnum(name).to_lowercase().chars().collect(), norm_alnum(whole).to_lowercase().chars().collect());
    if p.len() < 2 || p.len() >= w.len() {
        return false;
    }
    let slack = if p.len() >= 5 { 1 } else { 0 };
    w.windows(p.len()).any(|x| x.iter().zip(&p).filter(|(a, b)| a != b).count() <= slack)
}

/// A name without the "#1234" left on it, garbled ("CYÄ5829" for CY#5829,
/// "SNAKEAH1T*O"). None if there's none.
fn without_id(name: &str, id: &str) -> Option<String> {
    let cut = name.strip_suffix(id).and_then(|n| n.strip_suffix(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.')));
    let star = || name.split_once('*').map(|(n, _)| n.strip_suffix(['t', 'T']).unwrap_or(n));
    cut.or_else(star).filter(|n| n.chars().count() >= 2).map(String::from)
}

/// One player is one ID: every row that shows an ID gets the name it was read
/// with most, and so do rows without one that spell it in a way seen with that
/// ID. Returns the other spellings, by ID.
fn names_by_id(reads: &mut [RosterRead]) -> BTreeMap<String, Vec<String>> {
    // Two people can have the same four digits: those are told apart by name.
    let shared: std::collections::BTreeSet<String> = reads
        .iter()
        .flat_map(|r| {
            let ids: Vec<&String> = r.rows.iter().filter(|x| x.cells).filter_map(|x| x.id.as_ref()).collect();
            ids.iter().enumerate().filter(|(i, id)| ids[..*i].contains(id)).map(|(_, id)| (*id).clone()).collect::<Vec<_>>()
        })
        .collect();
    let mut names: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for row in reads.iter().flat_map(|r| &r.rows).filter(|r| !r.own) {
        let Some(id) = row.id.as_ref().filter(|id| !shared.contains(*id)) else { continue };
        if let Some(n) = clean_min(&row.name, 2) {
            *names.entry(id.clone()).or_default().entry(n).or_default() += 1;
        }
    }
    let mut bare: BTreeMap<String, usize> = BTreeMap::new();
    for n in reads.iter().flat_map(|r| &r.rows).filter(|r| !r.own && r.id.is_none()).filter_map(|r| clean_min(&r.name, 2)) {
        *bare.entry(n).or_default() += 1;
    }
    let mut out = BTreeMap::new();
    for (id, spelled) in names {
        // Spellings with the ID still on them only when there's no other.
        let best = spelled.iter().max_by_key(|(n, c)| (!n.ends_with(&id), **c, n.chars().count())).map(|(n, _)| without_id(n, &id).unwrap_or(n.clone())).unwrap();
        // Without its ID the name was read more often a letter or two shorter:
        // the rest is the "#" ("LORDSMAXXtt") or a bit of the club tag.
        let (short, reads_of) = (best.to_uppercase(), |n: &str| bare.get(n).copied().unwrap_or(0));
        let best = bare
            .iter()
            .filter(|(n, c)| {
                let (n, cut) = (n.to_uppercase(), best.chars().count().saturating_sub(n.chars().count()));
                (1..=2).contains(&cut) && n.chars().count() >= 4 && (short.starts_with(&n) || short.ends_with(&n)) && **c >= 3 && **c > reads_of(&best) + spelled.get(&best).copied().unwrap_or(0)
            })
            .max_by_key(|(_, c)| **c)
            .map_or(best.clone(), |(n, _)| n.clone());
        // The ID behind the name, its "#" read as a letter or two ("CYU5829").
        let with_id = |n: &str| n.strip_suffix(id.as_str()).and_then(|n| n.to_uppercase().strip_prefix(&best.to_uppercase()).map(|x| x.chars().count() <= 2)).unwrap_or(false);
        // Another name altogether, more than once, is another person.
        let others: Vec<String> = spelled.iter().filter(|(n, c)| **n != best && !with_id(n) && (**c == 1 || name_similarity(n, &best) >= 0.4)).map(|(n, _)| n.clone()).collect();
        for row in reads.iter_mut().flat_map(|r| &mut r.rows).filter(|r| !r.own && r.id.as_ref().is_none_or(|x| *x == id)) {
            match clean_min(&row.name, 2) {
                Some(n) if n == best || others.contains(&n) || with_id(&n) => row.name = best.clone(),
                None if row.id.is_some() => row.name = best.clone(),
                _ => {}
            }
        }
        out.insert(id, others.into_iter().filter(|n| name_similarity(n, &best) >= 0.4).collect());
    }
    out
}

/// The end of a name read as a whole one ("ANDREW" for MASTER_ANDREW), or
/// scraps of a club tag in front of one ("ÄÜJJASHE" for ASHE): the same team,
/// never both on one board, and at most one of the two has an ID. Both get the
/// right name, so the numbers of both count. Returns it with the wrong one.
fn join_name_ends(reads: &mut [RosterRead], kills: &[KillRec], slot_of: &dyn Fn([u8; 3]) -> Option<&'static str>) -> Vec<(String, String)> {
    #[derive(Default)]
    struct Seen {
        id: bool,
        at: Vec<(usize, bool)>,
        teams: BTreeMap<&'static str, usize>,
    }
    let mut out: Vec<(String, String)> = Vec::new();
    loop {
        let mut names: BTreeMap<String, Seen> = BTreeMap::new();
        for (i, r) in reads.iter().enumerate() {
            for row in r.rows.iter().filter(|r| !r.own) {
                let Some(n) = clean_min(&row.name, 2).filter(|n| !n.contains(' ')) else { continue };
                let s = names.entry(n).or_default();
                s.id |= row.id.is_some();
                s.at.push((i, row.cells));
                if let Some(t) = row.rgb.and_then(slot_of) {
                    *s.teams.entry(t).or_default() += 1;
                }
            }
        }
        let low = |n: &str| norm_alnum(n).to_lowercase();
        let team = |s: &Seen| s.teams.iter().max_by_key(|t| t.1).map(|t| *t.0);
        // Killfeed rows with the longer name and with only its end. The feed
        // can have a space for the separator ("Mister Andor").
        let feed = |long: &str, short: &str| {
            let (long, short) = (low(long), low(short));
            kills.iter().flat_map(|k| [&k.killer_raw, &k.victim_raw]).fold((0usize, 0usize), |(l, s), raw| {
                if low(raw).ends_with(&long) {
                    (l + 1, s)
                } else {
                    (l, s + raw.split_whitespace().last().is_some_and(|w| low(w) == short) as usize)
                }
            })
        };
        let pair = names.iter().flat_map(|a| names.iter().map(move |b| (a, b))).find(|((xn, a), (yn, b))| {
            let (x, y) = (low(xn), low(yn));
            let settled_by_feed = || matches!(feed(xn, yn), (0, 2..) | (2.., 0));
            // Not what's left of an ID ("tt07"), nor two single reads the
            // killfeed doesn't settle.
            y.chars().count() >= 4
                && y.chars().filter(|c| c.is_alphabetic()).count() >= 3
                && x.len() > y.len()
                && x.ends_with(&y)
                && !(a.id && b.id)
                && name_similarity(&x, &y) < 0.72
                && team(a).is_some()
                && team(a) == team(b)
                && !a.at.iter().any(|t| b.at.contains(t))
                && (a.at.len().max(b.at.len()) >= 3 || settled_by_feed())
        });
        let Some(((long, a), (short, b))) = pair else { return out };
        // The one with the ID; else the one the killfeed has, then the board.
        let (fl, fs) = feed(long, short);
        let longer = if a.id != b.id {
            a.id
        } else if fl.abs_diff(fs) >= 2 {
            fl > fs
        } else if fl + fs == 0 {
            // Reading less of a name is easier than reading more of it.
            a.at.len() >= 3 && a.at.len() * 2 >= b.at.len()
        } else {
            a.at.len() + fl > b.at.len() + fs
        };
        let (name, end) = if longer { (long.clone(), short.clone()) } else { (short.clone(), long.clone()) };
        for row in reads.iter_mut().flat_map(|r| &mut r.rows).filter(|r| !r.own) {
            if clean_min(&row.name, 2).is_some_and(|n| n == end) {
                row.name = name.clone();
            }
        }
        out.push((name, end));
    }
}

/// The final value of a number that only goes up, out of every read of it in
/// order: the last of the most reads that fit together. A single wrong one
/// (another panel's "20,000", a lost digit) doesn't fit the rest. When two
/// readings are as good, points take the higher (a digit gets lost sooner than
/// added), counts the later.
fn settled(seen: &[(i64, f32)], counting: bool) -> Option<i64> {
    let mut best: Vec<f32> = Vec::with_capacity(seen.len());
    for (i, (v, w)) in seen.iter().enumerate() {
        let before = (0..i).filter(|&j| seen[j].0 <= *v).map(|j| best[j]).fold(0.0f32, f32::max);
        best.push(before + w);
    }
    let i = (0..seen.len()).max_by(|&a, &b| best[a].total_cmp(&best[b]).then_with(|| if counting { a.cmp(&b) } else { seen[a].0.cmp(&seen[b].0) }))?;
    // One less on the last board: the board's last word on a count.
    let last = seen[seen.len() - 1];
    Some(if counting && last.0 + 1 == seen[i].0 && last.1 >= seen[i].1 { last.0 } else { seen[i].0 })
}

/// Rebuild `m.lobby` and the resolved fields of kills/events from raw reads.
pub fn rebuild(m: &mut Match, player_name: &str) {
    rebuild_with(m, player_name, &crate::taught::current())
}

pub(crate) fn rebuild_with(m: &mut Match, player_name: &str, taught: &crate::taught::Taught) {
    for k in m.kills.iter_mut() {
        k.killer_raw = unspill(&k.killer_raw, player_name);
        k.victim_raw = unspill(&k.victim_raw, player_name);
    }
    let red = plays_red(m);
    // Red hues sit with pink. Against red there are only two teams, so any
    // other colour is text from somewhere else ("Mode", "Cash"): nobody's.
    let slot_of = |rgb: [u8; 3]| slot_for(rgb).filter(|s| !red || matches!(*s, OWN_SLOT | "pink"));
    let mut b = Builder { players: Vec::new(), votes: Vec::new(), variants: Vec::new() };

    // 1. Scoreboard rows define the roster (clean, full names).
    let mut reads = m.roster_reads.clone();
    reads.sort_by_key(|r| r.t_ms);
    let mut build_votes: Vec<(usize, char)> = Vec::new();
    let mut console_votes: Vec<(usize, bool)> = Vec::new();
    let mut id_votes: Vec<(usize, String)> = Vec::new();
    let mut club_votes: Vec<(usize, Option<String>, bool)> = Vec::new();
    // The row reader can take part of a name for a club tag: the first part
    // of "ERIC_THE" (the underscore read as a gap), or a short name that it
    // left with only its "#2128" ("OT*2128" behind "FRODO"). Other reads of
    // the same player (the full-screen read, the killfeed) settle it.
    let whole_names: Vec<String> = reads
        .iter()
        .flat_map(|r| r.rows.iter())
        .filter(|row| row.tag.is_none())
        .map(|row| row.name.clone())
        .chain(m.kills.iter().flat_map(|k| [k.killer_raw.clone(), k.victim_raw.clone()]))
        .collect();
    for r in &mut reads {
        for row in &mut r.rows {
            let Some(tg) = row.tag.clone() else { continue };
            // Only a name with a separator where the reader cut it ("ERIC_THE"):
            // "NYPLS DEE" is a real tag read glued on.
            let joined = fold_confusables(&format!("{}{}", norm_alnum(&tg), norm_alnum(&row.name)));
            let cut_at_separator = |w: &str| {
                let n = norm_alnum(&tg).chars().count();
                let mut seen = 0;
                let mut it = w.chars().peekable();
                while let Some(c) = it.next() {
                    if c.is_alphanumeric() {
                        seen += 1;
                        if seen == n {
                            return it.peek().is_some_and(|c| matches!(c, '_' | '-' | '.'));
                        }
                    }
                }
                false
            };
            if let Some(w) = whole_names.iter().filter(|w| !w.trim().contains(' ')).filter_map(|w| clean(w)).find(|w| fold_confusables(&norm_alnum(w)) == joined && cut_at_separator(w)) {
                // In the board's own spelling, with the name's separator.
                let sep = w.chars().filter(|c| !c.is_alphanumeric()).next().unwrap_or('_');
                row.name = format!("{tg}{sep}{}", row.name);
                row.tag = None;
            } else if discriminator_only(&row.name) && tg.chars().filter(|c| c.is_alphabetic()).count() >= 3 {
                row.name = tg;
                row.tag = None;
            }
        }
    }
    // A row read as only its club tag box ("LRG", the name missed) is the
    // player another read showed behind that tag.
    let mut tag_names: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in reads.iter().flat_map(|r| r.rows.iter()) {
        if let (Some(tg), Some(n)) = (&row.tag, clean(&row.name)) {
            let v = tag_names.entry(tg.clone()).or_default();
            // "BLACKOO" (a name read in parts) and "AGENT_BLACKOO" are one
            // name: keep the longer.
            let (a, bn) = (norm_alnum(&n), n.clone());
            let same = |x: &String| {
                let nx = norm_alnum(x);
                nx == a || (a.len().min(nx.len()) >= 4 && (nx.contains(&a) || a.contains(&nx))) || name_similarity(x, &bn) >= 0.72
            };
            match v.iter().position(same) {
                Some(i) if norm_alnum(&v[i]).len() < a.len() => v[i] = n,
                Some(_) => {}
                None => v.push(n),
            }
        }
    }
    // OCR also clips the box's ends ("KIN" for "4K1NZ"): a short name that is
    // the middle of exactly one tag (1/I and 0/O alike).
    let fold = |s: &str| norm_alnum(s).to_uppercase().replace('1', "I").replace('0', "O");
    let behind_tag = |name: &str| -> Option<String> {
        if let Some(v) = tag_names.get(&norm_alnum(name).to_uppercase()) {
            return (v.len() == 1).then(|| v[0].clone());
        }
        let n = fold(name);
        if !(3..=5).contains(&n.len()) {
            return None;
        }
        let hits: Vec<&Vec<String>> = tag_names.iter().filter(|(t, _)| t.len() >= n.len() && t.len() - n.len() <= 2 && fold(t).contains(&n)).map(|(_, v)| v).collect();
        (!hits.is_empty() && hits[0].len() == 1 && hits.iter().all(|h| *h == hits[0])).then(|| hits[0][0].clone())
    };
    for r in &mut reads {
        for row in &mut r.rows {
            // A row read as only its club tag box, brackets and all ("(CFIJ$]"
            // for [CFIJ] Xxxdemon170xxX, Galaxy ranked 2026-12-02): the name
            // wasn't read. It's the player behind that tag if another read
            // shows one, else nobody (never a player called CFIJ).
            if row.tag.is_none() {
                if let Some(tg) = tag_box_only(&row.name) {
                    row.name = behind_tag(&tg).unwrap_or_default();
                    row.tag = Some(tg);
                    continue;
                }
            }
            if row.tag.is_none() {
                if let Some(n) = behind_tag(&row.name) {
                    row.tag = Some(norm_alnum(&row.name).to_uppercase());
                    row.name = n;
                }
            }
        }
    }
    // The tag box read together with the name ("(FIFISJ]JLESSE"): every
    // comparison below is with the name alone.
    for row in reads.iter_mut().flat_map(|r| r.rows.iter_mut()).filter(|r| !r.own) {
        if let Some(i) = row.name.rfind([']', '}']) {
            let rest = row.name[i + 1..].trim().to_string();
            if rest.chars().filter(|c| c.is_alphanumeric()).count() >= 3 {
                let tag = norm_alnum(&row.name[..i]).to_uppercase();
                if row.tag.is_none() && (2..=5).contains(&tag.chars().count()) {
                    row.tag = Some(tag);
                }
                row.name = rest;
            }
        }
    }
    if red {
        for r in &mut reads {
            r.rows.retain(|row| row.own || !board_text(&row.name));
        }
    }
    let by_id = names_by_id(&mut reads);
    let ends = join_name_ends(&mut reads, &m.kills, &slot_of);
    // Your own row is always you, however its name reads ("28,039.1_EL-CASCADE-RO").
    let me_idx = if player_name.trim().is_empty() { None } else { b.add(player_name, Some(OWN_SLOT), 5.0, true, m.started_ms, true) };
    let mut points: BTreeMap<(usize, &'static str), Vec<(i64, i64, f32)>> = BTreeMap::new();
    // Rows with a count no match can have (333 deaths), and those with an ID.
    let mut slipped: Vec<(usize, i64)> = Vec::new();
    let mut id_reads: Vec<(usize, i64)> = Vec::new();
    for r in &reads {
        // The post-match summary (the board greyed out) has no revives
        // column, so its deaths are read as revives. It's the final word on
        // the rest, except objective, which it counts differently.
        let greyed = r.rows.iter().filter(|x| !x.own && x.rgb.is_some()).fold((0, 0), |(d, n), x| {
            (d + x.rgb.is_some_and(|c| c.iter().copied().max().unwrap_or(0) < 125) as usize, n + 1)
        });
        let summary = m.ended_ms.is_some_and(|e| r.t_ms > e) && greyed.1 > 0 && greyed.0 * 2 > greyed.1;
        // Two rows on one scoreboard are two people (SkilledLuck and Skilley).
        // (A read can hold the same row twice, from the full-screen read and
        // the row-by-row read: only rows of one reader are different people.)
        let mut on_board: Vec<(usize, bool)> = Vec::new();
        for row in &r.rows {
            // A dim row (the post-match summary greys the board; buttons and
            // banners can read as rows) still updates stats, but doesn't add
            // anyone or vote for a team.
            let dim = !row.own && row.rgb.is_some_and(|c| c.iter().copied().max().unwrap_or(0) < 125);
            let slot = if row.own { Some(OWN_SLOT) } else if dim { None } else { row.rgb.and_then(slot_of) };
            let found = match me_idx.filter(|_| row.own) {
                Some(i) => {
                    let p = &mut b.players[i];
                    p.first_seen_ms = p.first_seen_ms.min(r.t_ms);
                    p.last_seen_ms = p.last_seen_ms.max(r.t_ms);
                    Some(i)
                }
                // Every board row has its team's colour (yours is white): text
                // off another screen ("YIKES", "SPACE NEXT SCOREBOARD") has none
                // and adds nobody.
                None => {
                    let mut others: Vec<usize> = on_board.iter().filter(|(_, c)| *c == row.cells).map(|(i, _)| *i).collect();
                    // Nor anyone who has another ID, unless the name is the
                    // same: then a digit was misread.
                    if let Some(id) = &row.id {
                        let has = |i: usize| id_votes.iter().any(|w| w.0 == i && w.1 == *id);
                        others.extend(id_votes.iter().map(|v| v.0).filter(|&i| !has(i) && !b.players[i].aliases.contains(&row.name)));
                    }
                    b.add_except(&row.name, slot, 3.0, true, r.t_ms, !dim && (row.own || if red { slot.is_some() } else { row.rgb.is_some() }), &others)
                }
            };
            if let Some(i) = found {
                on_board.push((i, row.cells));
                // Read cell by cell, the numbers are already in their columns.
                let summary = summary && !row.cells;
                // Read together with the ID, the row was found for sure.
                let weight = if row.id.is_some() { 3.0 } else { 1.0 };
                if row.id.is_none() && ["elims", "assists", "deaths", "revives"].iter().any(|f| row.stats.get(f).is_some_and(|v| v > 99)) {
                    slipped.push((i, r.t_ms));
                }
                for f in ["elims", "assists", "deaths", "revives", "combat", "support", "objective"] {
                    let read = match (summary, f) {
                        (true, "deaths") => row.stats.get("revives"),
                        (true, "revives") => None,
                        _ => row.stats.get(f),
                    };
                    if let Some(v) = read {
                        // Two numbers read as one ("11 10" as 1110).
                        let counting = matches!(f, "elims" | "assists" | "deaths" | "revives");
                        let seen = points.entry((i, f)).or_default();
                        if (counting && v > 99) || (summary && f == "objective" && !seen.is_empty()) {
                            continue;
                        }
                        seen.push((r.t_ms, v, weight));
                    }
                }
                if let Some(c) = row.build {
                    build_votes.push((i, c));
                }
                if let Some(cons) = row.console {
                    console_votes.push((i, cons));
                }
                if let Some(id) = &row.id {
                    id_votes.push((i, id.clone()));
                    id_reads.push((i, r.t_ms));
                }
                if row.id.is_some() || row.tag.is_some() {
                    club_votes.push((i, row.tag.clone(), row.id.is_some()));
                }
                if let Some(tg) = &row.tag {
                    if !b.players[i].tags.contains(tg) {
                        b.players[i].tags.push(tg.clone());
                    }
                }
                if row.own {
                    b.players[i].is_player = true;
                }
            }
        }
    }
    for ((i, f), seen) in &points {
        // The same picture read twice: the reading that had the ID counts, and
        // what it missed only from one that kept its columns.
        let same = |a: i64, b: i64| (a - b).abs() <= 100;
        let sure = |t: i64| seen.iter().any(|x| x.2 > 1.0 && same(x.0, t));
        let bad = |t: i64| id_reads.iter().any(|x| x.0 == *i && same(x.1, t)) && slipped.iter().any(|x| x.0 == *i && x.1 == t);
        let seen: Vec<(i64, f32)> = seen.iter().filter(|(t, _, w)| *w > 1.0 || !(sure(*t) || bad(*t))).map(|(_, v, w)| (*v, *w)).collect();
        let stats = b.players[*i].stats.get_or_insert_with(ScoreRow::default);
        if let Some(v) = settled(&seen, matches!(*f, "elims" | "assists" | "deaths" | "revives")) {
            stats.set(f, v);
        }
    }
    for i in 0..b.players.len() {
        let best = ['L', 'M', 'H'].into_iter().map(|c| (build_votes.iter().filter(|v| v.0 == i && v.1 == c).count(), c)).max();
        b.players[i].build = best.filter(|(n, _)| *n > 0).map(|(_, c)| c);
        let c_true = console_votes.iter().filter(|v| v.0 == i && v.1).count();
        let c_false = console_votes.iter().filter(|v| v.0 == i && !v.1).count();
        b.players[i].console = if c_true > 0 && c_true >= c_false { Some(true) } else if c_false > 0 { Some(false) } else { None };
        b.players[i].id = most(id_votes.iter().filter(|v| v.0 == i).map(|v| v.1.clone())).map(|v| v.0);
        if let Some(names) = b.players[i].id.as_ref().and_then(|id| by_id.get(id)) {
            let known = &mut b.players[i].aliases;
            names.iter().for_each(|n| if !known.contains(n) { known.push(n.clone()) });
        }
        for (name, end) in &ends {
            let known = &mut b.players[i].aliases;
            if known.contains(name) && !known.contains(end) {
                known.push(end.clone());
            }
        }
        // Read with the id, the tag is right; from OCR alone it takes two alike.
        let sure = most(club_votes.iter().filter(|v| v.0 == i && v.2).map(|v| v.1.clone()));
        b.players[i].club = match sure {
            Some((club, _)) => club,
            None => most(club_votes.iter().filter(|v| v.0 == i).filter_map(|v| v.1.clone())).filter(|v| v.1 >= 2).map(|v| v.0),
        };
    }
    // 2. The player always exists, on the own team.
    if !player_name.trim().is_empty() {
        if let Some(i) = b.add(player_name, Some(OWN_SLOT), 5.0, true, m.started_ms, true) {
            b.players[i].is_player = true;
        }
    }
    // Team labels from the scoreboard: killfeed rows naming two teams are
    // team-wipe announcements, not kills.
    let team_labels: Vec<(String, Option<&'static str>)> = reads
        .iter()
        .flat_map(|r| r.teams.iter())
        .filter_map(|t| t.name.clone().map(|n| (n, t.rgb.and_then(slot_of))))
        // Every team is "The ...": a label that isn't (a player's name read
        // beside the board, "Sahsol") would turn their rows into wipes.
        .filter(|(n, _)| {
            let u = n.trim().to_uppercase();
            u.starts_with("THE ") || u.starts_with("TE ")
        })
        .collect();
    let is_team_name = |s: &str| -> Option<Option<&'static str>> {
        let u = s.to_uppercase();
        // The killfeed's team rows drop "The" and clip words ("Hi Notes").
        let bare = |n: &str| {
            let t = n.trim();
            t.get(..4).filter(|p| p.eq_ignore_ascii_case("THE ")).map(|_| t[4..].to_string()).unwrap_or_else(|| t.to_string())
        };
        // The most alike of them: two teams' names can be close ("The
        // Powerhouses", "The Overdogs").
        let letters = s.chars().filter(|c| c.is_alphabetic()).count();
        let like = |n: &str| {
            let (whole, short) = (name_similarity(n, s), name_similarity(&bare(n), s));
            let short = if letters >= 5 && short >= 0.75 { short } else { 0.0 };
            if whole >= 0.6 { whole.max(short) } else { short }
        };
        let best = team_labels.iter().map(|(n, slot)| (like(n), *slot)).filter(|(l, _)| *l > 0.0).max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.is_some().cmp(&b.1.is_some())));
        if let Some((_, slot)) = best {
            return Some(slot);
        }
        if u.starts_with("THE ") || u.starts_with("TE ") || u.starts_with("HE ") {
            return Some(None);
        }
        None
    };
    // Raw reads are never modified or removed here: only derived flags, so
    // every rebuild sees the same evidence.
    let mut team_wipes: Vec<(i64, Option<String>, Option<String>)> = Vec::new();
    for k in &mut m.kills {
        k.team_wipe = false;
        k.duplicate = false;
        if let (Some(ks), Some(vs)) = (is_team_name(&k.killer_raw), is_team_name(&k.victim_raw)) {
            let by = ks.map(String::from).or_else(|| k.killer_rgb.and_then(slot_of).map(String::from));
            let team = vs.map(String::from).or_else(|| k.victim_rgb.and_then(slot_of).map(String::from));
            team_wipes.push((k.t_ms, team, by));
            k.team_wipe = true;
        }
    }

    // 3. Killfeed names (lower confidence): attach to known players or add.
    let mut kills: Vec<KillRec> = m.kills.iter().filter(|k| !k.team_wipe).cloned().collect();
    kills.sort_by_key(|k| k.t_ms);
    // A killfeed name that is only a club tag ("LRG" for "[LRG] Agent_Black00")
    // is the one player the scoreboard showed with that tag.
    let tag_owner = |b: &Builder, raw: &str| -> Option<usize> {
        let n = norm_alnum(raw).to_uppercase();
        if n.len() < 3 {
            return None;
        }
        // The brackets read as I or L ("IFFOLKI").
        let inner = n.strip_prefix(['I', 'L']).and_then(|s| s.strip_suffix(['I', 'L'])).filter(|s| s.len() >= 3);
        let owners: Vec<usize> = (0..b.players.len()).filter(|&i| b.players[i].tags.iter().any(|t| *t == n || Some(t.as_str()) == inner)).collect();
        (owners.len() == 1).then(|| owners[0])
    };
    for k in &kills {
        let ks = k.killer_rgb.and_then(slot_of);
        let vs = k.victim_rgb.and_then(slot_of);
        for (raw, slot) in [(&k.killer_raw, ks), (&k.victim_raw, vs)] {
            if let Some(i) = tag_owner(&b, raw) {
                if !b.players[i].aliases.contains(raw) {
                    b.players[i].aliases.push(raw.clone());
                }
                continue;
            }
            b.add(raw, slot, 1.0, false, k.t_ms, true);
        }
    }
    // 4. Chat names only attach to people we know.
    for c in &m.chat {
        b.add(&c.name_raw, None, 0.5, false, c.t_ms, true);
    }

    // Display names and teams.
    for i in 0..b.players.len() {
        let vars = &b.variants[i];
        // A board spelling the killfeed agrees with beats one with a club
        // tag glued on ("LAKIIFIERCEHAT" read as "ÜOFLERCEHAT").
        // Its end alone may be the name, after a tag the board glued on.
        let tail = |k: &str, sb: &str| {
            let n = k.chars().count();
            let c = sb.chars().count();
            n >= 5 && c > n && name_similarity(k, &sb.chars().skip(c - n).collect::<String>()) >= 0.85
        };
        let backed = |sb: &str| vars.iter().any(|(k, v)| !v.1 && k.chars().count() >= 4 && (name_similarity(k, sb) >= 0.85 || tail(k, sb)));
        let best_sb = vars
            .iter()
            .filter(|(_, v)| v.1)
            // Names have no spaces: one with a space ran into something
            // ("SWEATYUNDIES El-C").
            // Then fewer scraps ("S_T_AL_WART" against "STALWARTFASHION").
            .max_by(|a, b| {
                let scraps = |k: &str| k.split(|c: char| c == '_' || c == ' ').filter(|p| p.chars().count() <= 2).count();
                (!a.0.trim().contains(' '), backed(a.0), a.1.0, std::cmp::Reverse(scraps(a.0))).partial_cmp(&(!b.0.trim().contains(' '), backed(b.0), b.1.0, std::cmp::Reverse(scraps(b.0)))).unwrap()
            })
            .map(|(k, _)| k.clone());
        let best_any = vars.iter().max_by(|a, b| a.1.0.partial_cmp(&b.1.0).unwrap()).map(|(k, _)| k.clone());
        let mut display = best_sb.clone().or(best_any).unwrap_or_else(|| b.players[i].name.clone());
        // Prefer the killfeed's mixed-case spelling when it matches exactly.
        if let Some(sb) = &best_sb {
            if let Some((k, _)) = vars
                .iter()
                // Names have no spaces: a killfeed read with one is two names
                // run together ("EATFRONT FizzySta").
                .filter(|(k, _)| !k.trim().contains(' ') || sb.contains(' '))
                // Only characters a name can have ("PostEgoDeath•e" is a
                // misread), and a plain spelling beats one with an accent
                // OCR put in ("UnscentédCandle" against "UnscentedCandle").
                .filter(|(k, _)| k.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ')))
                // The end of the name alone only from a spelling read twice
                // or a long one: one read of "anine" doesn't rename LIL_KANINE.
                .filter(|(k, v)| !v.1 && k.chars().any(|c| c.is_lowercase()) && ((k.chars().count() + 1 >= sb.chars().count() && name_similarity(k, sb) >= 0.85) || ((v.0 >= 2.0 || norm_alnum(k).len() >= 6) && tail(k, sb))))
                // A spelling of the whole name beats one of its end
                // ("anine" for LIL_KANINE).
                // Then the spelling closest to the board's (the killfeed is
                // read two ways and misspells more than the board does), then
                // the most read.
                .max_by(|a, b| {
                    let whole = |k: &str| k.chars().count() + 1 >= sb.chars().count() && name_similarity(k, sb) >= 0.85;
                    // In tiers: a misspelling ("Charlie_Squrt") against the
                    // board's own spelling, not a hair's difference.
                    let close = |k: &str| match name_similarity(k, sb) {
                        x if x >= 0.965 => 2,
                        x if x >= 0.9 => 1,
                        _ => 0,
                    };
                    (a.0.is_ascii(), whole(a.0), close(a.0)).cmp(&(b.0.is_ascii(), whole(b.0), close(b.0))).then(a.1.0.partial_cmp(&b.1.0).unwrap())
                })
            {
                display = settle_i_l(k, vars.iter().filter(|(_, v)| v.1).map(|(sb, v)| (sb.as_str(), v.0)));
                display = longer_ending(&display, vars.iter().filter(|(_, v)| !v.1).map(|(k, v)| (k.as_str(), v.0)));
            }
        }
        // Also when the board's spelling stands alone ("COL" from older reads
        // that cut COLT45's "T45" off as a tag; the killfeed has Colt45).
        if display.chars().all(|c| !c.is_lowercase()) {
            display = longer_ending(&display, vars.iter().filter(|(_, v)| !v.1).map(|(k, v)| (k.as_str(), v.0)));
        }
        if b.players[i].is_player && !player_name.trim().is_empty() {
            display = clean(player_name).unwrap_or(display);
        }
        b.players[i].name = display;
        let team = b.votes[i].iter().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|(k, _)| k.clone());
        b.players[i].team = if b.players[i].is_player { Some(OWN_SLOT.into()) } else { team };
    }
    // Merge killfeed-only ghosts into confirmed players when they're close
    // (e.g. a truncated "Luck" next to "Lucky_7").
    let confirmed_any = b.players.iter().any(|p| p.confirmed && !p.is_player);
    if confirmed_any {
        let mut keep = vec![true; b.players.len()];
        for i in 0..b.players.len() {
            if b.players[i].confirmed {
                continue;
            }
            let ki = norm_alnum(&b.players[i].name);
            let target = (0..b.players.len()).filter(|&j| j != i && b.players[j].confirmed).find(|&j| {
                let kj = norm_alnum(&b.players[j].name);
                (ki.len() >= 4 && (kj.starts_with(&ki) || kj.ends_with(&ki))) || name_similarity(&b.players[i].name, &b.players[j].name) >= 0.5
            });
            if let Some(j) = target {
                let aliases = b.players[i].aliases.clone();
                let (fs, ls) = (b.players[i].first_seen_ms, b.players[i].last_seen_ms);
                let pj = &mut b.players[j];
                pj.aliases.extend(aliases);
                pj.first_seen_ms = pj.first_seen_ms.min(fs);
                pj.last_seen_ms = pj.last_seen_ms.max(ls);
                keep[i] = false;
            }
        }
        let mut it = keep.iter();
        b.players.retain(|_| *it.next().unwrap());
    }
    let mut players = b.players;

    // Everyone found so far: name, team, and how surely they're on it (a
    // board showed them, or the killfeed rows naming them in its colour).
    let found: Vec<(String, Option<String>, usize)> = players
        .iter()
        .map(|p| {
            let named = |raw: &str, rgb: Option<[u8; 3]>| rgb.and_then(slot_of) == p.team.as_deref() && name_similarity(&p.name, raw) >= 0.8;
            let rows = m.kills.iter().filter(|k| named(&k.killer_raw, k.killer_rgb) || named(&k.victim_raw, k.victim_rgb)).count();
            (p.name.clone(), p.team.clone(), if p.confirmed || p.is_player { usize::MAX } else { rows })
        })
        .collect();
    // Club tags: from the board, and glued in front of a known name in the
    // killfeed.
    let mut worn: std::collections::BTreeSet<String> = reads.iter().flat_map(|r| r.rows.iter()).filter_map(|r| r.tag.clone()).collect();
    // Two names run together look the same ("bdo Shadow"): a tag is short,
    // and no known player's name or a piece of one.
    let known = |f: &&(String, Option<String>, usize)| f.2 >= REGULAR_ROWS;
    for raw in m.kills.iter().flat_map(|k| [&k.killer_raw, &k.victim_raw]).chain(m.chat.iter().map(|c| &c.name_raw)) {
        let ws: Vec<&str> = raw.split_whitespace().collect();
        let [tag, name] = ws[..] else { continue };
        if (3..=7).contains(&norm_alnum(tag).chars().count())
            && found.iter().filter(known).any(|f| name_similarity(&f.0, name) >= 0.85)
            && !found.iter().filter(known).any(|f| name_similarity(&f.0, tag) >= 0.72 || piece_of(tag, &f.0))
        {
            worn.insert(norm_alnum(tag).to_uppercase());
        }
    }
    let is_tag = |w: &str| {
        let n = norm_alnum(w).to_uppercase().chars().count();
        worn.iter().any(|t| t.chars().count() >= 3 && t.chars().count().abs_diff(n) <= 1 && name_similarity(t, w) >= 0.75)
    };
    // A scrap of a teammate's name or tag, however often it was read.
    let scrap = |p: &LobbyPlayer| {
        let of_mate = |w: &str| found.iter().any(|f| f.1 == p.team && f.0 != p.name && f.2 >= REGULAR_ROWS && piece_of(w, &f.0));
        let mut ws = p.name.split_whitespace().peekable();
        ws.peek().is_some() && ws.all(|w| is_tag(w) || of_mate(w) || worn.iter().any(|t| piece_of(w, t)))
    };
    // How often the killfeed named someone, a row read over and over once.
    let regular = |p: &LobbyPlayer| -> bool {
        // Names have no spaces: with one it's text off the screen.
        let length = norm_alnum(&p.name).chars().count();
        if length < 3 || p.name.trim().contains(' ') || is_team_name(&p.name).is_some() || time_text(&p.name) || scrap(p) {
            return false;
        }
        // Named in two colours (one misread): they're on the surer team.
        let sure = found.iter().find(|f| f.0 == p.name && f.1 == p.team).map_or(0, |f| f.2);
        if found.iter().any(|f| f.1 != p.team && f.1.is_some() && name_similarity(&f.0, &p.name) >= 0.72 && (f.2, &p.team) > (sure, &f.1)) {
            return false;
        }
        let mut at: Vec<i64> = m
            .kills
            .iter()
            .filter(|k| !k.team_wipe && !time_text(&k.killer_raw) && !time_text(&k.victim_raw) && [&k.killer_raw, &k.victim_raw].iter().any(|s| name_similarity(&p.name, s) >= 0.8))
            .map(|k| k.t_ms)
            .collect();
        at.sort();
        at.dedup_by(|b, a| *b - *a <= REVIVE_ROW_MS);
        // The chat naming them as they left is a second source.
        let chat = m.chat.iter().any(|c| name_similarity(&p.name, &c.name_raw) >= 0.8);
        // Three letters are easily a scrap: those need twice the rows.
        if length == 3 { at.len() >= 2 * REGULAR_ROWS } else { at.len() >= REGULAR_ROWS || (chat && !at.is_empty()) }
    };
    // A club tag read as the name on every board: a short name the killfeed
    // never has, though its row shows eliminations, on a team where the
    // killfeed keeps naming one person no board has. They're one player.
    {
        let in_feed = |p: &LobbyPlayer| m.kills.iter().any(|k| [&k.killer_raw, &k.victim_raw].iter().any(|s| p.aliases.iter().any(|a| name_similarity(a, s) >= 0.72)));
        let slots: std::collections::BTreeSet<String> = players.iter().filter_map(|p| p.team.clone()).collect();
        for slot in slots {
            let on = |p: &LobbyPlayer| p.team.as_deref() == Some(slot.as_str()) && !p.is_player;
            let tags: Vec<usize> = (0..players.len())
                .filter(|&i| {
                    let p = &players[i];
                    let n = norm_alnum(&p.name).chars().count();
                    on(p) && p.confirmed && (3..=5).contains(&n) && p.stats.as_ref().is_some_and(|s| s.elims.unwrap_or(0) >= 2) && !in_feed(p)
                })
                .collect();
            let unseen: Vec<usize> = (0..players.len()).filter(|&i| on(&players[i]) && !players[i].confirmed && regular(&players[i])).collect();
            if let (&[t], &[u]) = (&tags[..], &unseen[..]) {
                let ghost = players[u].clone();
                let p = &mut players[t];
                p.tags.push(norm_alnum(&p.name).to_uppercase());
                p.name = ghost.name;
                p.aliases.extend(ghost.aliases);
                p.first_seen_ms = p.first_seen_ms.min(ghost.first_seen_ms);
                p.last_seen_ms = p.last_seen_ms.max(ghost.last_seen_ms);
                players.remove(u);
            }
        }
    }

    // Every team has the same size. When OCR splits one player into several
    // names, a team shows too many: keep the names seen in the most scoreboard
    // reads and fold the rest into their closest match. More reads -> more
    // reliable roster.
    let present_in = |p: &LobbyPlayer| reads.iter().filter(|r| r.rows.iter().any(|row| p.aliases.iter().any(|a| name_similarity(a, &row.name) >= 0.72))).count();
    let expected_size = {
        let mut per_slot: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for r in &reads {
            let mut c: BTreeMap<String, usize> = BTreeMap::new();
            for row in &r.rows {
                let s = if row.own { Some(OWN_SLOT) } else { row.rgb.and_then(slot_of) };
                if let Some(s) = s {
                    *c.entry(s.to_string()).or_default() += 1;
                }
            }
            for (k, v) in c {
                per_slot.entry(k).or_default().push(v);
            }
        }
        per_slot
            .values_mut()
            .map(|v| {
                v.sort();
                // Boards of two big teams often miss rows and never have too
                // many: the second fullest read is the size.
                if red { v[v.len().saturating_sub(2)] } else { v[v.len() / 2] }
            })
            .max()
            .unwrap_or(0)
    };
    if expected_size >= 2 {
        let slots: Vec<String> = players.iter().filter_map(|p| p.team.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        for slot in slots {
            let mut members: Vec<(usize, usize)> = players
                .iter()
                .enumerate()
                .filter(|(_, p)| p.team.as_deref() == Some(slot.as_str()) && (p.confirmed || p.is_player))
                .map(|(i, p)| (i, if p.is_player { usize::MAX } else { present_in(p) + p.id.is_some() as usize * reads.len() }))
                .collect();
            if members.len() <= expected_size {
                continue;
            }
            members.sort_by(|a, b| b.1.cmp(&a.1));
            // Quick Cash has leavers and backfillers, so a team can really
            // have had more players than fit at once. An OCR split of one
            // player never shows on the same scoreboard as that player, and
            // looks like their name; a substitute fails one or the other.
            let rows_in = |p: &LobbyPlayer, r: &RosterRead, cells: bool| -> Vec<usize> {
                r.rows.iter().enumerate().filter(|(_, row)| row.cells == cells && p.aliases.iter().any(|a| name_similarity(a, &row.name) >= 0.72)).map(|(i, _)| i).collect()
            };
            // Two rows, one each: a single row that both names fit is one player.
            let together = |a: &LobbyPlayer, b: &LobbyPlayer| {
                reads.iter().any(|r| {
                    [false, true].into_iter().any(|c| {
                        let (ra, rb) = (rows_in(a, r, c), rows_in(b, r, c));
                        ra.iter().any(|i| rb.iter().any(|j| i != j))
                    })
                })
            };
            let feed_rows = |p: &LobbyPlayer| {
                m.kills
                    .iter()
                    .filter(|k| [&k.killer_raw, &k.victim_raw].iter().any(|s| p.aliases.iter().any(|a| name_similarity(a, s) >= 0.85)))
                    .count()
            };
            // One player's row read under two names a few seconds apart shows
            // the same E/A/D/R ("BREEN", a club tag read as the name, and
            // SQUIRTNEY_SPEARS): the same person, however unlike the names.
            let rows_of = |p: &LobbyPlayer| -> Vec<(i64, [i64; 4])> {
                reads
                    .iter()
                    .flat_map(|r| r.rows.iter().map(move |row| (r.t_ms, row)))
                    .filter(|(_, row)| p.aliases.iter().any(|a| name_similarity(a, &row.name) >= 0.72))
                    .filter_map(|(t, row)| Some((t, [row.stats.get("elims")?, row.stats.get("assists")?, row.stats.get("deaths")?, row.stats.get("revives")?])))
                    .filter(|(_, v)| v.iter().sum::<i64>() >= 3)
                    .collect()
            };
            let same_stats = |a: &LobbyPlayer, b: &LobbyPlayer| {
                let rb = rows_of(b);
                rows_of(a).iter().any(|(ta, va)| rb.iter().any(|(tb, vb)| (ta - tb).abs() <= 10_000 && va == vb))
            };
            let same_id = |x: &LobbyPlayer, k: &LobbyPlayer| x.id.is_some() && x.id == k.id;
            // The start or end of the name alone ("ATLAS" of SKILLEDATLAS, "BI"
            // of BIGHOLE), never on a board next to the whole of it. Two
            // letters only when the row's numbers weren't read either.
            let piece = |x: &LobbyPlayer, k: &LobbyPlayer| {
                let (n, whole) = (norm_alnum(&x.name).to_lowercase(), norm_alnum(&k.name).to_lowercase());
                let least = if x.stats.is_some() { 3 } else { 2 };
                n.chars().count() >= least && n != whole && (whole.starts_with(&n) || whole.ends_with(&n))
            };
            let mut kept: Vec<usize> = members[..expected_size].iter().map(|m| m.0).collect();
            let extra: Vec<(usize, usize)> = members[expected_size..].to_vec();
            for &(x, seen) in &extra {
                let target = kept
                    .iter()
                    .copied()
                    .filter(|&k| !players[k].is_player)
                    .filter(|&k| !together(&players[x], &players[k]))
                    .filter(|&k| players[x].id.is_none() || players[k].id.is_none() || players[x].id == players[k].id)
                    // A club tag read glued on in front, with a space ("NYPLS
                    // DEE" for DEE): its last word is the name.
                    .map(|k| {
                        let last_word = players[x].aliases.iter().any(|al| al.split_whitespace().count() >= 2 && al.split_whitespace().last().is_some_and(|w| norm_alnum(w) == norm_alnum(&players[k].name)));
                        (k, if last_word || same_id(&players[x], &players[k]) || piece(&players[x], &players[k]) || same_stats(&players[x], &players[k]) { 1.0 } else { players[x].aliases.iter().map(|al| name_similarity(al, &players[k].name)).fold(0.0f32, f32::max) })
                    })
                    .filter(|(_, sim)| *sim >= 0.45)
                    .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
                    .map(|(k, _)| k);
                match target {
                    Some(t) => {
                        let from = players[x].clone();
                        let to = &mut players[t];
                        to.aliases.extend(from.aliases);
                        if to.id.is_none() {
                            (to.id, to.club) = (from.id, from.club.or(to.club.take()));
                        }
                    }
                    // A teammate's club tag read as a name ("BREEN"): the
                    // same word sits in front of another of the team's names
                    // ("30,5N BREEV SQUIRTNEY_SPEARS"). Nobody.
                    None if reads.iter().flat_map(|r| r.rows.iter()).any(|row| {
                        let ws: Vec<&str> = row.name.split_whitespace().collect();
                        ws.len() >= 2
                            && ws[..ws.len() - 1].iter().any(|w| norm_alnum(w).len() >= 3 && name_similarity(w, &players[x].name) >= 0.8)
                            && kept.iter().any(|&k| std::iter::once(&players[k].name).chain(players[k].aliases.iter()).any(|a| name_similarity(a, ws[ws.len() - 1]) >= 0.85))
                    }) => {}
                    // A different person: a leaver or backfiller (seen on 2+
                    // scoreboards, or on one and in killfeed rows: a late
                    // backfiller may only make one board read).
                    None if seen >= 2 || players[x].id.is_some() || (seen >= 1 && feed_rows(&players[x]) >= 2) => {
                        kept.push(x);
                        continue;
                    }
                    None => {}
                }
                players[x].team = None;
                players[x].confirmed = false;
                players[x].name.clear();
            }
        }
        players.retain(|p| !p.name.is_empty());
    }
    // Team labels ("The Jet Setters") leaking in from killfeed wipe rows.
    players.retain(|p| p.confirmed || p.is_player || is_team_name(&p.name).is_none());

    // Once the scoreboard shows full teams, killfeed-only names on those teams
    // are misreads (club tags, fragments): drop them from the roster.
    // (The usual team size, not the largest: leavers and backfillers can
    // push one team past it.)
    let team_size = expected_size;
    if team_size >= 2 {
        let full: Vec<String> = {
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            for p in players.iter().filter(|p| p.confirmed) {
                if let Some(t) = &p.team {
                    *counts.entry(t.clone()).or_default() += 1;
                }
            }
            counts.into_iter().filter(|(_, n)| *n >= team_size).map(|(t, _)| t).collect()
        };
        // Unless the killfeed kept naming them: they left before a board was
        // read, or the reader always missed their row.
        players.retain(|p| p.confirmed || p.is_player || p.team.as_ref().is_some_and(|t| !full.contains(t) || regular(p)));
        // A team the board never showed in full (OCR keeps missing one row):
        // its open places go to killfeed names, but a team has `team_size`
        // players. (Of eight, too many places stay open: there only the
        // killfeed's regulars get one.) Fragments of one name are that name ("my_mar" in
        // "Thats_my_man"), and a name read only once is a misread, not a
        // player; its rows are left for the scoreboard to sort out.
        let sightings = |p: &LobbyPlayer| {
            m.kills.iter().filter(|k| [&k.killer_raw, &k.victim_raw].iter().any(|s| p.aliases.iter().any(|a| name_similarity(a, s) >= 0.85))).count()
        };
        let slots: Vec<String> = players.iter().filter_map(|p| p.team.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        let mut drop = vec![false; players.len()];
        for slot in slots {
            let confirmed = players.iter().filter(|p| p.team.as_deref() == Some(slot.as_str()) && (p.confirmed || p.is_player)).count();
            let mut ghosts: Vec<(usize, usize)> = players
                .iter()
                .enumerate()
                .filter(|(_, p)| p.team.as_deref() == Some(slot.as_str()) && !p.confirmed && !p.is_player)
                .map(|(i, p)| (i, sightings(p)))
                .collect();
            if ghosts.is_empty() {
                continue;
            }
            ghosts.sort_by(|a, b| b.1.cmp(&a.1));
            let mut kept: Vec<usize> = Vec::new();
            for &(i, seen) in &ghosts {
                if scrap(&players[i]) {
                    drop[i] = true;
                    continue;
                }
                let low = |s: &str| norm_alnum(s).to_lowercase();
                let gi = low(&players[i].name);
                let part_of = kept.iter().copied().find(|&k| {
                    let gk = low(&players[k].name);
                    gi.chars().count() >= 4 && (gk.contains(&gi) || name_similarity(&players[i].name, &players[k].name) >= 0.6 || !regular(&players[i]) && {
                        // A fragment with one letter misread: most of it
                        // inside the longer name, in order.
                        let mut it = gk.chars();
                        gi.chars().filter(|c| it.any(|h| h == *c)).count() + 1 >= gi.chars().count()
                    })
                });
                if let Some(k) = part_of {
                    let al = players[i].aliases.clone();
                    players[k].aliases.extend(al);
                    drop[i] = true;
                } else if regular(&players[i]) || (!red && seen >= 2 && confirmed + kept.len() < team_size) {
                    kept.push(i);
                } else {
                    drop[i] = true;
                }
            }
        }
        let mut it = drop.iter();
        players.retain(|_| !*it.next().unwrap());
    }

    // A name cut short ("COL", from reads that took COLT45's "T45" for a
    // tag) whose whole spelling both the killfeed and the board read
    // ("Colt45", "COLT45"), once players were folded together.
    for p in players.iter_mut().filter(|p| !p.is_player) {
        let up = p.name.to_uppercase();
        let whole = p
            .aliases
            .iter()
            .filter(|a| {
                let extra = a.chars().count().saturating_sub(p.name.chars().count());
                (1..=3).contains(&extra) && a.chars().any(|c| c.is_lowercase()) && a.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.')) && a.to_uppercase().starts_with(&up) && p.aliases.iter().any(|b| *b == a.to_uppercase())
            })
            .max_by_key(|a| a.chars().count())
            .cloned();
        if let Some(w) = whole {
            p.name = w;
        }
    }

    // The "#1234" left on a name, garbled ("CYÄ5829" for CY#5829, "SNAKEAH1T*O").
    for p in players.iter_mut().filter(|p| !p.is_player) {
        let Some(id) = &p.id else { continue };
        if let Some(n) = without_id(&p.name, id) {
            p.name = n;
        }
    }

    let resolve = |raw: &str, players: &[LobbyPlayer]| -> Option<usize> {
        // Just a club tag: the one player wearing it.
        let as_tag = norm_alnum(raw).to_uppercase();
        if (3..=5).contains(&as_tag.len()) {
            let owners: Vec<usize> = players.iter().enumerate().filter(|(_, p)| p.tags.iter().any(|t| *t == as_tag)).map(|(i, _)| i).collect();
            if owners.len() == 1 {
                return Some(owners[0]);
            }
        }
        let best_for = |c: &str| {
            let mut best: Option<(usize, f32)> = None;
            for (i, p) in players.iter().enumerate() {
                // Someone called that before someone it was once taken for:
                // a name can be a stray alias of another player too.
                for (k, a) in std::iter::once(&p.name).chain(p.aliases.iter()).enumerate() {
                    let s = name_similarity(a, c) + if k == 0 { 0.001 } else { 0.0 };
                    if s >= 0.55 && best.map(|b| s > b.1).unwrap_or(true) {
                        best = Some((i, s));
                    }
                }
            }
            best.map(|b| b.0)
        };
        if let Some(i) = best_for(&clean(raw)?) {
            return Some(i);
        }
        // Junk in front of the name (a club tag or icon misread: "FFOLK
        // El- asca ero"): try it without the leading words.
        let words: Vec<&str> = raw.split_whitespace().collect();
        (1..words.len()).find_map(|k| clean(&words[k..].join(" ")).filter(|c| c.chars().filter(|ch| ch.is_alphanumeric()).count() >= 5).and_then(|c| best_for(&c)))
    };

    // A killfeed name is drawn in its team's colour: only a player on that
    // team can be it ("Stut*y" in pink is Shanky, never orange starkiller).
    // Last resorts, within the team the colour says: a club tag whose
    // brackets read as letters ("IFFOLKI" for [FFOLK]), then a name cut off
    // or half read ("ero", "scader", "caaero" for El-Cascadero) that fits
    // exactly one player.
    let partial = |raw: &str, slot: Option<&str>, players: &[LobbyPlayer]| -> Option<usize> {
        let low = |s: &str| norm_alnum(s).to_lowercase();
        let pool: Vec<usize> = players
            .iter()
            .enumerate()
            .filter(|(_, p)| (p.confirmed || p.is_player) && slot.map_or(true, |s| p.team.as_deref() == Some(s)))
            .map(|(i, _)| i)
            .collect();
        let words: Vec<&str> = raw.split_whitespace().filter(|w| !crate::text::is_distance(w)).collect();
        if let Some(first) = words.first() {
            let u = norm_alnum(first).to_uppercase();
            let inner = u.strip_prefix(['I', 'L', '1']).and_then(|x| x.strip_suffix(['I', 'L', '1'])).unwrap_or(&u).to_string();
            if (3..=5).contains(&inner.len()) {
                let rest = low(&words[1..].join(""));
                let owners: Vec<usize> = pool
                    .iter()
                    .copied()
                    .filter(|&i| players[i].tags.iter().any(|t| *t == inner))
                    .filter(|&i| rest.chars().count() < 3 || low(&players[i].name).contains(&rest))
                    .collect();
                if owners.len() == 1 {
                    return Some(owners[0]);
                }
            }
        }
        let frag = low(&words.join(""));
        let n = frag.chars().count();
        if n < if slot.is_some() { 3 } else { 5 } {
            return None;
        }
        let in_order = |hay: &str| {
            let mut it = hay.chars();
            frag.chars().all(|c| it.any(|h| h == c))
        };
        let hits: Vec<usize> = pool
            .iter()
            .copied()
            .filter(|&i| std::iter::once(&players[i].name).chain(players[i].aliases.iter()).any(|a| {
                let a = low(a);
                a.contains(&frag) || (n >= 5 && in_order(&a))
            }))
            .collect();
        (hits.len() == 1).then(|| hits[0])
    };

    let resolve_coloured = |raw: &str, rgb: Option<[u8; 3]>, players: &[LobbyPlayer], guess: bool| -> Option<usize> {
        let slot = rgb.and_then(slot_of);
        let Some(i) = resolve(raw, players) else { return if guess { partial(raw, slot, players) } else { None } };
        match slot {
            Some(s) if players[i].team.as_deref().is_some_and(|t| t != s) => {
                // Best match within the right team instead, if any is close.
                // A loose likeness ("HILL" for FlightlessNerd, 0.47) names
                // nobody: the scoreboard pass sorts unreadable rows out.
                let c = clean(raw)?;
                players
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.team.as_deref() == Some(s))
                    .map(|(j, p)| {
                        // A cut-off read ("ero", "caaero") is a piece of the
                        // name, or its letters in the name's order.
                        let piece = std::iter::once(&p.name).chain(p.aliases.iter()).any(|a| cut_off_of(&c, a));
                        let sim = std::iter::once(&p.name).chain(p.aliases.iter()).map(|a| name_similarity(a, &c)).fold(0.0f32, f32::max);
                        (j, if piece { sim.max(TEAM_FALLBACK_SIM) } else { sim })
                    })
                    .filter(|(_, sim)| *sim >= TEAM_FALLBACK_SIM)
                    .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
                    .map(|(j, _)| j)
            }
            _ => Some(i),
        }
    };

    // A death known only from a row of a teammate and you is their revive of
    // you, misread (`session::reconcile_with_killfeed`): it can't back up that
    // same row as a team kill.
    let from_revive = |e: &crate::session::Event| e.source == crate::types::Source::Killfeed && !e.user_locked && e.raw_detail.as_deref().or(e.detail.as_deref()).is_some_and(|r| names_teammate(&players, r));
    let my_deaths: Vec<i64> = m.events.iter().filter(|e| e.kind == EventKind::Death && !matches!(e.status, crate::session::EventStatus::Removed | crate::session::EventStatus::Duplicate | crate::session::EventStatus::Misread) && !from_revive(e)).map(|e| e.t_ms).collect();
    // Deaths seen as they happened (not a scoreboard's "somewhere in here").
    let seen_deaths: Vec<i64> = m.events.iter().filter(|e| e.kind == EventKind::Death && matches!(e.status, crate::session::EventStatus::Confirmed | crate::session::EventStatus::Unverified) && !from_revive(e)).map(|e| e.t_ms).collect();
    // Resolve kills.
    for k in m.kills.iter_mut().filter(|k| !k.team_wipe) {
        let selfish = k.killer_raw.trim().is_empty();
        let mut ki = if selfish { None } else { resolve_coloured(&k.killer_raw, k.killer_rgb, &players, true) };
        let mut vi = resolve_coloured(&k.victim_raw, k.victim_rgb, &players, true);
        // A fragment guess may fill in one side, never make both sides the
        // same person ("sca + scader": someone unread picked you up).
        if ki.is_some() && ki == vi {
            let strict_k = if selfish { None } else { resolve_coloured(&k.killer_raw, k.killer_rgb, &players, false) };
            let strict_v = resolve_coloured(&k.victim_raw, k.victim_rgb, &players, false);
            if strict_k != strict_v || strict_k.is_none() {
                (ki, vi) = (strict_k, strict_v.or(vi));
                if ki == vi {
                    ki = None;
                }
            }
        }
        // What you said, then what you said of the same misread elsewhere.
        let yours = |said: &Option<String>, i: Option<usize>, raw: &str, rgb: Option<[u8; 3]>| match said {
            Some(n) => find_player(n, &players),
            None => i.or_else(|| taught.who(raw, rgb.and_then(slot_of), &players)),
        };
        if !selfish {
            ki = yours(&k.killer_user, ki, &k.killer_raw, k.killer_rgb);
        }
        vi = yours(&k.victim_user, vi, &k.victim_raw, k.victim_rgb);
        // A name no player has stays raw; one with characters no name can
        // have ("t�-fEtt") names nobody.
        let spelt = |raw: &str| clean(raw).filter(|n| n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')));
        k.killer = ki.map(|i| players[i].name.clone()).or_else(|| k.killer_user.clone()).or_else(|| spelt(&k.killer_raw));
        k.victim = vi.map(|i| players[i].name.clone()).or_else(|| k.victim_user.clone()).or_else(|| spelt(&k.victim_raw));
        k.killer_team = ki.and_then(|i| players[i].team.clone()).or_else(|| k.killer_rgb.and_then(slot_of).map(String::from));
        k.victim_team = vi.and_then(|i| players[i].team.clone()).or_else(|| k.victim_rgb.and_then(slot_of).map(String::from));
        if let (Some(a), Some(b2)) = (&k.killer_team, &k.victim_team) {
            k.revive = a == b2;
        }
        // Friendly fire: a teammate's gas or explosives can eliminate you,
        // and the row looks just like them reviving you. Galaxy Estates,
        // 2026-12-19: death screen "SYNKAP" at 14:54, "Synkap_04 + you" a
        // second later.
        k.team_kill = k.revive
            && ki.is_some_and(|i| !players[i].is_player)
            && vi.is_some_and(|i| players[i].is_player)
            && seen_deaths.iter().any(|d| (k.t_ms - d).abs() <= TEAM_KILL_MS);
        if k.team_kill {
            k.revive = false;
        }
        k.player_involved = ki.map(|i| players[i].is_player).unwrap_or(false) || vi.map(|i| players[i].is_player).unwrap_or(false);
        k.team_involved = k.killer_team.as_deref() == Some(OWN_SLOT) || k.victim_team.as_deref() == Some(OWN_SLOT);
        // Junk: HUD text read as a killfeed row ("STANDARD ISSUE > SUNNY" on a
        // round intro) names nobody in a known lobby; nobody kills or revives
        // themselves either.
        let lobby_known = players.iter().filter(|p| p.confirmed).count() >= 6;
        if (lobby_known && ki.is_none() && vi.is_none() && !k.team_wipe) || (ki.is_some() && ki == vi) {
            k.duplicate = true;
        }
        // Revives stay within a team. Once its full roster is known, a revive
        // naming someone outside it is a misread (a row half faded in, an
        // icon read as letters) — unless it's you being picked up shortly
        // after a death, where only the reviver's name is unreadable.
        if k.revive && !selfish && (ki.is_none() || vi.is_none()) {
            let roster = players.iter().filter(|p| p.confirmed && p.team.is_some() && p.team == k.killer_team).count();
            let you_down = vi.is_some_and(|i| players[i].is_player) && my_deaths.iter().any(|d| k.t_ms > *d && k.t_ms - d <= 60_000);
            if roster >= 3 && !you_down {
                k.duplicate = true;
            }
        }
        k.self_kill = false;
        k.no_credit = false;
        if selfish {
            k.team_kill = false;
            // Victim only: a self-elimination, coloured as the victim's team.
            k.self_kill = vi.is_some();
            k.duplicate |= vi.is_none();
            k.killer = k.victim.clone();
            k.killer_team = k.victim_team.clone();
            k.revive = false;
            k.team_involved = k.victim_team.as_deref() == Some(OWN_SLOT);
        }
    }
    m.kills.sort_by_key(|k| k.t_ms);
    // Your elim read off a kill feed row that names a teammate, with no row of
    // yours for it: that row is yours, its name half faded in ("ICl" for
    // yours). Read again a moment later it can run into the row below
    // and take a teammate's name from there (2026-12-24).
    {
        use crate::session::EventStatus::{Duplicate, Inferred, Misread, Removed};
        let me = players.iter().find(|p| p.is_player).map(|p| p.name.clone());
        let mine: Vec<(i64, String)> = m
            .events
            .iter()
            .filter(|e| e.kind == EventKind::Elim && matches!(e.source, crate::types::Source::Killfeed | crate::types::Source::Merged) && e.user_who.is_none() && !matches!(e.status, Removed | Duplicate | Misread | Inferred))
            .filter_map(|e| Some((e.t_ms, e.raw_detail.clone().or_else(|| e.detail.clone())?)))
            .collect();
        for (t, read) in mine {
            let victim = resolve(&read, &players).filter(|&i| players[i].team.as_deref() != Some(OWN_SLOT)).map(|i| players[i].name.clone());
            let names = |k: &KillRec| (victim.is_some() && k.victim == victim) || name_similarity(&k.victim_raw, &read) >= 0.72;
            let kill = |k: &KillRec| !k.duplicate && !k.team_wipe && !k.revive && !k.self_kill && names(k);
            if m.kills.iter().any(|k| kill(k) && k.killer == me && (k.t_ms - t).abs() <= REVIVE_ROW_MS) {
                continue;
            }
            // The very read the elim came from: same frame, same name.
            let Some(row) = m.kills.iter().position(|k| k.t_ms == t && kill(k) && k.killer_team.as_deref() == Some(OWN_SLOT) && name_similarity(&k.victim_raw, &read) >= 0.9) else { continue };
            for (i, k) in m.kills.iter_mut().enumerate() {
                if i == row {
                    k.killer = me.clone();
                    k.player_involved = true;
                } else if !k.second && kill(k) && k.killer_team.as_deref() == Some(OWN_SLOT) && (0..=ROW_SETTLES_MS).contains(&(k.t_ms - t)) {
                    k.duplicate = true;
                }
            }
        }
    }
    // One revive row read again with the revived player spelt differently
    // ("like-turtle-por", "e-turtle- or", "like-nude-por"): the same reviver
    // can't pick the same person up twice in a few seconds.
    for i in 0..m.kills.len() {
        let k = &m.kills[i];
        if !k.revive || k.duplicate || k.team_wipe || k.killer.is_none() {
            continue;
        }
        let again = (0..i).any(|j| {
            let o = &m.kills[j];
            o.revive && !o.duplicate && !o.team_wipe && (o.killer == k.killer || loosely_same(o.killer.as_deref().unwrap_or(""), k.killer.as_deref().unwrap_or(""))) && k.t_ms - o.t_ms <= REVIVE_ROW_MS && loosely_same(o.victim.as_deref().unwrap_or(""), k.victim.as_deref().unwrap_or(""))
        });
        if again {
            m.kills[i].duplicate = true;
        }
    }
    // A "self-elimination" another read shows with a killer was just a missed
    // name. Then: revives of someone who eliminated themselves earn no credit.
    for i in 0..m.kills.len() {
        if !m.kills[i].self_kill {
            continue;
        }
        let (t, v) = (m.kills[i].t_ms, m.kills[i].victim.clone());
        let named = m.kills.iter().any(|o| !o.self_kill && !o.revive && !o.duplicate && o.victim == v && (o.t_ms - t).abs() <= 20_000);
        if named {
            m.kills[i].self_kill = false;
            m.kills[i].duplicate = true;
        }
    }
    let mut self_kills: Vec<(i64, Option<String>)> = m.kills.iter().filter(|k| k.self_kill && !k.duplicate).map(|k| (k.t_ms, k.victim.clone())).collect();
    // Your own self-eliminations (death screen names you or a hazard).
    let me = players.iter().find(|p| p.is_player).map(|p| p.name.clone());
    for e in m.events.iter().filter(|e| e.kind == EventKind::Death && !matches!(e.status, crate::session::EventStatus::Removed | crate::session::EventStatus::Duplicate | crate::session::EventStatus::Misread)) {
        let r = e.raw_detail.as_deref().or(e.detail.as_deref()).unwrap_or("");
        let selfish = r.eq_ignore_ascii_case("hazard") || (!player_name.is_empty() && name_similarity(&norm_alnum(r), &norm_alnum(player_name)) >= 0.78);
        if selfish {
            self_kills.push((e.t_ms, me.clone()));
        }
    }
    for k in m.kills.iter_mut().filter(|k| k.revive) {
        k.no_credit = self_kills.iter().any(|(t, v)| *v == k.victim && k.t_ms > *t && k.t_ms - t < 60_000);
    }
    // The same kill read twice with one side unresolvable (a club tag read as
    // the name) a few seconds apart: keep the resolved one.
    let known = |n: &Option<String>| n.as_ref().map(|n| players.iter().any(|p| &p.name == n)).unwrap_or(false);
    for i in 0..m.kills.len() {
        // One side readable: the board pass below decides (it checks the
        // scoreboard before calling a row a re-read).
        if m.kills[i].team_wipe || known(&m.kills[i].killer) || known(&m.kills[i].victim) {
            continue;
        }
        let dup = (0..m.kills.len()).any(|j| {
            j != i
                && !m.kills[j].team_wipe
                && (m.kills[j].t_ms - m.kills[i].t_ms).abs() <= 6_000
                && known(&m.kills[j].killer)
                && known(&m.kills[j].victim)
                && m.kills[j].killer_team == m.kills[i].killer_team
                && m.kills[j].victim_team == m.kills[i].victim_team
                && (m.kills[j].killer == m.kills[i].killer || m.kills[j].victim == m.kills[i].victim)
        });
        m.kills[i].duplicate |= dup;
    }
    // The same entry re-read after it scrolled or the feed redrew: identical
    // killer and victim within a few seconds. Nobody is eliminated (or
    // revived) twice by the same player that fast, so keep the first.
    for i in 0..m.kills.len() {
        if m.kills[i].second || m.kills[i].duplicate || m.kills[i].team_wipe || m.kills[i].killer.is_none() || m.kills[i].victim.is_none() {
            continue;
        }
        let again = (0..i).any(|j| {
            !m.kills[j].duplicate
                && !m.kills[j].team_wipe
                && m.kills[i].t_ms - m.kills[j].t_ms <= 10_000
                && m.kills[j].killer == m.kills[i].killer
                && m.kills[j].victim == m.kills[i].victim
                && m.kills[j].revive == m.kills[i].revive
        });
        m.kills[i].duplicate |= again;
    }
    // A revive row still up while teammates' name markers drift across it
    // ("Cascad'ENE BigHole > SkilledAtlas", "Cascad > BigHole Ski ledAtlas")
    // or its own name half read ("ole"): the names next to the arrow are still
    // the first read's, whoever else it was taken for.
    for i in 0..m.kills.len() {
        let k = &m.kills[i];
        if !k.revive || k.second || k.duplicate || k.team_wipe {
            continue;
        }
        let again = m.kills[..i].iter().enumerate().any(|(j, o)| {
            let (Some(by), Some(who)) = (&o.killer, &o.victim) else { return false };
            o.revive
                && !o.duplicate
                && !o.team_wipe
                && k.t_ms - o.t_ms <= REVIVE_ROW_MS
                && !m.kills[j..i].iter().any(|d| !d.revive && !d.duplicate && !d.team_wipe && d.victim.as_ref() == Some(who))
                && row_ends_with(k, by, who)
        });
        m.kills[i].duplicate |= again;
    }

    // Rows with a side no name fits ("Gcadet.or", "����"), the way a person
    // would sort them out: look at the scoreboard. Between two board reads
    // (the match start counts as all zeros, the summary board as the final
    // read) each player's count shows how many kills, deaths or revives they
    // really had; the readable rows explain some of them.
    //  * A readable row a few seconds away with the same other side is the
    //    same event read again, unless the board shows enough for both (an
    //    instant revive and the same kill again).
    //  * Otherwise, if exactly one player on the colour's team has a count the
    //    readable rows don't explain, the unreadable name was theirs.
    attribute_from_board(m, &players, &reads);
    drop_second_killers(m, &players, &reads);

    // Your "revived" popup for a revive the game doesn't credit (the teammate
    // had eliminated themselves) doesn't count towards your revives.
    for e in m.events.iter_mut().filter(|e| e.kind == EventKind::Revive && !e.user_locked) {
        let uncredited = m.kills.iter().any(|k| {
            k.revive && k.no_credit && !k.duplicate && (k.t_ms - e.t_ms).abs() <= 6_000 && k.killer.as_deref().map(|n| name_similarity(n, player_name) >= 0.78).unwrap_or(false)
        });
        if uncredited {
            e.status = crate::session::EventStatus::Removed;
            e.detail = Some("No credit: they eliminated themselves".into());
        }
    }

    // Resolve the player's own events (victim/killer names) and fill in
    // victims for popup-only elims from the killfeed.
    // Names your elims were read with, to tell apart the rows of two of them
    // seconds apart.
    use crate::session::EventStatus::{Duplicate, Inferred, Misread, Removed};
    let elim_reads: Vec<(u32, i64, String)> = m
        .events
        .iter()
        .filter(|e| e.kind == EventKind::Elim && !matches!(e.status, Removed | Duplicate | Misread | Inferred))
        .filter_map(|e| Some((e.id, e.t_ms, e.raw_detail.clone().or_else(|| e.detail.clone())?)))
        .collect();
    let row_names = |k: &KillRec, read: &str| name_similarity(&k.victim_raw, read) >= 0.72 || k.victim.as_deref().is_some_and(|v| name_similarity(v, read) >= 0.72);
    for e in &mut m.events {
        if !matches!(e.kind, EventKind::Elim | EventKind::Death) {
            continue;
        }
        if e.raw_detail.is_none() && e.user_who.is_none() {
            e.raw_detail = e.detail.clone().filter(|d| !d.starts_with("Missed") && !d.starts_with("Added"));
        }
        // Named by the user: theirs stands, whatever the reads say.
        if let Some(n) = e.user_who.clone() {
            let p = find_player(&n, &players).map(|i| &players[i]);
            e.team = p.and_then(|p| p.team.clone());
            e.detail = Some(p.map(|p| p.name.clone()).unwrap_or(n));
            continue;
        }
        // A teammate is your victim or your killer only by friendly fire,
        // which shows as a same-team row at your death: otherwise a name
        // resolving to your own team is a misread.
        let enemy = |i: &usize| players[*i].team.as_deref() != Some(OWN_SLOT) && !players[*i].is_player;
        if e.kind == EventKind::Death && !e.raw_detail.as_deref().and_then(|r| resolve(r, &players)).is_some_and(|i| enemy(&i)) {
            let by_mate = m
                .kills
                .iter()
                .filter(|k| k.team_kill && !k.duplicate && (k.t_ms - e.t_ms).abs() <= TEAM_KILL_MS)
                .min_by_key(|k| (k.t_ms - e.t_ms).abs())
                .and_then(|k| k.killer.clone());
            if let Some(n) = by_mate {
                e.team = Some(OWN_SLOT.to_string());
                e.detail = Some(n);
                continue;
            }
        }
        // You as your own killer (zipline into the void, own explosives): a
        // self-elimination, shown in your team's colour.
        if e.kind == EventKind::Death {
            if let Some(r) = e.raw_detail.as_deref() {
                // "Eliminated by a hazard" (walking off the map, the void) is
                // a self-elimination too.
                let hazard = r.eq_ignore_ascii_case("hazard");
                if hazard || (!player_name.is_empty() && name_similarity(&norm_alnum(r), &norm_alnum(player_name)) >= 0.78) {
                    e.detail = players.iter().find(|p| p.is_player).map(|p| p.name.clone()).or_else(|| Some(player_name.to_string()));
                    e.team = Some(OWN_SLOT.to_string());
                    continue;
                }
            }
        }
        // The colour of your row of it says the other side's team: a name
        // read on the death screen that resolves to another team is a
        // misread ("JOLIN" for Goblin is not John).
        // A row that names another of your elims says nothing about this one
        // (2026-12-24: a pink player at 6:31 took the name of an orange one
        // eliminated two seconds later).
        let read = e.raw_detail.clone().filter(|_| e.kind == EventKind::Elim).unwrap_or_default();
        let others_row = |k: &KillRec| {
            !read.is_empty() && !row_names(k, &read) && elim_reads.iter().any(|(id, t, r)| *id != e.id && (k.t_ms - t).abs() <= 7_000 && row_names(k, r))
        };
        let row_team = m
            .kills
            .iter()
            .filter(|k| !k.revive && !k.team_wipe && !k.duplicate && (k.t_ms - e.t_ms).abs() <= 7_000)
            .filter(|k| {
                let mine = |n: &Option<String>| n.as_deref().is_some_and(|n| name_similarity(n, player_name) >= 0.78);
                if e.kind == EventKind::Elim { mine(&k.killer) } else { mine(&k.victim) }
            })
            .filter(|k| !others_row(k))
            .min_by_key(|k| (k.t_ms - e.t_ms).abs())
            .and_then(|k| if e.kind == EventKind::Elim { k.victim_team.clone() } else { k.killer_team.clone() });
        let fits_row = |i: &usize| row_team.is_none() || players[*i].team == row_team;
        // Whole read first, then each word (a club tag or stray text can ride along).
        let mut name = e
            .raw_detail
            .as_deref()
            .and_then(|r| resolve(r, &players).filter(enemy).filter(fits_row).or_else(|| r.split_whitespace().filter_map(|w| resolve(w, &players)).filter(fits_row).find(enemy)))
            .map(|i| players[i].name.clone());
        if name.is_none() {
            let want_killer_is_player = e.kind == EventKind::Elim;
            name = m
                .kills
                .iter()
                .filter(|k| !k.revive && !k.team_wipe && !k.duplicate && (k.t_ms - e.t_ms).abs() <= 7_000)
                .filter(|k| {
                    let me_killer = k.killer.as_deref().map(|n| name_similarity(n, player_name) >= 0.78).unwrap_or(false);
                    let me_victim = k.victim.as_deref().map(|n| name_similarity(n, player_name) >= 0.78).unwrap_or(false);
                    if want_killer_is_player { me_killer } else { me_victim }
                })
                .min_by_key(|k| (read.is_empty() || !row_names(k, &read), (k.t_ms - e.t_ms).abs()))
                .and_then(|k| if want_killer_is_player { k.victim.clone() } else { k.killer.clone() })
                .filter(|n| players.iter().find(|p| &p.name == n).map(|p| p.team.as_deref() != Some(OWN_SLOT)).unwrap_or(true));
        }
        if name.is_none() {
            name = e.raw_detail.as_deref().and_then(|r| taught.who(r, row_team.as_deref(), &players)).filter(enemy).map(|i| players[i].name.clone());
        }
        if name.is_none() && e.kind == EventKind::Elim && e.raw_detail.is_none() {
            // An "ELIMINATION" popup with no name and no row of yours (OCR
            // missed it): the one enemy who went down at that moment. A row
            // with no killer read (it looks like a self-elimination) can be
            // read a frame later: Skyway, 2026-12-01, your popup at 1:08 and
            // "-> Ghost.boy.ripz" at 1:10.
            let enemy_down: Vec<&KillRec> = m
                .kills
                .iter()
                .filter(|k| !k.revive && !k.team_wipe && !k.duplicate && ((k.t_ms - e.t_ms).abs() <= 1_500 || (k.self_kill && (0..=KILLERLESS_ROW_MS).contains(&(k.t_ms - e.t_ms)))))
                .filter(|k| k.victim.as_deref().and_then(|v| players.iter().find(|p| p.name == v)).is_some_and(|p| p.team.is_some() && p.team.as_deref() != Some(OWN_SLOT)))
                .collect();
            if enemy_down.len() == 1 {
                name = enemy_down[0].victim.clone();
            }
        }
        if let Some(n) = name {
            e.team = players.iter().find(|p| p.name == n).and_then(|p| p.team.clone());
            e.detail = Some(n);
        } else if e.kind == EventKind::Elim
            && e.source == crate::types::Source::Killfeed
            && !e.user_locked
            && e.raw_detail.as_deref().and_then(|r| resolve(r, &players)).is_some_and(|i| players[i].team.as_deref() == Some(OWN_SLOT) && !players[i].is_player)
        {
            // "You > teammate" in the killfeed is a revive, not an elim.
            e.status = crate::session::EventStatus::Removed;
            e.detail = None;
        } else if e.status != crate::session::EventStatus::Inferred {
            let teammate = e.raw_detail.as_deref().and_then(|r| resolve(r, &players)).is_some_and(|i| !enemy(&i));
            // A name no player has shows as read, unless it has characters
            // no name can have ("T�-FETT"): then it names nobody.
            let junk = e.raw_detail.as_deref().is_some_and(|r| !r.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ')));
            e.detail = if teammate || junk { None } else { e.raw_detail.clone() };
            e.team = None;
        }
    }

    // Leavers / joiners from scoreboard presence.
    let mut events: Vec<LobbyEvent> = Vec::new();
    // Join candidates: (player index, first read they're in). Decided after
    // every leaver is known, since a missed OCR row looks just like a joiner.
    let mut join_candidates: Vec<(usize, i64)> = Vec::new();
    // Only boards read during play: the post-match summary shows a partial,
    // greyed-out list, so someone missing from it hasn't left.
    let live_reads: Vec<&RosterRead> = reads.iter().filter(|r| m.ended_ms.is_none_or(|e| r.t_ms <= e)).collect();
    if live_reads.len() >= 3 {
        // Each row belongs to the one player it matches best ("SKILLEY" is
        // Skilley, not SkilledLuck, though the names are close).
        let owner = |row: &RosterRow, players: &[LobbyPlayer]| -> Option<usize> {
            players
                .iter()
                .enumerate()
                .map(|(i, p)| (i, p.aliases.iter().chain(std::iter::once(&p.name)).map(|a| name_similarity(a, &row.name)).fold(0.0f32, f32::max)))
                .filter(|(_, s)| *s >= 0.72)
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
                .map(|(i, _)| i)
        };
        // Boards of two big teams often miss rows: only a nearly whole team
        // says that someone isn't on it.
        let whole = |min: usize| if red { expected_size.saturating_sub(2).max(min) } else { min };
        let feed_after = |p: &LobbyPlayer, t: i64| m.kills.iter().any(|k| k.t_ms > t + REVIVE_ROW_MS && [&k.killer, &k.victim].iter().any(|n| n.as_ref() == Some(&p.name)));
        let owners: Vec<Vec<Option<usize>>> = live_reads.iter().map(|r| r.rows.iter().map(|row| owner(row, &players)).collect()).collect();
        for (pi, p) in players.iter_mut().enumerate().filter(|(_, p)| p.confirmed && !p.is_player) {
            let present: Vec<(i64, bool, usize)> = live_reads
                .iter()
                .zip(&owners)
                .map(|(r, own)| {
                    let here = own.contains(&Some(pi));
                    let mates = r.rows.iter().zip(own).filter(|(row, o)| {
                        let s = if row.own { Some(OWN_SLOT) } else { row.rgb.and_then(slot_of) };
                        s.map(String::from) == p.team && **o != Some(pi)
                    }).count();
                    (r.t_ms, here, mates)
                })
                .collect();
            let first_here = present.iter().position(|x| x.1);
            let last_here = present.iter().rposition(|x| x.1);
            if let (Some(f), Some(l)) = (first_here, last_here) {
                // Absent from the last 2+ reads in which teammates were read.
                let tail: Vec<&(i64, bool, usize)> = present[l + 1..].iter().filter(|x| x.2 >= whole(1)).collect();
                if tail.len() >= 3 && !feed_after(p, tail[0].0) {
                    p.left_ms = Some(tail[0].0);
                    events.push(LobbyEvent { t_ms: tail[0].0, kind: LobbyEventKind::Left, team: p.team.clone(), player: Some(p.name.clone()), by_team: None, source: "scoreboard".into() });
                }
                // Missing from 2+ earlier reads in which the team was listed.
                let before: Vec<&(i64, bool, usize)> = present[..f].iter().filter(|x| x.2 >= whole(2)).collect();
                if before.len() >= 3 {
                    join_candidates.push((pi, present[f].0));
                }
            }
        }
    }
    // A joiner fills a slot someone on that team left (a missed OCR row has
    // no leaver to replace). They arrived after the leaver went, and by the
    // time they first showed up anywhere (killfeed or scoreboard).
    let chat_left: Vec<(i64, String)> = m.chat.iter().filter(|c| c.kind == ChatKind::Left).filter_map(|c| clean(&c.name_raw).map(|n| (c.t_ms, n))).collect();
    let left_at = |q: &LobbyPlayer| {
        let chat = chat_left.iter().filter(|(_, n)| q.aliases.iter().any(|a| name_similarity(a, n) >= 0.6) || name_similarity(&q.name, n) >= 0.6).map(|(t, _)| *t).min();
        chat.or(q.left_ms)
    };
    for (pi, t) in join_candidates {
        let team = players[pi].team.clone();
        let freed = players.iter().enumerate().filter(|(j, q)| *j != pi && q.team == team).filter_map(|(_, q)| left_at(q)).filter(|l| *l <= t && *l <= players[pi].first_seen_ms + REVIVE_ROW_MS).min();
        if let Some(lt) = freed {
            let p = &mut players[pi];
            let at = p.first_seen_ms.max(lt).min(t);
            p.joined_ms = Some(at);
            events.push(LobbyEvent { t_ms: at, kind: LobbyEventKind::Joined, team: p.team.clone(), player: Some(p.name.clone()), by_team: None, source: "scoreboard".into() });
        }
    }
    // Chat is authoritative and precise in time.
    for c in &m.chat {
        let who = resolve(&c.name_raw, &players);
        let name = who.map(|i| players[i].name.clone()).or_else(|| clean(&c.name_raw));
        let team = who.and_then(|i| players[i].team.clone());
        let kind = match c.kind {
            ChatKind::Left => LobbyEventKind::Left,
            ChatKind::Joined => LobbyEventKind::Joined,
        };
        events.retain(|e| !(e.kind == kind && e.player == name && e.source == "scoreboard"));
        // The same chat line read again while it's still on screen.
        if events.iter().any(|e| e.kind == kind && e.player == name && e.source == "chat" && (c.t_ms - e.t_ms).abs() <= 30_000) {
            continue;
        }
        if let Some(i) = who {
            match c.kind {
                ChatKind::Left => players[i].left_ms = Some(c.t_ms),
                ChatKind::Joined => players[i].joined_ms = Some(c.t_ms),
            }
        }
        events.push(LobbyEvent { t_ms: c.t_ms, kind, team, player: name, by_team: None, source: "chat".into() });
    }

    // Teams.
    let mut slots: Vec<String> = players.iter().filter_map(|p| p.team.clone()).collect();
    slots.sort();
    slots.dedup();
    let latest_teams: Vec<RosterTeam> = reads.iter().rev().find(|r| !r.teams.is_empty()).map(|r| r.teams.clone()).unwrap_or_default();
    let mut teams: Vec<LobbyTeam> = slots
        .iter()
        .map(|s| {
            // Team colours are fixed in the game; a measured average can be
            // thrown off by a misread banner (yellow "EXTRACTED" as orange).
            let rgb = default_colour(s);
            let label = latest_teams.iter().find(|t| t.rgb.and_then(slot_of) == Some(s.as_str()));
            LobbyTeam {
                slot: s.clone(),
                rgb,
                own: s == OWN_SLOT,
                // The name read most often for this colour (one bad read can't win).
                name: {
                    let mut votes: BTreeMap<String, usize> = BTreeMap::new();
                    for t in reads.iter().flat_map(|r| r.teams.iter()).filter(|t| t.rgb.and_then(slot_of) == Some(s.as_str())) {
                        if let Some(n) = &t.name {
                            *votes.entry(n.clone()).or_default() += 1;
                        }
                    }
                    votes.into_iter().max_by_key(|(_, c)| *c).map(|(n, _)| n).or_else(|| label.and_then(|t| t.name.clone()))
                        // No board read named it ("THESHOCK&AWE" glued past
                        // reading, Galaxy ranked 2026-12-02): the killfeed's
                        // team-wipe rows in its colour, as an official name.
                        .or_else(|| {
                            m.kills
                                .iter()
                                .filter(|k| k.team_wipe)
                                .flat_map(|k| [(&k.killer_raw, k.killer_rgb), (&k.victim_raw, k.victim_rgb)])
                                .filter(|(_, rgb)| rgb.and_then(slot_of) == Some(s.as_str()))
                                .find_map(|(raw, _)| crate::detector::snap_team(official_team_names(), raw))
                        })
                },
                cash: label.and_then(|t| t.cash),
                // Whoever finished the match first, then anyone who left.
                players: {
                    let mut ps: Vec<&LobbyPlayer> = players.iter().filter(|p| p.team.as_deref() == Some(s)).collect();
                    ps.sort_by_key(|p| (p.left_ms.is_some(), p.left_ms.unwrap_or(0)));
                    ps.into_iter().map(|p| p.name.clone()).collect()
                },
                ..Default::default()
            }
        })
        .collect();
    for k in m.kills.iter().filter(|k| !k.revive && !k.team_wipe && !k.duplicate) {
        if k.team_kill {
            // Your team's loss, not its elimination.
        } else if let Some(t) = teams.iter_mut().find(|t| Some(&t.slot) == k.killer_team.as_ref()) {
            t.kills += 1;
        }
        if let Some(t) = teams.iter_mut().find(|t| Some(&t.slot) == k.victim_team.as_ref()) {
            t.deaths += 1;
        }
    }

    // Wipes: every current member of a team dead at once.
    for t in &mut teams {
        let members: Vec<String> = t.players.clone();
        if members.len() < 2 {
            continue;
        }
        let mut dead: BTreeMap<String, i64> = BTreeMap::new();
        let mut last_wipe = i64::MIN / 2;
        for k in m.kills.iter().filter(|k| !k.team_wipe && !k.duplicate) {
            let now = k.t_ms;
            dead.retain(|_, since| now - *since <= DEAD_MS);
            let Some(v) = &k.victim else { continue };
            if k.victim_team.as_ref() != Some(&t.slot) {
                continue;
            }
            if k.revive {
                dead.remove(v);
                continue;
            }
            dead.insert(v.clone(), now);
            let alive: Vec<&String> = members
                .iter()
                .filter(|p| {
                    let pl = players.iter().find(|x| &x.name == *p);
                    let gone = pl.map(|x| x.left_ms.map(|l| l <= now).unwrap_or(false) || x.joined_ms.map(|j| j > now).unwrap_or(false)).unwrap_or(false);
                    !gone && !dead.contains_key(*p)
                })
                .collect();
            if alive.is_empty() && now - last_wipe > DEAD_MS {
                last_wipe = now;
                t.wipes += 1;
                events.push(LobbyEvent { t_ms: now, kind: LobbyEventKind::Wipe, team: Some(t.slot.clone()), player: None, by_team: k.killer_team.clone(), source: "killfeed".into() });
            }
        }
    }
    // Killfeed team-wipe announcements.
    for (t_ms, team, by) in &team_wipes {
        let dup = events.iter().any(|e| e.kind == LobbyEventKind::Wipe && e.team == *team && (e.t_ms - t_ms).abs() <= 20_000);
        if dup {
            if let Some(e) = events.iter_mut().find(|e| e.kind == LobbyEventKind::Wipe && e.team == *team && (e.t_ms - t_ms).abs() <= 20_000) {
                // The row says it's over: an elimination read later was
                // read late.
                e.t_ms = e.t_ms.min(*t_ms);
                e.source = "killfeed".into();
                if e.by_team.is_none() {
                    e.by_team = by.clone();
                }
            }
            continue;
        }
        if let Some(t) = teams.iter_mut().find(|t| Some(&t.slot) == team.as_ref()) {
            t.wipes += 1;
        }
        events.push(LobbyEvent { t_ms: *t_ms, kind: LobbyEventKind::Wipe, team: team.clone(), player: None, by_team: by.clone(), source: "killfeed".into() });
    }
    // Own-team wipe banners ("TEAM RESPAWN IN") confirm or add own wipes.
    for &w in &m.own_wipes {
        let known = events.iter().any(|e| e.kind == LobbyEventKind::Wipe && e.team.as_deref() == Some(OWN_SLOT) && (e.t_ms - w).abs() <= 20_000);
        if !known {
            let by = m.kills.iter().filter(|k| !k.revive && k.victim_team.as_deref() == Some(OWN_SLOT) && k.t_ms <= w && w - k.t_ms <= 20_000).last().and_then(|k| k.killer_team.clone());
            events.push(LobbyEvent { t_ms: w - 3_000, kind: LobbyEventKind::Wipe, team: Some(OWN_SLOT.into()), player: None, by_team: by, source: "screen".into() });
            if let Some(t) = teams.iter_mut().find(|t| t.own) {
                t.wipes += 1;
            }
        }
    }
    events.sort_by_key(|e| e.t_ms);
    teams.sort_by_key(|t| (!t.own, t.slot.clone()));
    let team_count = teams.len().max(if teams.iter().any(|t| t.slot == "purple") { 4 } else { 0 });
    m.lobby = Lobby { players, teams, events, team_count, two_sides: red };
}

/// One player's counts on one board read: (time, elims, deaths, revives).
type BoardCounts = (i64, Option<i64>, Option<i64>, Option<i64>);

/// Each player's counts across the round's board reads, in time order: the
/// match start (all zeros, first round only), every live read, and the
/// summary board (whose deaths sit in the revives column).
fn board_timeline(m: &Match, players: &[LobbyPlayer], reads: &[RosterRead]) -> Vec<Vec<BoardCounts>> {
    let end = m.ended_ms.unwrap_or(i64::MAX);
    let summary = reads.iter().filter(|r| r.t_ms >= end).last();
    players
        .iter()
        .map(|p| {
            let mut v: Vec<BoardCounts> = Vec::new();
            if m.index <= 1 {
                v.push((m.started_ms, Some(0), Some(0), Some(0)));
            }
            let row_of = |r: &RosterRead| r.rows.iter().find(|row| std::iter::once(&p.name).chain(p.aliases.iter()).any(|a| name_similarity(a, &row.name) >= 0.72)).cloned();
            for r in reads.iter().filter(|r| r.t_ms < end) {
                if let Some(row) = row_of(r) {
                    v.push((r.t_ms, row.stats.elims, row.stats.deaths, row.stats.revives));
                }
            }
            if let Some(r) = summary {
                if let Some(row) = row_of(r) {
                    v.push((r.t_ms, row.stats.elims, row.stats.revives, None));
                }
            }
            v
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Killer,
    Victim,
    Reviver,
}

/// Nobody is eliminated twice within a few seconds without being revived in
/// between. Two rows that say so, by two players of the same team, are one row
/// whose killer was read as somebody else once ("ATLAS" for SKILLEDATLAS). When
/// the victim's deaths on the scoreboard don't cover both, the row whose
/// killer was read badly goes. With both killers read well it's the victim that
/// was somebody else, and your own elims have checks of their own: both stay.
/// A teammate's name marker drifting across the row puts their name in front
/// of the killer's ("BIGHOLE SKILLEDATLAS"): that read goes, not the other.
fn drop_second_killers(m: &mut Match, players: &[LobbyPlayer], reads: &[RosterRead]) {
    let timeline = board_timeline(m, players, reads);
    let elim = |k: &KillRec| !k.duplicate && !k.team_wipe && !k.revive && !k.self_kill && !k.team_kill;
    // The victim's deaths didn't rise by as many as the rows in the window.
    let too_many = |m: &Match, t: i64, victim: &Option<String>| -> bool {
        let Some(p) = players.iter().position(|p| Some(&p.name) == victim.as_ref()) else { return false };
        let tl = &timeline[p];
        let (Some(a), Some(b)) = (tl.iter().filter(|c| c.0 < t && c.2.is_some()).last(), tl.iter().find(|c| c.0 >= t && c.2.is_some())) else { return false };
        let rows = m.kills.iter().filter(|k| !k.duplicate && !k.team_wipe && !k.revive && k.victim == *victim && k.t_ms > a.0 && k.t_ms <= b.0).count() as i64;
        b.2.unwrap_or(0) - a.2.unwrap_or(0) < rows
    };
    // The word next to the icon, and whether there are others before it.
    let last_word = |k: &KillRec| {
        let mut words = k.killer_raw.split_whitespace().rev();
        let last = norm_alnum(words.next().unwrap_or(""));
        (words.next().is_some(), last)
    };
    let me = players.iter().find(|p| p.is_player).map(|p| p.name.as_str());
    let read = |k: &KillRec| name_similarity(&norm_alnum(&k.killer_raw), &norm_alnum(k.killer.as_deref().unwrap_or("")));
    for i in 0..m.kills.len() {
        for j in 0..i {
            let (a, b) = (&m.kills[j], &m.kills[i]);
            if !elim(a) || !elim(b) || b.t_ms - a.t_ms > SAME_DEATH_MS {
                continue;
            }
            if a.victim.is_none() || a.victim != b.victim || a.killer == b.killer || a.killer_team.is_none() || a.killer_team != b.killer_team || a.killer_team == a.victim_team {
                continue;
            }
            let revived = m.kills.iter().any(|k| k.revive && !k.duplicate && k.victim == a.victim && k.t_ms > a.t_ms && k.t_ms <= b.t_ms);
            if revived || !too_many(m, b.t_ms, &b.victim) {
                continue;
            }
            let (end_a, end_b) = (last_word(a), last_word(b));
            let same_end = name_similarity(&end_a.1, &end_b.1) >= 0.7;
            let (worse, of, clear) = match (end_a.0, end_b.0) {
                (false, true) if same_end => (i, b, true),
                (true, false) if same_end => (j, a, true),
                _ if read(b) > read(a) => (j, a, read(a) < 0.85),
                _ => (i, b, read(b) < 0.85),
            };
            // What you said stands.
            if !clear || of.killer_user.is_some() || of.victim_user.is_some() || me.is_some_and(|me| of.killer.as_deref() == Some(me)) {
                continue;
            }
            m.kills[worse].duplicate = true;
        }
    }
}

fn attribute_from_board(m: &mut Match, players: &[LobbyPlayer], reads: &[RosterRead]) {
    let timeline = board_timeline(m, players, reads);
    let idx_of = |n: &Option<String>| n.as_ref().and_then(|n| players.iter().position(|p| &p.name == n));
    // How much a player's count rose across the reads around `t`, and the
    // window: None when there's no read on one side or a value is missing.
    let rise = |pi: usize, role: Role, t: i64| -> Option<(i64, i64, i64)> {
        let tl = &timeline[pi];
        let a = tl.iter().filter(|c| c.0 <= t).last()?;
        let b = tl.iter().find(|c| c.0 >= t)?;
        let pick = |c: &BoardCounts| match role {
            Role::Killer => c.1,
            Role::Victim => c.2,
            Role::Reviver => c.3,
        };
        Some((pick(b)? - pick(a)?, a.0, b.0))
    };
    let usable = |k: &KillRec| !k.duplicate && !k.team_wipe;
    let n = m.kills.len();
    for i in 0..n {
        let k = m.kills[i].clone();
        if !usable(&k) || k.killer_user.is_some() || k.victim_user.is_some() {
            continue;
        }
        let (ki, vi) = (idx_of(&k.killer), idx_of(&k.victim));
        // Exactly one side unreadable, and not your own self-elimination.
        let (role, known, slot) = match (ki, vi) {
            (None, Some(v)) if !k.self_kill => (if k.revive { Role::Reviver } else { Role::Killer }, v, k.killer_team.clone()),
            (Some(kk), None) if !k.revive => (Role::Victim, kk, k.victim_team.clone()),
            _ => continue,
        };
        let known_role = if role == Role::Victim { Role::Killer } else { Role::Victim };
        let same_known = |j: &KillRec| j.revive == k.revive && idx_of(if known_role == Role::Victim { &j.victim } else { &j.killer }) == Some(known);
        // Readable rows with this side named, for the same known player.
        let twin = (0..n).find(|&j| {
            let r = &m.kills[j];
            let side = idx_of(if role == Role::Victim { &r.victim } else { &r.killer });
            // A readable row with this side named, or an earlier unreadable
            // one ("oss" then "oss LVI"): the same event read again.
            j != i && usable(r) && (r.t_ms - k.t_ms).abs() <= 10_000 && same_known(r) && (side.is_some_and(|x| slot.is_none() || players[x].team == slot) || (side.is_none() && r.t_ms < k.t_ms))
        });
        if twin.is_some() {
            // Same event read again, unless the known player's count over the
            // whole board window covers every row of them in it, this one too.
            let check = match known_role {
                Role::Victim if !k.revive => Some(Role::Victim),
                Role::Killer => Some(Role::Killer),
                _ => None,
            };
            let enough = check.and_then(|r| rise(known, r, k.t_ms)).is_some_and(|(r, a, b)| {
                let rows = (0..n).filter(|&j| usable(&m.kills[j]) && m.kills[j].t_ms > a && m.kills[j].t_ms <= b && same_known(&m.kills[j])).count() as i64;
                r >= rows
            });
            if !enough {
                m.kills[i].duplicate = true;
                continue;
            }
        }
        // A real event: whoever the board says it was, if only one fits.
        let pool: Vec<usize> = (0..players.len())
            .filter(|&p| players[p].confirmed || players[p].is_player)
            .filter(|&p| match &slot {
                Some(s) => players[p].team.as_deref() == Some(s.as_str()),
                // No colour: a kill is by someone on another team, a revive by a teammate.
                None => players[p].team.is_some() && (players[p].team == players[known].team) == k.revive,
            })
            .filter(|&p| p != known)
            .collect();
        let explained = |p: usize, a: i64, b: i64| {
            (0..n)
                .filter(|&j| j != i && usable(&m.kills[j]) && m.kills[j].t_ms > a && m.kills[j].t_ms <= b && m.kills[j].revive == k.revive)
                .filter(|&j| idx_of(if role == Role::Victim { &m.kills[j].victim } else { &m.kills[j].killer }) == Some(p))
                .count() as i64
        };
        let fits: Vec<usize> = pool.into_iter().filter(|&p| rise(p, role, k.t_ms).is_some_and(|(r, a, b)| r - explained(p, a, b) >= 1)).collect();
        if fits.len() == 1 {
            let p = &players[fits[0]];
            let r = &mut m.kills[i];
            if role == Role::Victim {
                r.victim = Some(p.name.clone());
                r.victim_team = p.team.clone();
            } else {
                r.killer = Some(p.name.clone());
                r.killer_team = p.team.clone();
            }
            r.team_involved = r.killer_team.as_deref() == Some(OWN_SLOT) || r.victim_team.as_deref() == Some(OWN_SLOT);
            r.player_involved |= p.is_player;
        }
    }
}

#[cfg(test)]
mod tests {
    /// Skyway ranked, 2026-12-01: the killfeed read "Humbug_DinkIage", the
    /// board HUMBUG_DINKLAGE (and once HUMBUG_DLNKLAGE).
    /// Fangwai ranked, 2026-12-01: the board read FRODO (its tag after);
    /// the killfeed read "Frodo_O" four times and "Frodo" twice.
    #[test]
    fn a_name_the_board_cut_short_takes_its_ending() {
        let r = [("Frodo_O", 4.0), ("Frodo", 2.0), ("Frod0LO", 1.0)];
        assert_eq!(super::longer_ending("Frodo", r.into_iter()), "Frodo_O");
        // A single read of a longer one is a run-on, not the name.
        assert_eq!(super::longer_ending("Frodo", [("Frodo", 3.0), ("Frodos", 1.0)].into_iter()), "Frodo");
        assert_eq!(super::longer_ending("Frodo", [("Frodo", 3.0), ("FrodoXX", 2.0)].into_iter()), "Frodo");
    }

    /// Fortune ranked R2, 2026-12-01: your elim's row read once as
    /// "El-Cascadero -> HILL" (jish, read right a second later). HILL is no
    /// cut of FlightlessNerd; "ero" and "caaero" are cuts of El-Cascadero.
    #[test]
    fn a_loose_likeness_is_no_cut_off_name() {
        assert!(!super::cut_off_of("HILL", "FlightlessNerd"));
        assert!(super::cut_off_of("ero", "El-Cascadero") && super::cut_off_of("caaero", "El-Cascadero"));
        assert!(!super::cut_off_of("El-Cascadero", "El-Cascadero"));
    }

    /// Galaxy ranked, 2026-12-02: ranked board rows lead with the RS, then
    /// the club tag ("25469 EEP ZEAL" is [JEEP] Zeal); "OH" is a whole name.
    #[test]
    fn clubs_and_ids_are_the_ones_read_most() {
        let mut m = base();
        let tagged = |name: &str, club: Option<&str>, id: Option<&str>| RosterRow { tag: club.map(String::from), id: id.map(String::from), cells: true, ..row(name, Some([4, 126, 171]), false) };
        let read = |t_ms, rows| RosterRead { t_ms, rows, teams: vec![] };
        m.roster_reads = vec![
            read(10_000, vec![tagged("HARROW", Some("GAMMA"), Some("1470")), tagged("OKAPI", None, Some("9036")), tagged("JUNIPER", Some("ELK"), None)]),
            read(20_000, vec![tagged("HARROW", Some("GAMNA"), Some("1470")), tagged("OKAPI", Some("OK"), None), tagged("JUNIPER", Some("ELK"), None)]),
            read(30_000, vec![tagged("HARROW", Some("GAMMA"), Some("1476")), tagged("OKAPI", Some("OK"), None), tagged("JUNIPER", None, None)]),
        ];
        rebuild(&mut m, "Ranger");
        let got = |n: &str| m.lobby.players.iter().find(|p| p.name == n).map(|p| (p.club.as_deref(), p.id.as_deref()));
        assert_eq!(got("HARROW"), Some((Some("GAMMA"), Some("1470"))));
        // Read with the id, no tag means none, whatever OCR made of it.
        assert_eq!(got("OKAPI"), Some((None, Some("9036"))));
        assert_eq!(got("JUNIPER"), Some((Some("ELK"), None)));
    }

    #[test]
    fn one_id_is_one_player() {
        let mut m = base();
        let blue = Some([4, 126, 171]);
        let with = |name: &str, id: Option<&str>| RosterRow { cells: true, id: id.map(String::from), ..row(name, blue, false) };
        let read = |t_ms, rows| RosterRead { t_ms, rows, teams: vec![] };
        m.roster_reads = vec![
            // Before IDs were read: one name cut short, one with its ID on it.
            read(10_000, vec![with("RUMBA", None), with("KYW5829", None)]),
            read(20_000, vec![with("RUMBA", Some("5965")), with("kytt5829", Some("5829"))]),
            read(30_000, vec![with("RVNIBJA", Some("5965")), with("KY", Some("5829"))]),
            read(40_000, vec![with("RUMBA", Some("5965")), with("KY", Some("5829"))]),
            // Alike, but someone else.
            read(50_000, vec![with("RUMBAS", Some("1111")), with("KY", Some("5829"))]),
        ];
        rebuild(&mut m, "Ranger");
        let mut got: Vec<_> = m.lobby.players.iter().filter(|p| !p.is_player).map(|p| (p.name.as_str(), p.id.as_deref())).collect();
        got.sort();
        assert_eq!(got, [("KY", Some("5829")), ("RUMBA", Some("5965")), ("RUMBAS", Some("1111"))]);
    }

    #[test]
    fn a_tag_read_as_a_name_is_the_one_wearing_it() {
        let mut m = base();
        let pink = Some([172, 26, 55]);
        let worn = |tag: &str| RosterRow { cells: true, tag: Some(tag.into()), id: Some("2957".into()), ..row("OKAPI_THREE", pink, false) };
        m.roster_reads = vec![
            RosterRead { t_ms: 10_000, rows: vec![row("NIMI", pink, false)], teams: vec![] },
            RosterRead { t_ms: 20_000, rows: vec![worn("N1MI"), row("NIMI", pink, false)], teams: vec![] },
            RosterRead { t_ms: 30_000, rows: vec![worn("NIMI")], teams: vec![] },
        ];
        rebuild(&mut m, "Ranger");
        let got: Vec<_> = m.lobby.players.iter().filter(|p| !p.is_player).map(|p| p.name.as_str()).collect();
        assert_eq!(got, ["OKAPI_THREE"]);
    }

    #[test]
    fn a_number_that_doesnt_fit_the_others_isnt_the_score() {
        let one = |v: &[i64]| v.iter().map(|v| (*v, 1.0)).collect::<Vec<_>>();
        assert_eq!(settled(&one(&[1_200, 20_000, 3_100, 4_699]), false), Some(4_699));
        assert_eq!(settled(&one(&[1_200, 3_856, 856]), false), Some(3_856));
        assert_eq!(settled(&one(&[4, 5, 4]), true), Some(4));
        // Reads that had the row for sure outweigh an old one.
        assert_eq!(settled(&[(41, 1.0), (2, 3.0)], true), Some(2));
    }

    #[test]
    fn counts_no_match_can_have_are_no_counts() {
        let mut m = base();
        let mut r = scoreboard_read(10_000);
        r.rows[1].stats = ScoreRow { elims: Some(4), revives: Some(1_737), ..Default::default() };
        m.roster_reads = vec![r];
        rebuild(&mut m, "El-Cascadero");
        let st = m.lobby.players.iter().find(|p| p.name.eq_ignore_ascii_case("BIGHOLE")).and_then(|p| p.stats.clone()).unwrap();
        assert_eq!((st.elims, st.revives), (Some(4), None));
        assert_eq!(settled(&[], true), None);
        // The last board says 10: an 11 read twice before was wrong.
        assert_eq!(settled(&[(10, 1.0), (10, 1.0), (11, 1.0), (11, 1.0), (10, 1.0)], true), Some(10));
    }

    #[test]
    fn the_read_with_the_id_is_the_one_of_its_picture() {
        let mut m = base();
        let blue = Some([4, 126, 171]);
        let st = |deaths, revives| ScoreRow { deaths, revives, ..Default::default() };
        let old = RosterRow { stats: st(Some(333), Some(41)), ..row("OKAPI", blue, false) };
        let gap = RosterRow { stats: st(Some(1), Some(1)), ..row("OKAPI", blue, false) };
        let new = RosterRow { stats: st(Some(2), None), cells: true, id: Some("0965".into()), ..row("OKAPI", blue, false) };
        m.roster_reads = vec![RosterRead { t_ms: 10_000, rows: vec![old], teams: vec![] }, RosterRead { t_ms: 10_000, rows: vec![new.clone()], teams: vec![] }];
        rebuild(&mut m, "Ranger");
        let got = |m: &Match| m.lobby.players.iter().find(|p| p.name == "OKAPI").and_then(|p| p.stats.clone()).map(|s| (s.deaths, s.revives)).unwrap();
        assert_eq!(got(&m), (Some(2), None));
        // What it missed comes from the other reading.
        m.roster_reads[0].rows = vec![gap];
        rebuild(&mut m, "Ranger");
        assert_eq!(got(&m), (Some(2), Some(1)));
    }

    #[test]
    fn scraps_around_a_name_dont_make_another_player() {
        let mut m = base();
        let blue = Some([4, 126, 171]);
        let with = |name: &str, id: Option<&str>| RosterRow { cells: true, id: id.map(String::from), ..row(name, blue, false) };
        let read = |t_ms, rows| RosterRead { t_ms, rows, teams: vec![] };
        m.roster_reads = vec![
            read(10_000, vec![with("NORTHFOX", None), with("OKAPI", None)]),
            read(20_000, vec![with("NORTHFOX", None), with("OKAPI", None)]),
            read(30_000, vec![with("NORTHFOX", None), with("ÄÜJJOKAPI", None)]),
            read(35_000, vec![with("NORTHFOX", None), with("ÄÜJJOKAPI", None)]),
            read(40_000, vec![with("NORTHFOXtt", Some("4410")), with("OKAPI", Some("5891"))]),
            read(50_000, vec![with("NORTHFOXtt", Some("4410")), with("OKAPI", Some("5891"))]),
        ];
        rebuild(&mut m, "Ranger");
        let mut got: Vec<_> = m.lobby.players.iter().filter(|p| !p.is_player).map(|p| (p.name.as_str(), p.id.as_deref())).collect();
        got.sort();
        assert_eq!(got, [("NORTHFOX", Some("4410")), ("OKAPI", Some("5891"))]);
    }

    #[test]
    fn the_end_of_a_name_is_that_name_with_both_ones_numbers() {
        let mut m = base();
        let blue = Some([4, 126, 171]);
        let with = |name: &str, elims| RosterRow { cells: true, stats: ScoreRow { elims: Some(elims), ..Default::default() }, ..row(name, blue, false) };
        let read = |t_ms, rows| RosterRead { t_ms, rows, teams: vec![] };
        m.roster_reads = vec![
            read(10_000, vec![with("ANDOR", 1), with("ÜÄDMOSSY", 2)]),
            read(20_000, vec![with("ANDOR", 2), with("ÜÄDMOSSY", 3)]),
            read(25_000, vec![with("ANDOR", 2), with("ÜÄDMOSSY", 3)]),
            read(30_000, vec![with("MISTER_ANDOR", 6), with("MOSSY", 7)]),
        ];
        // The killfeed settles which is the name.
        m.kills = (0..3).map(|i| kill(12_000 + 20_000 * i, "Mister_Andor", [4, 126, 171], "Juno", PINK)).chain((0..3).map(|i| kill(15_000 + 20_000 * i, "Mossy", [4, 126, 171], "Juno", PINK))).collect();
        rebuild(&mut m, "Ranger");
        let mut got: Vec<_> = m.lobby.players.iter().filter(|p| !p.is_player).map(|p| (p.name.as_str(), p.stats.as_ref().and_then(|s| s.elims))).collect();
        got.sort();
        assert_eq!(got, [("Juno", None), ("Mister_Andor", Some(6)), ("Mossy", Some(7))]);
        // Both on one board: two people.
        m.roster_reads.push(read(40_000, vec![with("MISTER_ANDOR", 6), with("ANDOR", 1)]));
        rebuild(&mut m, "Ranger");
        assert!(["MISTER_ANDOR", "ANDOR"].iter().all(|n| m.lobby.players.iter().any(|p| p.name.to_uppercase() == *n)));
    }

    #[test]
    fn a_separator_the_killfeed_has_as_a_space_is_the_same_name() {
        let mut m = base();
        let blue = Some([4, 126, 171]);
        let with = |name: &str| RosterRow { cells: true, ..row(name, blue, false) };
        let read = |t_ms, rows| RosterRead { t_ms, rows, teams: vec![] };
        m.roster_reads = (1..=4)
            .map(|i| read(i * 10_000, vec![with("MISTER_ANDOR"), with("WANDERINGOKAPI")]))
            .chain((5..=8).map(|i| read(i * 10_000, vec![with("ANDOR"), with("INGOKAPI")])))
            .chain([read(90_000, vec![with("MISTER")])])
            .collect();
        m.kills = (0..5).map(|i| kill(12_000 + 10_000 * i, "Mister Andor", [4, 126, 171], "Juno", PINK)).collect();
        rebuild(&mut m, "Ranger");
        let mut got: Vec<_> = m.lobby.players.iter().filter(|p| !p.is_player && p.name != "Juno").map(|p| p.name.to_uppercase().replace(' ', "_")).collect();
        got.sort();
        assert_eq!(got, ["MISTER_ANDOR", "WANDERINGOKAPI"]);
    }

    #[test]
    fn team_cash_stays_when_a_later_read_has_no_teams() {
        let mut m = base();
        let mut r = scoreboard_read(10_000);
        r.teams = vec![RosterTeam { rgb: Some([21, 146, 191]), cash: Some(12_500), name: None }];
        m.roster_reads = vec![r, scoreboard_read(20_000)];
        rebuild(&mut m, "El-Cascadero");
        assert!(m.lobby.teams.iter().any(|t| t.cash == Some(12_500)));
    }

    #[test]
    fn an_id_read_as_part_of_the_name_goes() {
        let mut m = base();
        let with_id = |name: &str| RosterRow { id: Some("5829".into()), ..row(name, Some([4, 126, 171]), false) };
        m.roster_reads = (1..5).map(|i| RosterRead { t_ms: i * 10_000, rows: vec![with_id(if i < 4 { "HARROWÄ5829" } else { "HARROW" })], teams: vec![] }).collect();
        rebuild(&mut m, "Ranger");
        let names: Vec<_> = m.lobby.players.iter().filter(|p| p.id.is_some()).map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["HARROW"]);
    }

    #[test]
    fn rs_then_club_tag_then_name() {
        assert_eq!(super::clean("25469 EEP ZEAL").as_deref(), Some("ZEAL"));
        assert_eq!(super::clean("*25469 EEP ZEAL").as_deref(), Some("ZEAL"));
        assert_eq!(super::clean("28,908 SKRAM MOLDYCHEESE").as_deref(), Some("MOLDYCHEESE"));
        assert_eq!(super::clean_min("OHT*1330", 2).as_deref(), Some("OH"));
        assert_eq!(super::clean("OH"), None);
    }

    #[test]
    fn board_capitals_settle_i_and_l() {
        let b = [("HUMBUG_DINKLAGE", 3.0), ("HUMBUG_DLNKLAGE", 1.0), ("HUMBUG DINKLAGE", 1.0)];
        assert_eq!(super::settle_i_l("Humbug_DinkIage", b.into_iter()), "Humbug_Dinklage");
        // Not inside a word towards a capital I: the board read
        // playedby.nick as PIAYEDBY.NICK ten times.
        assert_eq!(super::settle_i_l("playedby.nlck", [("PIAYEDBY.NICK", 10.0)].into_iter()), "playedby.nlck");
        assert_eq!(super::settle_i_l("lmBatmann", [("IMBATMANN", 3.0)].into_iter()), "ImBatmann");
        assert_eq!(super::settle_i_l("luiegast", [("LUIEGAST", 3.0)].into_iter()), "luiegast");
        // No board read of the same spelling: left alone.
        assert_eq!(super::settle_i_l("Ilya", [("IGOR", 1.0)].into_iter()), "Ilya");
    }

    use super::*;

    use crate::session::{Event, EventStatus, Stats};
    use crate::types::Source;

    const BLUE: [u8; 3] = [32, 121, 158];
    const ORANGE: [u8; 3] = [213, 114, 28];
    const PINK: [u8; 3] = [200, 52, 132];

    fn kill(t: i64, k: &str, kc: [u8; 3], v: &str, vc: [u8; 3]) -> KillRec {
        KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), ..Default::default() }
    }
    fn row(name: &str, rgb: Option<[u8; 3]>, own: bool) -> RosterRow {
        RosterRow { name: name.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, id: None, console: None }
    }
    fn base() -> Match {
        Match {
            index: 1,
            label: "Match 1".into(),
            started_ms: 0,
            ended_ms: Some(600_000),
            end_kind: None,
            end_text: None,
            events: vec![],
            scoreboards: vec![],
            stats: Stats::default(),
            kills: vec![],
            roster_reads: vec![],
            chat: vec![],
            own_wipes: vec![],
            lobby: Lobby::default(),
            map: None,
            ..Default::default()
        }
    }
    fn scoreboard_read(t: i64) -> RosterRead {
        RosterRead {
            t_ms: t,
            rows: vec![
                row("EL-CASCADERO#2196", None, true),
                row("BIGHOLE#5084", Some([21, 146, 191]), false),
                row("SKILLEDATLAS#5348", Some([21, 146, 191]), false),
                row("MRH4Y#2331", Some([209, 117, 28]), false),
                row("LUCKY_7#2982", Some([209, 117, 28]), false),
                row("SOL1DSHAG_V_UHD#8990", Some([209, 117, 28]), false),
                row("RODARIUSMARCELL#3890", Some([211, 62, 157]), false),
                row("ICEBEAR#6911", Some([211, 62, 157]), false),
                row("GREATJOUDINI#3733", Some([211, 62, 157]), false),
            ],
            teams: vec![],
        }
    }

    /// The board at 60 s, with one death for "Lucky_7".
    fn one_death_read() -> RosterRead {
        let mut r = scoreboard_read(60_000);
        for row in &mut r.rows {
            row.stats.deaths = Some((row.name.starts_with("LUCKY_7")) as i64);
        }
        r
    }

    /// One row read twice, its killer misread the second time ("SkledAtls"):
    /// nobody goes down twice in five seconds without a revive.
    #[test]
    fn one_death_has_one_killer() {
        let shown = |kills: Vec<KillRec>| {
            let mut m = base();
            m.roster_reads = vec![scoreboard_read(1_000), one_death_read()];
            m.kills = kills;
            rebuild(&mut m, "El-Cascadero");
            m.kills.iter().filter(|k| !k.duplicate).map(|k| (k.t_ms, k.killer.clone().unwrap_or_default())).collect::<Vec<_>>()
        };
        let row = |t, by: &str| kill(t, by, BLUE, "Lucky_7", ORANGE);
        assert_eq!(shown(vec![row(20_000, "BigHole"), row(25_000, "SkledAtls")]), [(20_000, "BigHole".to_string())]);
        // A teammate's marker in front of the killer's name: the later read is right.
        assert_eq!(shown(vec![row(20_000, "BigHole SkilledAtlas"), row(25_000, "SkilledAtlas")]), [(25_000, "SkilledAtlas".to_string())]);
        // Picked up in between: two eliminations.
        let up = kill(23_000, "MrH4y", ORANGE, "Lucky_7", ORANGE);
        assert_eq!(shown(vec![row(20_000, "BigHole"), up, row(25_000, "SkledAtls")]).len(), 3);
        // Both read well: the victim may be the misread one, so both stay.
        assert_eq!(shown(vec![row(20_000, "BigHole"), row(25_000, "SkilledAtlas")]).len(), 2);
    }

    /// Part of a teammate's name read as a player of its own.
    #[test]
    fn a_piece_of_a_name_is_no_extra_teammate() {
        for (name, id) in [("ATLAS", None), ("ORB", Some("5348"))] {
            let mut m = base();
            let mut r = scoreboard_read(5_000);
            for row in &mut r.rows {
                row.id = row.name.rsplit_once('#').map(|(_, id)| id.to_string());
            }
            m.roster_reads.push(r.clone());
            let extra = r.rows.iter_mut().find(|r| r.name.starts_with("SKILLED")).unwrap();
            (extra.name, extra.id) = (name.into(), id.map(String::from));
            r.t_ms = 90_000;
            m.roster_reads.push(r);
            rebuild(&mut m, "El-Cascadero");
            let blue: Vec<&str> = m.lobby.players.iter().filter(|p| p.team.as_deref() == Some("blue")).map(|p| p.name.as_str()).collect();
            assert_eq!(blue.len(), 3, "{name}: {blue:?}");
        }
    }

    fn elim(id: u32, t: i64, read: &str) -> Event {
        Event { id, t_ms: t, kind: EventKind::Elim, detail: Some(read.into()), raw_detail: None, team: None, source: Source::Killfeed, confidence: 0.8, status: EventStatus::Unverified, weapon: None, range_start_ms: None, user_locked: false, user_who: None }
    }

    /// Real case (2026-12-24): two elims two seconds apart, one on each
    /// enemy team, and only the second one's row with your name on it. The
    /// first keeps the name and team it was read with.
    #[test]
    fn an_elims_name_is_not_taken_from_the_next_ones_row() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(5_000));
        m.events = vec![elim(1, 391_500, "ICEBÜAR"), elim(2, 393_500, "LUCKY_7")];
        m.kills.push(kill(393_500, "El-Cascadero", BLUE, "Lucky_7", ORANGE));
        rebuild(&mut m, "El-Cascadero");
        assert_eq!(m.events[0].team.as_deref(), Some("pink"), "{:?}", m.events[0]);
        assert_eq!(m.events[0].detail.as_deref().map(str::to_uppercase).as_deref(), Some("ICEBEAR"));
        assert_eq!((m.events[1].detail.as_deref(), m.events[1].team.as_deref()), (Some("Lucky_7"), Some("orange")));
    }

    /// Real case (2026-12-13): the elim's own row is read five seconds late,
    /// after the row of the next one, and in another team's colour.
    #[test]
    fn an_elims_own_row_beats_a_nearer_one() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(5_000));
        m.events = vec![elim(1, 391_500, "ICEBEAR"), elim(2, 392_500, "LUCKY_7")];
        m.kills.push(kill(392_500, "El-Cascadero", BLUE, "Lucky_7", ORANGE));
        m.kills.push(kill(396_800, "El-Cascadero", BLUE, "Icebear", ORANGE));
        rebuild(&mut m, "El-Cascadero");
        assert_eq!(m.events[0].detail.as_deref().map(str::to_uppercase).as_deref(), Some("ICEBEAR"), "{:?}", m.events[0]);
        assert_eq!(m.events[1].detail.as_deref(), Some("Lucky_7"));
    }

    /// Real case (2026-12-24): your row slid in half faded and read "ICl", a
    /// second later it ran into the row below (a teammate's name). The elim
    /// was read off that same row, so it's yours, once.
    #[test]
    fn your_elims_row_is_not_a_teammates() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(5_000));
        m.events = vec![Event { source: Source::Merged, ..elim(1, 391_500, "ICEBÜAR") }];
        m.kills.push(kill(391_500, "Bigh", BLUE, "icebüar", PINK));
        m.kills.push(kill(392_500, "SkilledAtlas", BLUE, "Icebear", PINK));
        // Theirs: the same player again later.
        m.kills.push(kill(420_000, "SkilledAtlas", BLUE, "Icebear", PINK));
        rebuild(&mut m, "El-Cascadero");
        let rows: Vec<(i64, &str, bool)> = m.kills.iter().filter(|k| !k.duplicate).map(|k| (k.t_ms, k.killer.as_deref().unwrap(), k.player_involved)).collect();
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows[0].0 == 391_500 && rows[0].1.eq_ignore_ascii_case("El-Cascadero") && rows[0].2, "{rows:?}");
        assert!(rows[1].0 == 420_000 && rows[1].1.eq_ignore_ascii_case("SkilledAtlas"), "{rows:?}");
    }

    /// A popup alone isn't read off a row, and with your own row there a
    /// teammate's is theirs.
    #[test]
    fn a_teammates_elim_next_to_yours_stays_theirs() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(5_000));
        m.events = vec![Event { source: Source::Popup, ..elim(1, 100_000, "ICEBEAR") }, elim(2, 200_000, "LUCKY_7")];
        m.kills.push(kill(100_000, "SkilledAtlas", BLUE, "Icebear", PINK));
        m.kills.push(kill(200_000, "El-Cascadero", BLUE, "Lucky_7", ORANGE));
        m.kills.push(kill(200_500, "SkilledAtlas", BLUE, "Lucky_7", ORANGE));
        rebuild(&mut m, "El-Cascadero");
        assert!(m.kills.iter().all(|k| !k.duplicate), "{:?}", m.kills);
        assert!(m.kills[0].killer.as_deref().unwrap().eq_ignore_ascii_case("SkilledAtlas"));
        assert!(m.kills[2].killer.as_deref().unwrap().eq_ignore_ascii_case("SkilledAtlas"));
    }

    /// Real case (2026-12-23): teammates' name markers drifted across one
    /// revive row, and it was read again as a revive by each of them.
    #[test]
    fn a_revive_row_with_markers_over_it_counts_once() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(5_000));
        m.kills.push(kill(362_400, "BigHole", BLUE, "SkilledAtlas", BLUE));
        m.kills.push(kill(366_100, "El-Cascad", BLUE, "BigHole Ski ledAtlas", BLUE));
        m.kills.push(kill(366_500, "El-Cascad'ENE BigHole", BLUE, "SkilledAtlas", BLUE));
        rebuild(&mut m, "El-Cascadero");
        let real: Vec<i64> = m.kills.iter().filter(|k| k.revive && !k.duplicate).map(|k| k.t_ms).collect();
        assert_eq!(real, vec![362_400], "{:?}", m.kills);
    }

    /// Eliminated in between, or a reviver read clearly: a revive of its own.
    #[test]
    fn two_revives_of_one_player_stay_two() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(5_000));
        m.kills.push(kill(100_000, "BigHole", BLUE, "SkilledAtlas", BLUE));
        m.kills.push(kill(104_000, "Lucky_7", ORANGE, "SkilledAtlas", BLUE));
        m.kills.push(kill(108_000, "El-Cascadero", BLUE, "SkilledAtlas", BLUE));
        m.kills.push(kill(200_000, "BigHole", BLUE, "SkilledAtlas", BLUE));
        m.kills.push(kill(205_000, "El-Cascadero", BLUE, "SkilledAtlas", BLUE));
        rebuild(&mut m, "El-Cascadero");
        let real: Vec<i64> = m.kills.iter().filter(|k| k.revive && !k.duplicate).map(|k| k.t_ms).collect();
        assert_eq!(real, vec![100_000, 108_000, 200_000, 205_000], "{:?}", m.kills);
    }

    /// Real case (2026-12-22): the last elimination's row was read five
    /// seconds late, after the row that says the team is out.
    #[test]
    fn a_wipe_is_no_later_than_its_row() {
        let mut m = base();
        let mut r = scoreboard_read(1_000);
        r.teams = vec![
            RosterTeam { name: Some("The Jet Setters".into()), rgb: Some(ORANGE), cash: Some(0) },
            RosterTeam { name: Some("The Overdogs".into()), rgb: Some([211, 62, 157]), cash: Some(0) },
        ];
        m.roster_reads.push(r);
        m.kills.push(kill(20_000, "Lucky_7", ORANGE, "Rodariusmarcell", PINK));
        m.kills.push(kill(22_000, "Lucky_7", ORANGE, "Icebear", PINK));
        m.kills.push(kill(27_000, "The Jet Setters", ORANGE, "The Overdogs", PINK));
        m.kills.push(kill(31_000, "Lucky_7", ORANGE, "Greatjoudini", PINK));
        m.kills.push(kill(33_000, "The Jet Setters", ORANGE, "The Overdogs", PINK));
        rebuild(&mut m, "El-Cascadero");
        let w: Vec<i64> = m.lobby.events.iter().filter(|e| e.kind == LobbyEventKind::Wipe).map(|e| e.t_ms).collect();
        assert_eq!(w, vec![27_000]);
    }

    /// Real case (2026-12-22): a teammate's revive of you, also read as a
    /// death by their hand. The false death must not make it a team kill.
    #[test]
    fn a_revive_misread_as_a_death_is_no_team_kill() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(5_000));
        let death = |source| Event { kind: EventKind::Death, source, ..elim(1, 100_500, "BIGHOLE") };
        m.kills.push(kill(100_000, "BigHole", BLUE, "El-Cascadero", BLUE));
        m.events = vec![death(Source::Killfeed)];
        rebuild(&mut m, "El-Cascadero");
        assert!(m.kills[0].revive && !m.kills[0].team_kill, "{:?}", m.kills[0]);
        // The death screen saw it: a real one.
        m.events = vec![death(Source::DeathScreen)];
        rebuild(&mut m, "El-Cascadero");
        assert!(m.kills[0].team_kill, "{:?}", m.kills[0]);
    }

    #[test]
    fn own_row_is_you_and_uncoloured_rows_add_nobody() {
        let mut m = base();
        let mut r = scoreboard_read(5_000);
        r.rows[0].name = "28,039.1_EL-CASCADE-RO".into();
        r.rows.push(row("YIKES", None, false));
        r.rows.push(row("SPACE NEXT SCOREBOARD", None, false));
        m.roster_reads.push(r);
        rebuild(&mut m, "El-Cascadero");
        let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(m.lobby.players.iter().filter(|p| p.is_player).count(), 1, "{names:?}");
        assert!(!names.iter().any(|n| n.contains("YIKES") || n.contains("SCOREBOARD")), "{names:?}");
        assert_eq!(names.len(), 9, "{names:?}");
    }

    /// Real cases (2026-12-01): the row reader split "ERIC_THE" at its
    /// underscore into tag ERIC and name THE (Kyoto), and kept only the
    /// "#2128" of "FRODO_O" behind a tag FRODO (Fangwai). The other reads of
    /// the row settle both.
    #[test]
    fn row_reader_tags_that_were_names() {
        let mut m = base();
        let mut a = scoreboard_read(5_000);
        a.rows[7].name = "THE".into();
        a.rows[7].tag = Some("ERIC".into());
        a.rows[7].cells = true;
        a.rows[4].name = "OT*2128".into();
        a.rows[4].tag = Some("FRODO".into());
        a.rows[4].cells = true;
        let mut b = scoreboard_read(60_000);
        b.rows[7].name = "ERIC_THE".into();
        b.rows[4].name = "FRODO_O".into();
        m.roster_reads = vec![a, b];
        m.kills.push(kill(70_000, "Frodo_O", ORANGE, "El-Cascadero", BLUE));
        m.kills.push(kill(90_000, "Frodo_O", ORANGE, "BIGHOLE", BLUE));
        rebuild(&mut m, "El-Cascadero");
        let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"ERIC_THE") && !names.contains(&"THE"), "{names:?}");
        assert!(names.iter().any(|n| n.starts_with("Frodo")) && !names.iter().any(|n| n.contains("2128")), "{names:?}");
        assert_eq!(names.len(), 9, "{names:?}");
    }

    /// Real cases (2026-12-01): a club tag glued on in front of a name
    /// ("ÖÖRASPHX", Skyway), and a row read as only its club tag ("BREEN",
    /// Kyoto) with the same E/A/D/R as the player's own row a second later.
    #[test]
    fn glued_tags_and_tag_only_rows_are_their_player() {
        assert!(crate::text::name_similarity("ÖÖRASPHX", "RASPHX") >= 0.72);
        let mut m = base();
        let stats = |e: i64, a: i64, d: i64, r: i64| ScoreRow { elims: Some(e), assists: Some(a), deaths: Some(d), revives: Some(r), ..Default::default() };
        let mut reads = Vec::new();
        for (t, name, st) in [(5_000, "ICEBEAR#6911", stats(1, 2, 1, 0)), (455_000, "BREEN.'", stats(4, 6, 2, 2)), (456_000, "ICEBEAR#6911", stats(4, 6, 2, 2)), (500_000, "BREEN", stats(5, 6, 2, 2)), (501_000, "ICEBEAR#6911", stats(5, 6, 2, 2))] {
            let mut r = scoreboard_read(t);
            r.rows[7].name = name.into();
            r.rows[7].stats = st;
            r.rows[3].name = if t == 455_000 { "ÖÖMRH4Y".into() } else { "MRH4Y#2331".into() };
            reads.push(r);
        }
        m.roster_reads = reads;
        rebuild(&mut m, "El-Cascadero");
        let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert!(!names.iter().any(|n| n.contains("BREEN") || n.contains("ÖÖ")), "{names:?}");
        assert_eq!(names.len(), 9, "{names:?}");
    }

    /// Real case (Kyoto, 2026-12-01): a pink row read twice as only its club
    /// tag ("BREEN"), never with the same numbers as anyone, while another
    /// read showed that tag in front of a teammate's name.
    #[test]
    fn a_tag_seen_in_front_of_a_teammate_is_nobody() {
        let mut m = base();
        let mut reads = vec![scoreboard_read(5_000), scoreboard_read(200_000)];
        for (r, name) in reads.iter_mut().zip(["BREEN.'", "29,250 BREEN"]) {
            r.rows[7].name = name.into();
        }
        let mut c = scoreboard_read(600_000);
        c.rows[7].name = "30,5N BREEV ICEBEAR".into();
        c.rows.push(row("ICEBEAR#6911", Some([211, 62, 157]), false));
        reads.push(c);
        reads.extend([400_000, 450_000, 500_000].map(scoreboard_read));
        m.roster_reads = reads;
        rebuild(&mut m, "El-Cascadero");
        let names: Vec<String> = m.lobby.players.iter().map(|p| format!("{} {:?} {} {:?}", p.name, p.team, p.confirmed, p.aliases)).collect();
        assert!(!names.iter().any(|n| n.starts_with("BREEN")), "{names:#?}");
    }

    #[test]
    fn two_names_run_together_in_the_killfeed_name_nobody() {
        let mut m = base();
        let mut r = scoreboard_read(5_000);
        r.rows[1].name = "EATFRONT".into();
        m.roster_reads.push(r);
        m.kills.push(kill(10_000, "LUCKY_7", ORANGE, "EATFRONT FizzySta", BLUE));
        m.kills.push(kill(20_000, "LUCKY_7", ORANGE, "EATFRONT FizzySta", BLUE));
        rebuild(&mut m, "El-Cascadero");
        assert!(m.lobby.players.iter().any(|p| p.name == "EATFRONT"), "{:?}", m.lobby.players.iter().map(|p| &p.name).collect::<Vec<_>>());
    }

    #[test]
    fn a_clipped_tag_read_as_a_name_is_its_player() {
        let mut m = base();
        let mut r = scoreboard_read(5_000);
        r.rows[7].name = "MINDLESSLYMAX".into();
        r.rows[7].tag = Some("4K1NZ".into());
        m.roster_reads.push(r);
        let mut r2 = scoreboard_read(9_000);
        r2.rows[7].name = "KIN".into();
        m.roster_reads.push(r2);
        rebuild(&mut m, "El-Cascadero");
        let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert!(!names.contains(&"KIN") && names.len() == 9, "{names:?}");
    }

    #[test]
    fn one_revive_row_read_three_ways_counts_once() {
        let mut m = base();
        // A teammate who left right after: never on a board read.
        m.kills.push(kill(10_000, "El-Cascadero", BLUE, "like-turtle-por", BLUE));
        m.kills.push(kill(10_340, "El-Cascadero", BLUE, "e-turtle- or", BLUE));
        m.kills.push(kill(16_700, "ascadero", BLUE, "like-nude-por", BLUE));
        // A different revive later is its own.
        m.kills.push(kill(40_000, "El-Cascadero", BLUE, "like-turtle-por", BLUE));
        rebuild(&mut m, "El-Cascadero");
        let real: Vec<i64> = m.kills.iter().filter(|k| k.revive && !k.duplicate).map(|k| k.t_ms).collect();
        assert_eq!(real, vec![10_000, 40_000]);
        assert!(loosely_same("like-nude-por", "e-turtle- or") || loosely_same("like-turtle-por", "like-nude-por"));
        assert!(!loosely_same("IntenseWeapon", "tiktok-lingtik"));
    }

    #[test]
    fn scoreboard_corrects_messy_killfeed_names() {
        let mut m = base();
        m.kills.push(kill(10_000, "El-Cascadero", BLUE, "LKky_7", ORANGE));
        // Before any scoreboard: the misread stands.
        rebuild(&mut m, "El-Cascadero");
        assert_eq!(m.kills[0].victim.as_deref(), Some("LKky_7"));
        // After a clean scoreboard read, the name is corrected (killfeed casing kept when exact).
        m.kills.push(kill(20_000, "Lucky_7", ORANGE, "Bighole", BLUE));
        m.roster_reads.push(scoreboard_read(30_000));
        rebuild(&mut m, "El-Cascadero");
        assert_eq!(m.kills[0].victim.as_deref(), Some("Lucky_7"));
        assert_eq!(m.kills[0].victim_team.as_deref(), Some("orange"));
        assert!(m.kills[0].player_involved && m.kills[0].team_involved);
        assert_eq!(m.lobby.teams.len(), 3);
        assert!(m.lobby.teams[0].own);
        let orange = m.lobby.teams.iter().find(|t| t.slot == "orange").unwrap();
        assert_eq!(orange.players.len(), 3);
        // A killfeed spelling with a misread glyph never names anyone.
        m.kills.push(kill(40_000, "Luck\u{2022}_7", ORANGE, "Bighole", BLUE));
        m.kills.push(kill(50_000, "Lucky\u{e9}7", ORANGE, "Bighole", BLUE));
        m.kills.push(kill(55_000, "Lucky\u{e9}7", ORANGE, "Bighole", BLUE));
        rebuild(&mut m, "El-Cascadero");
        assert_eq!(m.kills[0].victim.as_deref(), Some("Lucky_7"));
    }

    /// Club tags (Nozomi, 2026-11-30): the killfeed can read only a tag for
    /// the name, the board can glue a tag onto a name, and the killfeed's
    /// team-wipe rows drop "The".
    #[test]
    fn club_tags_and_short_team_names() {
        let mut m = base();
        let tagged = |name: &str, rgb: Option<[u8; 3]>, own: bool, tag: Option<&str>| RosterRow { tag: tag.map(String::from), ..row(name, rgb, own) };
        m.roster_reads.push(RosterRead {
            t_ms: 1_000,
            rows: vec![
                tagged("EL-CASCADERO", None, true, Some("FFOLK")),
                tagged("AGENT_BLACK00", Some(BLUE), false, Some("LRG")),
                tagged("IMPOSINGSNIPER", Some(BLUE), false, Some("DEEFM")),
                tagged("MAIP33N", Some(ORANGE), false, Some("NSERT")),
                tagged("FIRE", Some(ORANGE), false, Some("CALI6")),
                tagged("EPICPOINT", Some(PINK), false, None),
                tagged("PHAROAJ", Some(PINK), false, None),
                tagged("UOFLERCEHAT", Some(PINK), false, None),
            ],
            teams: vec![
                RosterTeam { name: Some("The High Notes".into()), rgb: Some(BLUE), cash: Some(0) },
                RosterTeam { name: Some("The Ultra-Rares".into()), rgb: Some(PINK), cash: Some(0) },
            ],
        });
        // Another read has the name in parts, behind the same tag.
        m.roster_reads.push(RosterRead { t_ms: 1_500, rows: vec![row("EL-CASCADERO", None, true), tagged("AGENT BLACK00", Some(BLUE), false, Some("LRG"))], teams: vec![] });
        // A later read caught only the tag box of Agent's row.
        m.roster_reads.push(RosterRead { t_ms: 2_000, rows: vec![row("EL-CASCADERO", None, true), row("LRG", Some(BLUE), false), row("IMPOSINGSNIPER", Some(BLUE), false)], teams: vec![] });
        m.kills.push(kill(10_000, "LRG", BLUE, "MaiP33n", ORANGE));
        m.kills.push(kill(20_000, "FierceHat", PINK, "ImposingSniper", BLUE));
        m.kills.push(kill(30_000, "Hi Notes", BLUE, "Ultra-Rares", PINK));
        rebuild(&mut m, "El-Cascadero");
        let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert!(!names.contains(&"LRG"), "{names:?}");
        let agent = m.lobby.players.iter().find(|p| p.tags.iter().any(|t| t == "LRG")).unwrap();
        assert_eq!(m.kills[0].killer.as_deref(), Some(agent.name.as_str()));
        assert!(names.contains(&"FierceHat"), "{names:?}");
        assert!(m.kills[2].team_wipe);
    }

    #[test]
    fn revive_detected_by_team_and_wipe_inferred() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.kills.push(kill(10_000, "SkilledAtlas", BLUE, "El-Cascadero", BLUE));
        m.kills.push(kill(20_000, "El-Cascadero", BLUE, "Rodariusmarcell", PINK));
        m.kills.push(kill(22_000, "Bighole", BLUE, "Icebear", PINK));
        m.kills.push(kill(25_000, "El-Cascadero", BLUE, "Greatjoudini", PINK));
        rebuild(&mut m, "El-Cascadero");
        assert!(m.kills[0].revive);
        let wipes: Vec<&LobbyEvent> = m.lobby.events.iter().filter(|e| e.kind == LobbyEventKind::Wipe).collect();
        assert_eq!(wipes.len(), 1, "{:?}", m.lobby.events);
        assert_eq!(wipes[0].team.as_deref(), Some("pink"));
        assert_eq!(wipes[0].by_team.as_deref(), Some("blue"));
    }

    #[test]
    fn post_match_summary_columns() {
        // The greyed summary has no revives column: deaths read as revives.
        // Points never go down (a short read lost a digit).
        let mut m = base();
        m.ended_ms = Some(300_000);
        let mut live = scoreboard_read(100_000);
        let st = |e, d, r, o| ScoreRow { elims: Some(e), deaths: Some(d), revives: r, objective: Some(o), ..Default::default() };
        live.rows[3].stats = st(5, 7, Some(2), 2200);
        let mut short = scoreboard_read(200_000);
        short.rows[3].stats = st(6, 1110, None, 200);
        let mut summary = scoreboard_read(320_000);
        for r in summary.rows.iter_mut().filter(|r| !r.own) {
            r.rgb = Some([45, 89, 110]);
        }
        summary.rows[3].stats = ScoreRow { elims: Some(7), revives: Some(9), objective: Some(1900), ..Default::default() };
        m.roster_reads = vec![live, short, summary];
        rebuild(&mut m, "El-Cascadero");
        let p = m.lobby.players.iter().find(|p| p.name.starts_with("MRH4Y")).unwrap();
        let s = p.stats.clone().unwrap();
        assert_eq!((s.elims, s.deaths, s.revives, s.objective), (Some(7), Some(9), Some(2), Some(2200)));
    }

    #[test]
    fn post_match_rows_read_cell_by_cell_keep_their_columns() {
        let mut m = base();
        m.ended_ms = Some(300_000);
        m.roster_reads.push(scoreboard_read(100_000));
        let mut post = scoreboard_read(320_000);
        for r in post.rows.iter_mut() {
            r.cells = true;
            if !r.own {
                r.rgb = Some([45, 89, 110]);
            }
        }
        post.rows[3].stats = ScoreRow { elims: Some(7), assists: Some(4), deaths: Some(9), revives: Some(2), objective: Some(1_900), ..Default::default() };
        m.roster_reads.push(post);
        rebuild(&mut m, "El-Cascadero");
        let p = m.lobby.players.iter().find(|p| p.name.starts_with("MRH4Y")).unwrap();
        let s = p.stats.clone().unwrap();
        assert_eq!((s.elims, s.deaths, s.revives, s.objective), (Some(7), Some(9), Some(2), Some(1_900)));
    }

    #[test]
    fn leavers_and_backfillers_stay_on_the_team() {
        // Quick Cash: ICEBEAR leaves pink and SKILLEDLUCK (a name close to
        // nobody) fills in; GREATJOUDINI's misread "GREATJOUDlNI" is one person.
        let mut m = base();
        for t in [10_000, 60_000, 90_000] {
            m.roster_reads.push(scoreboard_read(t));
        }
        m.chat.push(ChatRec { t_ms: 100_000, kind: ChatKind::Left, name_raw: "ICEBEAR".into() });
        m.chat.push(ChatRec { t_ms: 103_000, kind: ChatKind::Left, name_raw: "ICEBEAR".into() });
        for t in [200_000, 260_000, 320_000] {
            let mut r = scoreboard_read(t);
            r.rows.retain(|x| !x.name.starts_with("ICEBEAR"));
            r.rows.push(row("SKILLEDLUCK#1111", Some([211, 62, 157]), false));
            if t == 260_000 {
                for x in r.rows.iter_mut().filter(|x| x.name.starts_with("GREAT")) {
                    x.name = "GREATJOUDlNI#3733".into();
                }
            }
            m.roster_reads.push(r);
        }
        m.ended_ms = Some(400_000);
        rebuild(&mut m, "El-Cascadero");
        let pink = m.lobby.teams.iter().find(|t| t.slot == "pink").unwrap();
        assert_eq!(pink.players.len(), 4, "{:?}", pink.players);
        assert_eq!(pink.players.last().map(String::as_str), Some("ICEBEAR"), "leaver listed last");
        let ev = |k: LobbyEventKind| m.lobby.events.iter().filter(|e| e.kind == k).map(|e| e.player.clone().unwrap_or_default()).collect::<Vec<_>>();
        assert_eq!(ev(LobbyEventKind::Left), vec!["ICEBEAR"]);
        assert_eq!(ev(LobbyEventKind::Joined), vec!["SKILLEDLUCK"]);
    }

    const RED: [u8; 3] = [190, 11, 38];

    /// Two teams of eight, the other one red, as Point Break shows them.
    fn two_sides_read(t: i64) -> RosterRead {
        let blue = ["EL-CASCADERO#2196", "BIGHOLE#5084", "SKILLEDATLAS#5348", "WINDMILL#1001", "PAPERBOAT#1002", "TINROOF#1003", "GOLDFINCH#1004", "HARVESTER#1005"];
        let red = ["KZT4", "MRH4Y#2331", "LUCKY_7#2982", "RODARIUSMARCELL#3890", "ICEBEAR#6911", "GREATJOUDINI#3733", "VOLCANO#1006", "SNOWPLOUGH#1007"];
        let rows = blue.iter().map(|n| row(n, (*n != blue[0]).then_some(BLUE), *n == blue[0])).chain(red.iter().map(|n| row(n, Some(RED), false))).collect();
        RosterRead { t_ms: t, rows, teams: vec![] }
    }
    fn names_of<'a>(m: &'a Match, slot: &str) -> Vec<&'a str> {
        m.lobby.teams.iter().find(|t| t.slot == slot).map(|t| t.players.iter().map(String::as_str).collect()).unwrap_or_default()
    }

    /// Real case (Point Break, 2026-12-24): a player's board row only ever
    /// read as their club tag, so the tag stood in for them and the name the
    /// killfeed had, you eliminating them included, was dropped.
    #[test]
    fn a_tag_read_as_the_name_gives_way_to_the_killfeed_name() {
        let mut m = base();
        for t in [30_000, 200_000, 400_000] {
            let mut r = two_sides_read(t);
            r.rows[8].stats.elims = Some(t / 100_000);
            m.roster_reads.push(r);
        }
        for t in [80_000, 150_000, 250_000] {
            m.kills.push(kill(t, "Marble_Owl", RED, "WindMill", BLUE));
        }
        m.kills.push(kill(300_000, "El-Cascadero", BLUE, "Marble-Owl", RED));
        rebuild(&mut m, "El-Cascadero");
        let red = names_of(&m, "pink");
        assert_eq!(red.len(), 8, "{red:?}");
        assert!(red.contains(&"Marble_Owl") && !red.iter().any(|n| n.eq_ignore_ascii_case("KZT4")), "{red:?}");
        let p = m.lobby.players.iter().find(|p| p.name == "Marble_Owl").unwrap();
        assert!(p.confirmed && p.tags.contains(&"KZT4".to_string()) && p.stats.as_ref().unwrap().elims == Some(4));
        assert_eq!(m.kills.last().unwrap().victim.as_deref(), Some("Marble_Owl"));
    }

    /// Someone who left before the first board was read, and someone the
    /// board reader kept missing: the killfeed alone is enough, however many
    /// names the team already has. A name read once or twice isn't.
    #[test]
    fn killfeed_regulars_stay_on_a_full_team() {
        let mut m = base();
        for t in [300_000, 400_000, 500_000] {
            m.roster_reads.push(two_sides_read(t));
        }
        for t in [40_000, 70_000, 110_000, 160_000] {
            m.kills.push(kill(t, "Marble_Owl", BLUE, "Volcano", RED));
        }
        m.kills.push(kill(90_000, "Quickstep", BLUE, "Volcano", RED));
        m.chat.push(ChatRec { t_ms: 180_000, kind: ChatKind::Left, name_raw: "Quickstep".into() });
        // Junk: read twice, and one row read over and over.
        for t in [210_000, 260_000] {
            m.kills.push(kill(t, "xXjunkeryXx", BLUE, "Snowplough", RED));
        }
        for t in [330_000, 331_000, 332_000, 333_000] {
            m.kills.push(kill(t, "Dribblewick", BLUE, "Snowplough", RED));
        }
        rebuild(&mut m, "El-Cascadero");
        let blue = names_of(&m, "blue");
        assert_eq!(blue.len(), 10, "{blue:?}");
        assert!(blue.contains(&"Marble_Owl") && blue.contains(&"Quickstep"), "{blue:?}");
        assert!(m.lobby.players.iter().find(|p| p.name == "Quickstep").unwrap().left_ms == Some(180_000));
    }

    /// Red is only used where two teams play each other: text in a third
    /// colour ("Mode", "Cash") is no team there.
    #[test]
    fn red_opponents_mean_two_sides() {
        let mut m = base();
        for t in [30_000, 200_000, 400_000] {
            let mut r = two_sides_read(t);
            r.rows.push(row("MODE 3/3", Some(ORANGE), false));
            m.roster_reads.push(r);
        }
        rebuild(&mut m, "El-Cascadero");
        assert!(m.lobby.two_sides);
        assert_eq!(m.lobby.teams.iter().map(|t| t.slot.as_str()).collect::<Vec<_>>(), vec!["blue", "pink"]);
        let mut q = base();
        q.roster_reads.push(scoreboard_read(5_000));
        rebuild(&mut q, "El-Cascadero");
        assert!(!q.lobby.two_sides && q.lobby.teams.len() == 3);
    }

    /// A skipped row is no leaver: still in the killfeed later, or missing
    /// only from boards read in part.
    #[test]
    fn a_missed_row_is_nobody_leaving() {
        let mut m = base();
        for t in [30_000, 100_000, 200_000, 300_000, 400_000, 500_000] {
            let mut r = two_sides_read(t);
            r.rows.retain(|x| !(t > 150_000 && x.name.starts_with("WINDMILL")) && !(t > 150_000 && (x.name.starts_with("VOLCANO") || x.name.starts_with("SNOW") || x.name.starts_with("ICEBEAR"))));
            m.roster_reads.push(r);
        }
        m.kills.push(kill(450_000, "WindMill", BLUE, "Lucky_7", RED));
        rebuild(&mut m, "El-Cascadero");
        assert!(m.lobby.players.iter().all(|p| p.left_ms.is_none()), "{:?}", m.lobby.events);
    }

    /// Text the killfeed keeps repeating that is nobody: a piece of a
    /// teammate's name, a teammate's tag, the weather line, and one player
    /// again in the other team's colour.
    #[test]
    fn repeated_scraps_are_nobody() {
        let mut m = base();
        for t in [300_000, 400_000, 500_000] {
            let mut r = two_sides_read(t);
            r.rows[1].tag = Some("OWLS".into());
            m.roster_reads.push(r);
        }
        for t in [40_000, 70_000, 110_000, 160_000, 210_000] {
            m.kills.push(kill(t, "Marble_Fox", BLUE, "Volcano", RED));
            m.kills.push(kill(t + 1_000, "iusmarc", RED, "Goldfinch", BLUE));
            m.kills.push(kill(t + 2_000, "0wls", BLUE, "Volcano", RED));
            m.kills.push(kill(t + 3_000, "SANDSTORM", BLUE, "11:30AM", RED));
        }
        for t in [240_000, 260_000, 280_000, 310_000] {
            m.kills.push(kill(t, "Marble_Fox", RED, "Snowplough", RED));
        }
        rebuild(&mut m, "El-Cascadero");
        let (blue, red) = (names_of(&m, "blue"), names_of(&m, "pink"));
        assert_eq!((blue.len(), red.len()), (9, 8), "{blue:?} {red:?}");
        assert!(blue.contains(&"Marble_Fox"), "{blue:?}");
    }

    /// Real case (2026-12-23): the tag box read together with the name, on
    /// every board. The name was compared with the box still on, so nobody
    /// had seen them and they were folded into a teammate.
    #[test]
    fn a_tag_box_stuck_to_the_name_hides_nobody() {
        let mut m = base();
        for t in [30_000, 200_000, 400_000] {
            let mut r = two_sides_read(t);
            r.rows[3].name = "(FIFISJ]WINDMILL".into();
            r.rows.insert(8, row("LAMPLIGHTER#1008", Some(BLUE), false));
            m.roster_reads.push(r);
        }
        rebuild(&mut m, "El-Cascadero");
        let blue = names_of(&m, "blue");
        assert!(blue.len() == 9 && blue.contains(&"WINDMILL"), "{blue:?}");
    }

    /// Saved before logic 21: deaths in the revives column.
    #[test]
    fn saved_two_sided_rows_get_their_deaths_back() {
        let mut m = base();
        let mut r = two_sides_read(200_000);
        for (i, x) in r.rows.iter_mut().enumerate() {
            x.stats.revives = Some(i as i64);
            x.stats.deaths = (i % 2 == 0).then_some(i as i64);
        }
        m.roster_reads.push(r);
        repair_sides_columns(&mut m);
        assert!(m.roster_reads[0].rows.iter().enumerate().all(|(i, x)| x.stats.deaths == Some(i as i64) && x.stats.revives.is_none()));
        // Rows read in the right columns stay as they are.
        for x in &mut m.roster_reads[0].rows {
            x.stats.revives = Some(1);
            x.stats.deaths = Some(4);
        }
        repair_sides_columns(&mut m);
        assert!(m.roster_reads[0].rows.iter().all(|x| x.stats.revives == Some(1)));
        assert_eq!(names_of(&m, "pink").len(), 0);
    }

    /// Real case (2026-12-23): two names run together in one killfeed read
    /// made the first a "tag", and everyone it named a scrap of it.
    #[test]
    fn names_run_together_make_no_tag() {
        let mut m = base();
        for t in [300_000, 400_000, 500_000] {
            let mut r = two_sides_read(t);
            r.rows.retain(|x| !x.name.starts_with("PAPERBOAT"));
            m.roster_reads.push(r);
        }
        for t in [40_000, 70_000, 110_000, 160_000, 210_000] {
            m.kills.push(kill(t, "PaperBoat", BLUE, "Volcano", RED));
            m.kills.push(kill(t + 2_000, "Moth5", BLUE, "Snowplough", RED));
        }
        m.kills.push(kill(250_000, "PaperBoat WindMill", BLUE, "Volcano", RED));
        m.kills.push(kill(260_000, "Moth WindMill", BLUE, "Volcano", RED));
        // Read twice, with places open: not enough on a team of eight.
        for t in [120_000, 220_000] {
            m.kills.push(kill(t, "Yxtr", BLUE, "Volcano", RED));
        }
        rebuild(&mut m, "El-Cascadero");
        let blue = names_of(&m, "blue");
        assert!(blue.contains(&"PaperBoat") && blue.contains(&"Moth5") && blue.len() == 9, "{blue:?}");
    }

    /// Real case (2026-12-23): a player called "You", in over a hundred
    /// killfeed rows and never on a board read. Three letters read a few
    /// times are a scrap.
    #[test]
    fn a_short_name_needs_more_rows() {
        let mut m = base();
        m.roster_reads.push(two_sides_read(500_000));
        for i in 0..10 {
            m.kills.push(kill(30_000 + i * 20_000, "Kip", BLUE, "Volcano", RED));
        }
        for i in 0..5 {
            m.kills.push(kill(250_000 + i * 20_000, "uvu", BLUE, "Volcano", RED));
        }
        rebuild(&mut m, "El-Cascadero");
        let blue = names_of(&m, "blue");
        assert!(blue.contains(&"Kip") && blue.len() == 9, "{blue:?}");
    }

    #[test]
    fn misread_revives_are_dropped() {
        // Fangwai: one real revive (you on a teammate) read several ways as
        // the row faded in, plus a "revived you" while you were alive.
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.kills.push(kill(42_000, "FFOLK El- asca ero", BLUE, "Bighole", BLUE));
        m.kills.push(kill(43_000, "FFOL", BLUE, "Cascadero", BLUE));
        m.kills.push(kill(49_000, "El-Cascadero", BLUE, "Bighole", BLUE));
        // A death, then picked up by a teammate whose name didn't read.
        m.events.push(Event { id: 1, t_ms: 113_000, kind: EventKind::Death, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.9, status: EventStatus::Confirmed, weapon: None, range_start_ms: None, user_locked: false, user_who: None });
        m.kills.push(kill(119_000, "sca", BLUE, "scader", BLUE));
        rebuild(&mut m, "El-Cascadero");
        let shown: Vec<(i64, &str, &str)> = m.kills.iter().filter(|k| !k.duplicate).map(|k| (k.t_ms, k.killer.as_deref().unwrap_or(""), k.victim.as_deref().unwrap_or(""))).collect();
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert_eq!(shown[0], (42_000, "El-Cascadero", "Bighole"));
        assert_eq!((shown[1].0, shown[1].2), (119_000, "El-Cascadero"));
    }

    #[test]
    fn teammate_can_eliminate_you() {
        // Galaxy Estates, 2026-12-19: a teammate's gas. The death screen
        // names them and their row follows a second later; that row is the
        // kill, not a revive. A later pick-up by the same teammate still is.
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.events.push(Event { id: 1, t_ms: 100_000, kind: EventKind::Death, detail: Some("BIGHOLE".into()), raw_detail: Some("BIGHOLE".into()), team: None, source: Source::DeathScreen, confidence: 0.8, status: EventStatus::Confirmed, weapon: None, range_start_ms: None, user_locked: false, user_who: None });
        m.kills.push(kill(101_000, "Bighole", BLUE, "El-Cascadero", BLUE));
        m.events.push(Event { id: 2, t_ms: 200_000, kind: EventKind::Death, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.9, status: EventStatus::Confirmed, weapon: None, range_start_ms: None, user_locked: false, user_who: None });
        m.kills.push(kill(208_000, "Bighole", BLUE, "El-Cascadero", BLUE));
        rebuild(&mut m, "El-Cascadero");
        let tk = m.kills.iter().find(|k| k.t_ms == 101_000).unwrap();
        assert!(tk.team_kill && !tk.revive, "{tk:?}");
        let rv = m.kills.iter().find(|k| k.t_ms == 208_000).unwrap();
        assert!(rv.revive && !rv.team_kill, "{rv:?}");
        let d = &m.events[0];
        assert_eq!((d.detail.as_deref(), d.team.as_deref()), (Some("Bighole"), Some(OWN_SLOT)));
        let blue = m.lobby.teams.iter().find(|t| t.own).unwrap();
        assert_eq!((blue.kills, blue.deaths), (0, 1));
    }

    #[test]
    fn no_wipe_when_deaths_are_spread_out() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.kills.push(kill(20_000, "El-Cascadero", BLUE, "Rodariusmarcell", PINK));
        m.kills.push(kill(60_000, "Bighole", BLUE, "Icebear", PINK));
        m.kills.push(kill(100_000, "El-Cascadero", BLUE, "Greatjoudini", PINK));
        rebuild(&mut m, "El-Cascadero");
        assert!(m.lobby.events.iter().all(|e| e.kind != LobbyEventKind::Wipe));
    }

    #[test]
    fn leaver_from_scoreboard_and_chat() {
        let mut m = base();
        for t in [10_000, 60_000] {
            m.roster_reads.push(scoreboard_read(t));
        }
        for t in [120_000, 180_000, 240_000] {
            let mut r = scoreboard_read(t);
            r.rows.retain(|x| !x.name.starts_with("ICEBEAR"));
            m.roster_reads.push(r);
        }
        rebuild(&mut m, "El-Cascadero");
        let left: Vec<&LobbyEvent> = m.lobby.events.iter().filter(|e| e.kind == LobbyEventKind::Left).collect();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].player.as_deref(), Some("ICEBEAR"));
        assert_eq!(left[0].t_ms, 120_000);
        // Chat gives the precise time and replaces the scoreboard guess.
        m.chat.push(ChatRec { t_ms: 95_000, kind: ChatKind::Left, name_raw: "Icebear".into() });
        rebuild(&mut m, "El-Cascadero");
        let left: Vec<&LobbyEvent> = m.lobby.events.iter().filter(|e| e.kind == LobbyEventKind::Left).collect();
        assert_eq!(left.len(), 1);
        assert_eq!((left[0].t_ms, left[0].source.as_str()), (95_000, "chat"));
    }

    #[test]
    fn popup_elim_gets_victim_from_killfeed() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.events.push(Event { id: 1, t_ms: 50_000, kind: EventKind::Elim, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Unverified, weapon: None, range_start_ms: None, user_locked: false, user_who: None });
        m.kills.push(kill(52_000, "El-Cascadero", BLUE, "Lucky_7", ORANGE));
        rebuild(&mut m, "El-Cascadero");
        assert_eq!(m.events[0].detail.as_deref(), Some("Lucky_7"));
        assert_eq!(m.events[0].team.as_deref(), Some("orange"));
    }

    /// Galaxy ranked, 2026-12-02: purple's label never read on the board
    /// ("THESHOCK&AWE"); its team-wipe row in the killfeed names it.
    #[test]
    fn a_team_unnamed_on_the_board_takes_its_wipe_row_name() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.kills.push(KillRec { t_ms: 300_000, killer_raw: "The Shock Awe".into(), victim_raw: "The Overdogs".into(), killer_rgb: Some([151, 69, 252]), victim_rgb: Some([0, 140, 196]), ..Default::default() });
        m.roster_reads[0].rows.push(row("TURBO", Some([140, 82, 214]), false));
        rebuild(&mut m, "El-Cascadero");
        assert_eq!(m.lobby.teams.iter().find(|t| t.slot == "purple").and_then(|t| t.name.as_deref()), Some("The Shock & Awe"));
    }

    /// Galaxy ranked, 2026-12-02: the third pink row read twice as only its
    /// club tag box, "(CFIJ$]". It names nobody; the team stays three.
    #[test]
    fn a_tag_box_alone_is_no_player() {
        assert_eq!(super::tag_box_only("(CFIJ$]").as_deref(), Some("CFIJ"));
        assert_eq!(super::tag_box_only("[LRG]").as_deref(), Some("LRG"));
        assert_eq!(super::tag_box_only("[LRG] AGENT"), None);
        assert_eq!(super::tag_box_only("CFIJ"), None);
        let mut m = base();
        let mut r = scoreboard_read(1_000);
        r.rows.push(row("(CFIJ$]", Some([211, 62, 157]), false));
        m.roster_reads.push(r);
        rebuild(&mut m, "El-Cascadero");
        assert!(!m.lobby.players.iter().any(|p| norm_alnum(&p.name).contains("CFIJ")), "{:?}", m.lobby.players.iter().map(|p| &p.name).collect::<Vec<_>>());
        assert_eq!(m.lobby.teams.iter().find(|t| t.slot == "pink").map(|t| t.players.len()), Some(3));
    }

    /// A name the user gave while watching stands over every read, and
    /// handing it back lets the reads name it again.
    #[test]
    fn a_name_given_by_hand_stands() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.events.push(Event { id: 1, t_ms: 50_000, kind: EventKind::Elim, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Unverified, weapon: None, range_start_ms: None, user_locked: true, user_who: Some("ICEBEAR".into()) });
        m.kills.push(kill(52_000, "El-Cascadero", BLUE, "Lucky_7", ORANGE));
        rebuild(&mut m, "El-Cascadero");
        assert_eq!((m.events[0].detail.as_deref(), m.events[0].team.as_deref()), (Some("ICEBEAR"), Some("pink")));
        m.events[0].user_who = None;
        rebuild(&mut m, "El-Cascadero");
        assert_eq!(m.events[0].detail.as_deref(), Some("Lucky_7"));
    }

    #[test]
    fn killfeed_team_wipe_row_becomes_a_wipe() {
        let mut m = base();
        let mut r = scoreboard_read(1_000);
        r.teams = vec![
            RosterTeam { name: Some("The Jet Setters".into()), rgb: Some([21, 146, 191]), cash: Some(0) },
            RosterTeam { name: Some("The Overdogs".into()), rgb: Some([211, 62, 157]), cash: Some(0) },
        ];
        m.roster_reads.push(r);
        m.kills.push(kill(50_000, "te Jet Setters", BLUE, "The Overdogs", PINK));
        rebuild(&mut m, "El-Cascadero");
        rebuild(&mut m, "El-Cascadero"); // rebuilding must not lose evidence
        assert!(m.kills.iter().all(|k| k.team_wipe));
        assert!(m.lobby.players.iter().all(|p| !p.name.to_uppercase().contains("OVERDOGS")));
        let w: Vec<&LobbyEvent> = m.lobby.events.iter().filter(|e| e.kind == LobbyEventKind::Wipe).collect();
        assert_eq!(w.len(), 1);
        assert_eq!((w[0].team.as_deref(), w[0].by_team.as_deref()), (Some("pink"), Some("blue")));
    }

    #[test]
    fn a_wipe_row_goes_to_the_team_named_most_alike() {
        let mut m = base();
        let mut r = scoreboard_read(1_000);
        r.teams = vec![
            RosterTeam { name: Some("The Powerhouses".into()), rgb: Some([240, 110, 0]), cash: Some(0) },
            RosterTeam { name: Some("The Jet Setters".into()), rgb: Some([21, 146, 191]), cash: Some(0) },
            RosterTeam { name: Some("The Overdogs".into()), rgb: Some([211, 62, 157]), cash: Some(0) },
        ];
        m.roster_reads.push(r);
        m.kills.push(kill(50_000, "The Jet Setters", BLUE, "The Overdogs", ORANGE));
        rebuild(&mut m, "El-Cascadero");
        let w = m.lobby.events.iter().find(|e| e.kind == LobbyEventKind::Wipe).unwrap();
        assert_eq!((w.team.as_deref(), w.by_team.as_deref()), (Some("pink"), Some("blue")));
    }

    #[test]
    fn slots_from_real_colours() {
        assert_eq!(slot_for(BLUE), Some("blue"));
        assert_eq!(slot_for(ORANGE), Some("orange"));
        assert_eq!(slot_for(PINK), Some("pink"));
        assert_eq!(slot_for([140, 82, 214]), Some("purple"));
        assert_eq!(slot_for([200, 200, 200]), None);
    }
}

/// How far apart two rows of one elimination can be: a row's time in the feed.
const SAME_DEATH_MS: i64 = 8_000;
/// How long one killfeed row stays up: a second revive row by the same
/// reviver of a similar name within this is the same row read again.
const REVIVE_ROW_MS: i64 = 10_000;

/// A new row slides and fades in for this long: read then, its killer can be
/// unreadable or the row below's.
const ROW_SETTLES_MS: i64 = 2_000;

/// `words` read together are `name`, or the end of it ("ole" for BigHole).
fn is_name_or_end(words: &[&str], name: &str) -> bool {
    let (w, n) = (norm_alnum(&words.concat()).to_lowercase(), norm_alnum(name).to_lowercase());
    let (wl, nl) = (w.chars().count(), n.chars().count());
    wl >= 2 && wl <= nl + 2 && (name_similarity(&w, &n) >= 0.72 || (wl >= 3.min(nl.saturating_sub(1)) && n.ends_with(&w)))
}

/// The last word or two of a read are `name`, or the end of it.
fn ends_with_name(raw: &str, name: &str) -> bool {
    let ws: Vec<&str> = raw.split_whitespace().collect();
    (1..=2.min(ws.len())).any(|n| is_name_or_end(&ws[ws.len() - n..], name))
}

/// A row that ends in "`by` > `who`", wherever its read was split, and
/// couldn't as well be by the player it was taken for.
fn row_ends_with(k: &KillRec, by: &str, who: &str) -> bool {
    let row = format!("{} {}", k.killer_raw, k.victim_raw);
    let ws: Vec<&str> = row.split_whitespace().collect();
    (1..=2.min(ws.len())).any(|n| is_name_or_end(&ws[ws.len() - n..], who) && {
        let left = ws[..ws.len() - n].join(" ");
        ends_with_name(&left, by) && !k.killer.as_deref().is_some_and(|t| t != by && ends_with_name(&left, t))
    })
}

/// Two OCR spellings that may be one name: similar, or sharing a run of four
/// or more letters/digits.
fn loosely_same(a: &str, b: &str) -> bool {
    let (a, b) = (norm_alnum(a).to_lowercase(), norm_alnum(b).to_lowercase());
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if name_similarity(&a, &b) >= 0.6 {
        return true;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut best = 0;
    let mut prev = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        let mut cur = vec![0usize; b.len() + 1];
        for j in 1..=b.len() {
            if a[i - 1] == b[j - 1] {
                cur[j] = prev[j - 1] + 1;
                best = best.max(cur[j]);
            }
        }
        prev = cur;
    }
    best >= 4
}
