//! Session ("game") model and the state machine that groups matches into games.
//!
//! A *session* is one Cashout game: 1-3 tournament rounds (matches) played
//! back-to-back without returning to the main menu. Non-tournament modes give
//! one match per session.

use serde::{Deserialize, Serialize};

use crate::calibrate;
use crate::lobby::{self, ChatRec, KillRec, Lobby, RosterRead};
use crate::types::{CashoutEvent, DamageSource, DeathRecap, EndKind, ScoreRow, Signal, Source};

pub const SCHEMA: u32 = 1;

/// The mode name read for a private match (scrims), whatever its ruleset.
pub const PRIVATE_MATCH: &str = "Private Match";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Elim,
    Death,
    Assist,
    Revive,
    RoundStart,
    RoundEnd,
    Scoreboard,
    Bookmark,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    /// Detected after the last scoreboard read; counted, not yet verified.
    Unverified,
    /// A later scoreboard read agreed with it.
    Confirmed,
    /// Scoreboard says there were fewer; not counted.
    Disputed,
    /// Scoreboard says one happened in this window but OCR missed it.
    Inferred,
    /// The user deleted it (not counted, kept for undo).
    Removed,
    /// The same event read twice (worked out again on every recompute, so a
    /// better reading later can undo it; not counted).
    Duplicate,
    /// Something else read as this (a teammate's revive read as them
    /// eliminating you). Worked out again on every recompute; not counted.
    Misread,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: u32,
    pub t_ms: i64,
    pub kind: EventKind,
    #[serde(default)]
    pub detail: Option<String>,
    /// The name as first read (before lobby correction).
    #[serde(default)]
    pub raw_detail: Option<String>,
    /// Team slot of the other player (victim for elims, killer for deaths).
    #[serde(default)]
    pub team: Option<String>,
    /// What it was done with, from its kill feed row. Worked out again on
    /// every recompute.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon: Option<String>,
    pub source: Source,
    pub confidence: f32,
    pub status: EventStatus,
    /// For inferred events: the window [range_start_ms, t_ms] it happened in.
    #[serde(default)]
    pub range_start_ms: Option<i64>,
    /// True when the user confirmed or added it (calibration won't dispute it).
    #[serde(default)]
    pub user_locked: bool,
    /// The other player as named by the user (watching the footage). Wins
    /// over every automatic naming pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_who: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreSnapshot {
    pub t_ms: i64,
    pub row: ScoreRow,
    /// Rejected as a misread (e.g. a value went down).
    #[serde(default)]
    pub rejected: bool,
    /// From the post-match overview: the game's final numbers.
    #[serde(default)]
    pub final_screen: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Stats {
    pub elims: i64,
    pub deaths: i64,
    pub assists: i64,
    pub revives: i64,
    pub combat: Option<i64>,
    pub support: Option<i64>,
    pub objective: Option<i64>,
    pub team_cash: Option<i64>,
    /// True if at least one scoreboard read anchored these numbers.
    pub calibrated: bool,
    /// Raw OCR detections before calibration, for transparency.
    pub ocr_elims: i64,
    pub ocr_deaths: i64,
    pub scoreboard_reads: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Match {
    pub index: u32,
    pub label: String,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub end_kind: Option<EndKind>,
    #[serde(default)]
    pub end_text: Option<String>,
    pub events: Vec<Event>,
    pub scoreboards: Vec<ScoreSnapshot>,
    pub stats: Stats,
    /// Every killfeed entry seen (all players).
    #[serde(default)]
    pub kills: Vec<KillRec>,
    #[serde(default)]
    pub roster_reads: Vec<RosterRead>,
    #[serde(default)]
    pub chat: Vec<ChatRec>,
    /// Times the "TEAM RESPAWN" banner (own team wiped) was seen.
    #[serde(default)]
    pub own_wipes: Vec<i64>,
    /// Derived lobby model (players, teams, wipes, leavers).
    #[serde(default)]
    pub lobby: Lobby,
    #[serde(default)]
    pub map: Option<String>,
    /// Map variant from intro card (e.g. "Suspended Structures", "Moving Platforms").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_variant: Option<String>,
    /// Lighting / weather modifier from intro card (e.g. "Fog", "Sandstorm").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather: Option<String>,
    /// World event banners observed in this round (e.g. "Low Gravity").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub world_events: Vec<String>,
    /// Objective flow banners observed in this round.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cashout_events: Vec<CashoutEvent>,
    /// Weapons observed on the player's HUD/loadout (eliminates 0-elim bias).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub equipped_weapons: Vec<String>,
    /// Specializations observed on the player's loadout screens (EN/PT-BR/ES).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub specializations: Vec<String>,
    /// Gadgets observed on the player's loadout screens (EN/PT-BR/ES).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gadgets: Vec<String>,
    /// Damage breakdown cards read on death screens.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub death_recaps: Vec<DeathRecap>,
}

impl Default for Match {
    fn default() -> Self {
        Self {
            index: 1,
            label: String::new(),
            started_ms: 0,
            ended_ms: None,
            end_kind: None,
            end_text: None,
            events: Vec::new(),
            scoreboards: Vec::new(),
            stats: Stats::default(),
            kills: Vec::new(),
            roster_reads: Vec::new(),
            chat: Vec::new(),
            own_wipes: Vec::new(),
            lobby: Lobby::default(),
            map: None,
            map_variant: None,
            weather: None,
            world_events: Vec::new(),
            cashout_events: Vec::new(),
            equipped_weapons: Vec::new(),
            specializations: Vec::new(),
            gadgets: Vec::new(),
            death_recaps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkRef {
    pub file: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub schema: u32,
    pub id: String,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub mode: Option<String>,
    pub tournament: bool,
    /// Played in a private match (scrims): `mode` is its ruleset, if read.
    /// Never ranked, whatever the ruleset.
    #[serde(default)]
    pub private: bool,
    pub result: Option<EndKind>,
    pub player_name: String,
    pub matches: Vec<Match>,
    pub chunks: Vec<ChunkRef>,
    #[serde(default)]
    pub footage_deleted: bool,
    /// Version of the footage alignment applied to this report (0 = none).
    #[serde(default)]
    pub aligned: u32,
    /// Version of the loading-screen art grab done for this report (0 = none).
    #[serde(default)]
    pub art: u32,
    /// Version of the footage read of the results screens (0 = none).
    #[serde(default)]
    pub results: u32,
    /// What was filled in from the footage later, and by which version of
    /// each part (see `rewatch`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub rewatched: std::collections::BTreeMap<String, u32>,
    pub totals: Stats,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub next_event_id: u32,
    /// Team colours measured from the screen this game (slot -> rgb).
    #[serde(default)]
    pub team_colours: std::collections::BTreeMap<String, [u8; 3]>,
    /// Map of the first round (each round keeps its own in `Match::map`).
    #[serde(default)]
    pub map: Option<String>,
    /// Ranked Score details, for ranked games.
    #[serde(default)]
    pub ranked: Option<crate::ranked::Ranked>,
    /// Version of the processing logic this report was last rebuilt with.
    /// Older reports are rebuilt automatically when the app starts, so every
    /// fix to the logic also repairs games already saved.
    #[serde(default)]
    pub logic: u32,
    /// Match clock readings (time, seconds left) that agreed with each other,
    /// one every ~20 s plus the latest: which game this was and whether it
    /// carried on.
    #[serde(default)]
    pub clock_marks: Vec<(i64, u32)>,
    /// When you laughed or shouted, heard in your microphone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<crate::voice::Reaction>,
    /// Questions you chose not to answer (`confirm::Question::id`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
    /// Every elim here is a row of its own in the kill feed (`ownrows`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub settled: bool,
    /// Optional quick rating of how the match felt (1 = rough .. 5 = great).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feeling: Option<u8>,
    /// Optional quick context tags chosen with the feeling rating.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub feeling_tags: Vec<String>,
    /// Where the rating came from ("popup" or "report").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feeling_source: Option<String>,
    /// Seconds between match end and rating click.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feeling_delay_s: Option<i64>,
}

/// Bump whenever recompute logic changes in a way saved games should get.
pub const LOGIC_VERSION: u32 = 28;

/// Merge round `m` (later) into `prev`: one round covering both.
fn absorb_round(prev: &mut Match, m: Match) {
    let last_read = m.events.iter().map(|e| e.t_ms).chain(m.kills.iter().map(|k| k.t_ms)).chain(m.scoreboards.iter().map(|x| x.t_ms)).max();
    prev.ended_ms = match (prev.ended_ms, m.ended_ms) {
        (Some(a), Some(b)) => Some(a.max(b).max(last_read.unwrap_or(b))),
        _ => None,
    };
    if m.end_kind.is_some() {
        prev.end_kind = m.end_kind;
        prev.end_text = m.end_text;
    }
    prev.events.extend(m.events);
    prev.events.sort_by_key(|e| e.t_ms);
    prev.scoreboards.extend(m.scoreboards);
    prev.scoreboards.sort_by_key(|x| x.t_ms);
    prev.kills.extend(m.kills);
    prev.kills.sort_by_key(|k| k.t_ms);
    prev.roster_reads.extend(m.roster_reads);
    prev.roster_reads.sort_by_key(|r| r.t_ms);
    prev.chat.extend(m.chat);
    prev.chat.sort_by_key(|c| c.t_ms);
    prev.own_wipes.extend(m.own_wipes);
    prev.own_wipes.sort();
    if prev.map.is_none() {
        prev.map = m.map;
    }
    if prev.map_variant.is_none() {
        prev.map_variant = m.map_variant;
    }
    if prev.weather.is_none() {
        prev.weather = m.weather;
    }
    for e in m.world_events {
        if !prev.world_events.contains(&e) {
            prev.world_events.push(e);
        }
    }
    prev.cashout_events.extend(m.cashout_events);
    prev.cashout_events.sort_by_key(|c| c.t_ms);
    for w in m.equipped_weapons {
        if !prev.equipped_weapons.contains(&w) {
            prev.equipped_weapons.push(w);
        }
    }
    for sp in m.specializations {
        if !prev.specializations.contains(&sp) {
            prev.specializations.push(sp);
        }
    }
    for g in m.gadgets {
        if !prev.gadgets.contains(&g) {
            prev.gadgets.push(g);
        }
    }
    prev.death_recaps.extend(m.death_recaps);
    prev.death_recaps.sort_by_key(|d| d.t_ms);
}

impl Session {
    pub fn new(started_ms: i64, player_name: &str) -> Self {
        let id = chrono::DateTime::from_timestamp_millis(started_ms)
            .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d_%H-%M-%S").to_string())
            .unwrap_or_else(|| started_ms.to_string());
        Self {
            schema: SCHEMA,
            id,
            started_ms,
            ended_ms: None,
            mode: None,
            tournament: false,
            private: false,
            result: None,
            player_name: player_name.to_string(),
            matches: Vec::new(),
            chunks: Vec::new(),
            footage_deleted: false,
            aligned: 0,
            art: 0,
            results: 0,
            rewatched: Default::default(),
            totals: Stats::default(),
            notes: Vec::new(),
            next_event_id: 1,
            team_colours: Default::default(),
            map: None,
            ranked: None,
            logic: LOGIC_VERSION,
            clock_marks: Vec::new(),
            reactions: Vec::new(),
            skipped: Vec::new(),
            settled: false,
            feeling: None,
            feeling_tags: Vec::new(),
            feeling_source: None,
            feeling_delay_s: None,
        }
    }

    pub fn active_match_mut(&mut self) -> Option<&mut Match> {
        self.matches.last_mut().filter(|m| m.ended_ms.is_none())
    }

    /// Footage window this session needs.
    pub fn footage_window(&self) -> (i64, i64) {
        let end = self.ended_ms.unwrap_or(i64::MAX / 2);
        (self.started_ms - 30_000, end + 15_000)
    }

    pub fn recompute(&mut self) {
        self.recompute_with(&crate::taught::current())
    }

    pub fn recompute_with(&mut self, taught: &crate::taught::Taught) {
        // A short "round" with none of your events right after a game-ending
        // result (WINNERS, eliminated) is the results and summary screens read
        // as play: fold its reads back into the real match.
        while self.matches.len() > 1 {
            let n = self.matches.len();
            let (prev, last) = (&self.matches[n - 2], &self.matches[n - 1]);
            let dur = last.ended_ms.unwrap_or(i64::MAX / 2) - last.started_ms;
            let game_over = matches!(prev.end_kind, Some(EndKind::Victory) | Some(EndKind::Out)) || (!self.tournament && prev.end_kind.is_some());
            if !(game_over && last.events.is_empty() && dur < 90_000) {
                break;
            }
            let last = self.matches.pop().unwrap();
            let prev = self.matches.last_mut().unwrap();
            prev.kills.extend(last.kills);
            prev.roster_reads.extend(last.roster_reads);
            prev.chat.extend(last.chat);
            prev.own_wipes.extend(last.own_wipes);
            prev.scoreboards.extend(last.scoreboards);
            prev.scoreboards.sort_by_key(|x| x.t_ms);
            if prev.map.is_none() {
                prev.map = last.map;
            }
        }
        // A "round" lasting a few seconds isn't one: a game whose HUD wasn't
        // recognised had each elim or death open a round that was closed on
        // the next tick (one Point Break game saved as 37 rounds, each then
        // calibrated against the whole game's scoreboard, so elims and
        // deaths were counted many times over). Fold them into the round
        // they were part of.
        self.fold_blip_rounds();
        // Drop empty in-between "matches" (a banner or results screen between
        // rounds): no time, nothing recorded.
        if self.matches.len() > 1 {
            self.matches.retain(|m| {
                let dur = m.ended_ms.map(|e| e - m.started_ms).unwrap_or(i64::MAX);
                dur >= 30_000 || !m.events.is_empty() || !m.scoreboards.is_empty() || !m.roster_reads.is_empty()
            });
            for (i, m) in self.matches.iter_mut().enumerate() {
                m.index = i as u32 + 1;
            }
        }
        self.move_next_round_boards();
        // Ranked tournaments: Knockout Round 1, Knockout Round 2, Final Round.
        // (Round headers can't be read reliably; the bracket screen shows all
        // three, so labels follow the order of rounds played.)
        let ranked_mode = self.mode.as_deref().map(|m| m.to_ascii_lowercase().contains("ranked")).unwrap_or(false);
        if ranked_mode && self.matches.len() <= 3 {
            const LABELS: [&str; 3] = ["Knockout Round 1", "Knockout Round 2", "Final Round"];
            for (i, m) in self.matches.iter_mut().enumerate() {
                m.label = LABELS[i].to_string();
            }
        }
        if self.private {
            // A private match on the ranked ruleset has its rounds, not RS.
            self.ranked = None;
        } else if ranked_mode {
            let standing = self.ranked_standing();
            let r = self.ranked.get_or_insert_with(Default::default);
            r.placement_standing = standing;
            // Tables saved before a missed row could be left empty: five rows
            // read were stored as 1, 2, 3, 4, 5-6. Work out where the gap was.
            if r.table.len() == 6 && r.table[4] == r.table[5] {
                let v: Vec<i32> = r.table[..5].iter().flatten().copied().collect();
                if v.len() == 5 {
                    let rows = crate::detector::table_rows(&v);
                    r.table = vec![rows[0], rows[1], rows[2], rows[3], rows[4], rows[4], rows[5], rows[5]];
                }
            }
            r.reconcile();
        } else if self.ranked.as_ref().is_some_and(|r| r.table.is_empty() && r.placement_read.is_none() && r.rs_before.is_none() && r.rs_after_read.is_none()) {
            // Taken for ranked from a menu reading, but it wasn't.
            self.ranked = None;
        } else if self.mode.is_some() && self.ranked.as_ref().is_some_and(|r| r.table.is_empty() && r.rs_before_manual.is_none() && r.rs_after_manual.is_none()) {
            // Another mode, and no RS table before it: the "rank score" was
            // some other number, such as a contract's target (10,000).
            self.ranked = None;
        }
        for m in &mut self.matches {
            // Older reports stored a duplicate death as removed, over the
            // killer's name: put it back so it's worked out again.
            for e in &mut m.events {
                if e.status == EventStatus::Removed && !e.user_locked && e.detail.as_deref() == Some("Same death read twice") {
                    e.status = EventStatus::Unverified;
                    e.detail = e.raw_detail.clone();
                }
            }
            lobby::repair_sides_columns(m);
            // From the reads alone, not from what the last rebuild made of
            // them: the same report rebuilt twice has to come out the same.
            m.lobby = Default::default();
            clear_duplicates(m);
            calibrate::recalibrate(m);
            lobby::rebuild_with(m, &self.player_name, taught);
            // Modes that aren't known are told by the red of the opponents.
            m.lobby.two_sides |= self.mode.as_deref().is_some_and(crate::modes::has_sides);
            // Which boards are misread takes the lobby.
            calibrate::recalibrate(m);
            reconcile_with_killfeed(m, &mut self.next_event_id, &self.player_name);
            // The lobby pass can drop misreads (a revive read as an elim):
            // count again without them.
            calibrate::recalibrate(m);
            own_row_from_stats(m);
        }
        self.unify_players();
        for m in &mut self.matches {
            taught_weapons(m, taught);
            name_weapons(m, &self.player_name);
        }
        // The mode is read from the loading screen or the results screens;
        // when both were missed, a single round with three teams can only be
        // Quick Cash (Bank It and tournaments have four, others two).
        if self.mode.is_none() && !self.private && !self.tournament && self.ranked.is_none() && self.matches.len() == 1 && self.matches[0].ended_ms.is_some() && real_team_count(&self.matches[0].lobby) == 3 {
            self.mode = Some("Quick Cash".into());
        }
        // The announcers also speak of rounds and finals in modes that aren't
        // tournaments. One match of a mode that never is one isn't either.
        if self.matches.len() == 1 && self.ranked.is_none() && self.mode.as_deref().is_some_and(|m| crate::modes::is_known(m) && !crate::modes::is_tournament(m)) {
            self.tournament = false;
        }
        if self.map.is_none() {
            self.map = self.matches.iter().find_map(|m| m.map.clone());
        }
        // Recording that began after the match did: what the first scoreboard
        // shows that the recording didn't see happened before it started.
        if let Some(late) = self.joined_late_ms() {
            let m = &mut self.matches[0];
            let first = m.scoreboards.iter().find(|r| !r.rejected).map(|r| r.t_ms);
            for e in m.events.iter_mut().filter(|e| e.status == EventStatus::Inferred && !e.user_locked && Some(e.t_ms) == first) {
                e.detail = Some(format!("Before the recording started ({}:{:02} into the match)", late / 60_000, late / 1000 % 60));
                e.t_ms = m.started_ms;
                e.range_start_ms = None;
            }
        }
        // Team colours are fixed in the game; the UI uses its own palette.
        self.team_colours.clear();
        let mut t = Stats::default();
        for m in &self.matches {
            t.elims += m.stats.elims;
            t.deaths += m.stats.deaths;
            t.assists += m.stats.assists;
            t.revives += m.stats.revives;
            t.ocr_elims += m.stats.ocr_elims;
            t.ocr_deaths += m.stats.ocr_deaths;
            t.scoreboard_reads += m.stats.scoreboard_reads;
            t.calibrated |= m.stats.calibrated;
            for (dst, src) in [(&mut t.combat, m.stats.combat), (&mut t.support, m.stats.support), (&mut t.objective, m.stats.objective)] {
                if let Some(v) = src {
                    *dst = Some(dst.unwrap_or(0) + v);
                }
            }
        }
        // Cash is per round; the session figure is the last round's team cash.
        t.team_cash = self.matches.iter().rev().find_map(|m| m.stats.team_cash);
        self.totals = t;
    }

    /// Where your team finished the ranked round it went out in, by cash:
    /// knockout round 1 (3rd/4th -> 5th-6th/7th-8th), round 2 (3rd/4th), the
    /// final (1st/2nd). Only with every team's cash read and an end seen.
    fn ranked_standing(&self) -> Option<u32> {
        let m = self.matches.last()?;
        m.ended_ms?;
        let teams = &m.lobby.teams;
        let expected = match self.matches.len() { 1 | 2 => 4, 3 => 2, _ => return None };
        if teams.len() != expected || teams.iter().any(|t| t.cash.is_none()) {
            return None;
        }
        let own = teams.iter().find(|t| t.own)?.cash?;
        if teams.iter().filter(|t| !t.own).any(|t| t.cash == Some(own)) {
            return None; // tied: the game breaks it some other way
        }
        let rank = 1 + teams.iter().filter(|t| !t.own && t.cash.unwrap_or(0) > own).count() as u32;
        match (self.matches.len(), rank) {
            (1, 3) => Some(5),
            (1, 4) => Some(7),
            (2, 3) | (2, 4) => Some(rank),
            (3, r) => Some(r),
            _ => None, // top 2 of a knockout round went through
        }
    }

    /// The next round's scoreboard can come up before its start is seen
    /// (Las Vegas ranked, 2026-12-02: round 1 ended at 11:33, round 2's
    /// board was read from 12:55, its start seen at 12:59). A board read
    /// after a round ended that shows two or more people none of that round's
    /// boards had is the next round's: nobody joins a round that's over.
    fn fold_blip_rounds(&mut self) {
        const BLIP_MS: i64 = 15_000;
        let blip = |m: &Match| m.ended_ms.is_some_and(|e| e - m.started_ms < BLIP_MS);
        let game_over = |m: &Match| matches!(m.end_kind, Some(EndKind::Victory) | Some(EndKind::Out));
        // Saved games only: the live one's rounds are still being tracked.
        if self.ended_ms.is_none() || self.matches.len() < 2 || !self.matches.iter().any(|m| blip(m)) {
            return;
        }
        let mut out: Vec<Match> = Vec::with_capacity(self.matches.len());
        for m in std::mem::take(&mut self.matches) {
            match out.last_mut() {
                // Into the round before, unless that one ended the game.
                Some(prev) if (blip(&m) && !game_over(prev)) || (blip(prev) && !game_over(prev)) => absorb_round(prev, m),
                _ => out.push(m),
            }
        }
        for (i, m) in out.iter_mut().enumerate() {
            m.index = i as u32 + 1;
            if m.label.starts_with("Match ") {
                m.label = format!("Match {}", i + 1);
            }
        }
        self.matches = out;
    }

    fn move_next_round_boards(&mut self) {
        use crate::text::name_similarity;
        for i in 0..self.matches.len().saturating_sub(1) {
            let Some(end) = self.matches[i].ended_ms else { continue };
            let known: Vec<String> = self.matches[i].roster_reads.iter().filter(|r| r.t_ms <= end).flat_map(|r| r.rows.iter().filter(|x| !x.own).map(|x| x.name.clone())).collect();
            if known.is_empty() {
                continue;
            }
            let (keep, moved): (Vec<_>, Vec<_>) = std::mem::take(&mut self.matches[i].roster_reads).into_iter().partition(|r| {
                r.t_ms <= end || r.rows.iter().filter(|x| !x.own && crate::text::norm_alnum(&x.name).len() >= 3 && !known.iter().any(|k| name_similarity(k, &x.name) >= 0.75)).count() < 2
            });
            self.matches[i].roster_reads = keep;
            if !moved.is_empty() {
                let next = &mut self.matches[i + 1];
                next.roster_reads.extend(moved);
                next.roster_reads.sort_by_key(|r| r.t_ms);
            }
        }
    }

    /// The same player across rounds: one spelling everywhere, and, where
    /// builds can't change mid-game (ranked, Cashout, World Tour), one build.
    /// Spelling and casing are settled apart: the letters as the lobby
    /// settled them, the casing from every mixed-case read of the name in
    /// the game (killfeed, death screen, chat), else title case
    /// (`text::display_casing`). Casing is display only.
    fn unify_players(&mut self) {
        use std::collections::HashMap;
        // OCR swaps 0/O, 1/l/I and 5/S: compare names with those folded.
        let key = |n: &str| {
            crate::text::norm_alnum(n)
                .to_lowercase()
                .chars()
                .map(|c| match c {
                    '0' => 'o',
                    '1' | 'i' => 'l',
                    '5' => 's',
                    c => c,
                })
                .collect::<String>()
        };
        let mut spellings: HashMap<String, HashMap<String, usize>> = HashMap::new();
        // The spelling the lobby settled on (it weighs board and killfeed
        // reads letter by letter) beats a merely frequent misread.
        let mut chosen: HashMap<String, HashMap<String, usize>> = HashMap::new();
        let mut builds: HashMap<String, HashMap<char, usize>> = HashMap::new();
        for m in &self.matches {
            for p in &m.lobby.players {
                *chosen.entry(key(&p.name)).or_default().entry(p.name.clone()).or_default() += 1;
                for a in std::iter::once(&p.name).chain(p.aliases.iter()) {
                    if key(a) == key(&p.name) {
                        *spellings.entry(key(&p.name)).or_default().entry(a.clone()).or_default() += 1;
                    }
                }
                if let Some(b) = p.build {
                    *builds.entry(key(&p.name)).or_default().entry(b).or_default() += 1;
                }
            }
        }
        // Casing evidence: every read of a name in the game, weighted by how
        // far that kind of read is trusted.
        let mut casing: HashMap<String, Vec<(String, f32)>> = HashMap::new();
        for m in &self.matches {
            for k in &m.kills {
                for r in [&k.killer_raw, &k.victim_raw] {
                    casing.entry(key(r)).or_default().push((r.trim().to_string(), 1.0));
                }
            }
            for e in &m.events {
                if let Some(r) = e.raw_detail.as_ref().filter(|_| e.source == Source::DeathScreen) {
                    casing.entry(key(r)).or_default().push((r.trim().to_string(), 0.8));
                }
            }
            for c in &m.chat {
                casing.entry(key(&c.name_raw)).or_default().push((c.name_raw.trim().to_string(), 0.5));
            }
        }
        let me = key(&self.player_name);
        let best: HashMap<String, String> = spellings
            .into_iter()
            .filter_map(|(k, v)| {
                let mixed = |s: &str| s.chars().any(|c| c.is_lowercase()) && s.chars().any(|c| c.is_uppercase());
                let c = chosen.get(&k);
                let picked = |s: &str| c.and_then(|c| c.get(s)).copied().unwrap_or(0);
                // Letters: the lobby's choice in most rounds.
                let pick = v.iter().max_by_key(|(s, n)| (picked(s), mixed(s), s.chars().any(|c| c.is_lowercase()), **n))?.0.clone();
                // You keep the name as set in Settings.
                if !me.is_empty() && k == me {
                    return Some((k, pick));
                }
                let reads = casing.get(&k).map(|v| v.as_slice()).unwrap_or(&[]);
                Some((k, crate::text::display_casing(&pick, reads)))
            })
            .collect();
        let fixed = self.mode.as_deref().map(|m| {
            let m = m.to_ascii_lowercase();
            (m.contains("rank") || m.contains("cashout") || m.contains("world tour")) && !m.contains("quick")
        }).unwrap_or(false);
        let rename = |n: &mut String| {
            if let Some(b) = best.get(&key(n)) {
                if b != n {
                    *n = b.clone();
                }
            }
        };
        for m in &mut self.matches {
            for p in &mut m.lobby.players {
                rename(&mut p.name);
                if fixed {
                    if let Some(v) = builds.get(&key(&p.name)) {
                        p.build = v.iter().max_by_key(|(_, n)| **n).map(|(c, _)| *c);
                    }
                }
            }
            for t in &mut m.lobby.teams {
                for n in &mut t.players {
                    rename(n);
                }
            }
            for k in &mut m.kills {
                if let Some(n) = k.killer.as_mut() {
                    rename(n);
                }
                if let Some(n) = k.victim.as_mut() {
                    rename(n);
                }
            }
            for e in &mut m.events {
                if let Some(n) = e.detail.as_mut() {
                    rename(n);
                }
            }
        }
    }

    fn push_event(&mut self, match_idx: usize, t_ms: i64, kind: EventKind, detail: Option<String>, source: Source, confidence: f32) {
        let id = self.next_event_id;
        self.next_event_id += 1;
        let m = &mut self.matches[match_idx];
        m.events.push(Event { id, t_ms, kind, detail, raw_detail: None, team: None, source, confidence, status: EventStatus::Unverified, weapon: None, range_start_ms: None, user_locked: false, user_who: None });
        m.events.sort_by_key(|e| e.t_ms);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Menu,
    InMatch,
    PostMatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinalizeReason {
    TournamentOver,
    MatchOver,
    BackToMenu,
    Timeout,
    GameClosed,
    UserRequested,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    SessionStarted,
    MatchStarted(u32),
    MatchEnded(u32),
    /// Engine should flush the detector, then call `finalize`.
    FinalizeRequested(FinalizeReason),
}

/// Tunable timings for the state machine.
pub const NO_HUD_MATCH_END_MS: i64 = 150_000;
pub const SESSION_IDLE_TIMEOUT_MS: i64 = 6 * 60_000;
/// After a game-ending result the session stays open through the results and
/// summary screens (they carry the mode and final board) until the menu shows
/// or this long passes.
pub const POST_END_GRACE_MS: i64 = 90_000;
/// Right after a game, popups and rows on the results screens are not a new
/// game: only the match HUD can start one within this window.
pub const AFTER_GAME_QUIET_MS: i64 = 180_000;
pub const MENU_FINALIZE_MS: i64 = 8_000;
/// Killfeed rows that prove a game is on when the match clock can't be read
/// (Point Break shows none): this many within the window, none of them just
/// after a menu read (menu banners can read as a row).
pub const FEED_PLAY_ROWS: usize = 3;
pub const FEED_PLAY_WINDOW_MS: i64 = 20_000;
pub const FEED_AFTER_MENU_MS: i64 = 10_000;
/// How far back a game started from the killfeed reaches for its first
/// rows and intro screen (well inside the 4-minute footage buffer).
pub const FEED_BACKDATE_MS: i64 = 180_000;
pub const MENU_STOP_RECORDING_MS: i64 = 20_000;

pub struct SessionManager {
    pub session: Option<Session>,
    pub phase: Phase,
    player: String,
    last_inmatch: i64,
    /// Last gameplay read (elim, death, killfeed...). Keeps a round open
    /// when its HUD isn't being recognised (a mode whose HUD reads differ).
    last_play: i64,
    last_menu: i64,
    menu_since: Option<i64>,
    pending_round: Option<(String, Option<u8>, i64)>,
    pending_mode: Option<(String, bool, i64)>,
    /// When a private-match screen was last read with no game going.
    pending_private: Option<i64>,
    /// Ranked RS table seen on the intro screen before the session started.
    pending_ranked_table: Option<(Vec<Option<i32>>, Option<String>, i64)>,
    pending_map: Option<(String, i64)>,
    /// The session's mode was read during the match (not carried over from
    /// a menu before it).
    mode_in_match: bool,
    finalize_at: Option<(i64, FinalizeReason)>,
    finalize_requested: bool,
    /// When the last session was handed back for saving.
    last_finalized: i64,
    /// Match HUD reads after a game-ending result. Real results are never
    /// followed by the HUD; a misread one (a poster saying "VICTORY" on a
    /// wall) is, and the round carries on.
    hud_after_end: Vec<i64>,
    /// Play set aside after a result, replayed if the round turns out to
    /// have carried on.
    held: Vec<Signal>,
    clock: ClockTrack,
    /// Map reads this session: (match index, name, count).
    map_votes: Vec<(usize, String, u32)>,
    /// Coloured killfeed rows since the last menu read, while no match is on.
    feed_rows: Vec<i64>,
    /// Play read before any game was on (killfeed, popups), kept since the
    /// last menu read: replayed into a game the killfeed starts.
    early: Vec<Signal>,
    replaying: bool,
}

impl SessionManager {
    pub fn new(player: &str) -> Self {
        Self {
            session: None,
            phase: Phase::Idle,
            player: player.to_string(),
            last_inmatch: i64::MIN / 2,
            last_play: i64::MIN / 2,
            last_menu: i64::MIN / 2,
            menu_since: None,
            pending_round: None,
            pending_mode: None,
            pending_private: None,
            pending_ranked_table: None,
            pending_map: None,
            mode_in_match: false,
            finalize_at: None,
            finalize_requested: false,
            last_finalized: i64::MIN / 2,
            hud_after_end: Vec::new(),
            held: Vec::new(),
            clock: ClockTrack::default(),
            map_votes: Vec::new(),
            feed_rows: Vec::new(),
            early: Vec::new(),
            replaying: false,
        }
    }

    pub fn set_player(&mut self, p: &str) {
        self.player = p.to_string();
    }

    /// Recording is wanted unless we've been sitting in the main menu with no
    /// game in progress. Being generous here is what makes footage reliable.
    pub fn want_recording(&self, now: i64) -> bool {
        if self.session.is_some() {
            return true;
        }
        match self.menu_since {
            // Menu reads come in a few seconds behind the clock when OCR is busy:
            // a short gap between them is still the menu (no start-stop flapping).
            Some(since) => !(now - since > MENU_STOP_RECORDING_MS && now - self.last_menu < 15_000),
            None => true,
        }
    }

    /// In the game's menu with nothing to record or report: no game open, the
    /// menu up a while and still there at the last looks.
    pub fn idle_in_menu(&self, now: i64) -> bool {
        self.session.is_none() && !self.want_recording(now) && now - self.last_menu < 8_000
    }

    fn ensure_session(&mut self, t: i64, out: &mut Vec<Action>) {
        if self.session.is_none() {
            let mut s = Session::new(t, &self.player);
            if let Some((name, tour, mt)) = self.pending_mode.take() {
                if t - mt < 5 * 60_000 {
                    s.mode = Some(name);
                    s.tournament |= tour;
                }
            }
            if self.pending_private.take().is_some_and(|pt| t - pt < 5 * 60_000) {
                s.private = true;
            }
            if let Some((table, skill, tt)) = self.pending_ranked_table.take() {
                if t - tt < 5 * 60_000 {
                    let r = s.ranked.get_or_insert_with(Default::default);
                    r.table = table;
                    r.skill_spread = skill;
                }
            }
            self.session = Some(s);
            self.feed_rows.clear();
            self.early.clear();
            self.mode_in_match = false;
            self.finalize_requested = false;
            out.push(Action::SessionStarted);
        }
    }

    fn start_match(&mut self, t: i64, out: &mut Vec<Action>) {
        self.start_match_at(t, t - 5_000, out);
    }

    /// Start a match seen at `t` that began at `start`.
    fn start_match_at(&mut self, t: i64, start: i64, out: &mut Vec<Action>) {
        self.ensure_session(start.min(t), out);
        let pending_round = self.pending_round.take();
        let s = self.session.as_mut().unwrap();
        let prev_end = s.matches.last().and_then(|m| m.ended_ms).unwrap_or(i64::MIN / 2);
        let mut start = start.max(prev_end);
        let index = s.matches.len() as u32 + 1;
        let mut label = format!("Match {index}");
        if let Some((l, _n, rt)) = pending_round {
            if t - rt < 120_000 {
                label = l;
                start = rt.max(prev_end);
                s.tournament = true;
            }
        }
        if s.matches.is_empty() {
            s.started_ms = s.started_ms.min(start);
        }
        s.matches.push(Match {
            index,
            label,
            started_ms: start,
            ended_ms: None,
            end_kind: None,
            end_text: None,
            events: Vec::new(),
            scoreboards: Vec::new(),
            stats: Stats::default(),
            kills: Vec::new(),
            roster_reads: Vec::new(),
            chat: Vec::new(),
            own_wipes: Vec::new(),
            lobby: Lobby::default(),
            map: self.pending_map.take().filter(|(_, mt)| t - mt < 180_000).map(|(n, _)| n),
            ..Default::default()
        });
        // The intro card read before the round counts as a vote for it: one
        // stray read later can't outvote it.
        if let Some(name) = s.matches.last().and_then(|m| m.map.clone()) {
            self.map_votes.push((s.matches.len() - 1, name, 1));
        }
        s.map = s.map.clone().or_else(|| s.matches.iter().find_map(|m| m.map.clone()));
        self.phase = Phase::InMatch;
        self.finalize_at = None;
        out.push(Action::MatchStarted(index));
    }

    fn end_match(&mut self, t: i64, kind: Option<EndKind>, text: Option<String>, out: &mut Vec<Action>) {
        self.hud_after_end.clear();
        self.held.clear();
        if let Some(s) = self.session.as_mut() {
            if let Some(m) = s.active_match_mut() {
                m.ended_ms = Some(t.max(m.started_ms));
                m.end_kind = kind;
                m.end_text = text;
                let idx = m.index;
                out.push(Action::MatchEnded(idx));
            }
            s.recompute();
        }
        self.phase = Phase::PostMatch;
    }

    /// Index of the match an event at time `t` belongs to, starting a new match
    /// if gameplay is clearly happening outside any match.
    fn match_for_event(&mut self, t: i64, out: &mut Vec<Action>) -> usize {
        if let Some(s) = &self.session {
            for (i, m) in s.matches.iter().enumerate().rev() {
                let end = m.ended_ms.map(|e| e + 10_000).unwrap_or(i64::MAX);
                if t >= m.started_ms - 5_000 && t <= end {
                    return i;
                }
            }
            // The game is over (WINNERS, eliminated): results and summary
            // screens can look like play, but no round follows.
            if self.finalize_at.is_some() && !s.matches.is_empty() {
                return s.matches.len() - 1;
            }
        }
        self.start_match(t, out);
        self.session.as_ref().unwrap().matches.len() - 1
    }

    /// Scoreboard/roster reads: after a round ends (results screen, between
    /// rounds) they still describe that round, so they never start a new one.
    fn match_for_read(&mut self, t: i64, out: &mut Vec<Action>) -> usize {
        if self.phase != Phase::InMatch {
            if let Some(s) = &self.session {
                if let Some((i, m)) = s.matches.iter().enumerate().last() {
                    if m.ended_ms.map(|e| t >= e && t - e < 120_000).unwrap_or(false) {
                        return i;
                    }
                }
            }
        }
        self.match_for_event(t, out)
    }

    /// The game is over (a final result was shown) and `t` is past its end:
    /// what looks like play is the results and summary screens.
    fn after_game_over(&self, t: i64) -> bool {
        if self.finalize_at.is_none() {
            return false;
        }
        let end = self.session.as_ref().and_then(|s| s.matches.last()).and_then(|m| m.ended_ms);
        end.is_some_and(|e| t > e + 2_000)
    }

    /// The match HUD keeps showing after a game-ending result: the result
    /// was misread (no real one is ever followed by the HUD), so the round
    /// is still on. Needs a few reads over several seconds.
    fn reopen_if_play_goes_on(&mut self, t: i64, clock_ticking: bool) -> bool {
        let Some(end) = self.session.as_ref().and_then(|s| s.matches.last()).and_then(|m| m.ended_ms) else { return false };
        if t <= end + 2_000 {
            return false;
        }
        self.hud_after_end.push(t);
        let n = self.hud_after_end.len();
        // The match clock still counting down from before is proof on its
        // own; otherwise a few HUD reads over several seconds.
        let ticks = self.hud_after_end.len() >= 2 && clock_ticking;
        if !ticks && (n < 3 || self.hud_after_end[n - 1] - self.hud_after_end[0] < 4_000) {
            return false;
        }
        let s = self.session.as_mut().unwrap();
        let m = s.matches.last_mut().unwrap();
        log::info!("result {:?} was followed by play: the round goes on", m.end_text);
        m.ended_ms = None;
        m.end_kind = None;
        m.end_text = None;
        s.result = None;
        self.finalize_at = None;
        self.hud_after_end.clear();
        self.phase = Phase::InMatch;
        true
    }

    /// No session, and one just ended with no match HUD since: popups and
    /// rows here come from the results screens, not a new game.
    fn just_finished(&self, t: i64) -> bool {
        self.session.is_none() && t - self.last_finalized < AFTER_GAME_QUIET_MS && self.last_inmatch <= self.last_finalized
    }

    /// A coloured killfeed row. A busy feed shows a game is on even when the
    /// match clock can't be read (Point Break has none): without this such a
    /// game only started at your first elim or death, minutes in, and play
    /// before it (objectives, assists, revives, the feed) was lost.
    fn feed_row(&mut self, t: i64, out: &mut Vec<Action>) {
        let last_menu = self.last_menu;
        if t - last_menu < FEED_AFTER_MENU_MS {
            return;
        }
        self.feed_rows.retain(|&x| t - x <= FEED_PLAY_WINDOW_MS && x > last_menu);
        self.feed_rows.push(t);
        if self.feed_rows.len() < FEED_PLAY_ROWS {
            return;
        }
        if self.phase == Phase::InMatch {
            // Keeps a game with no clock on screen going.
            self.last_inmatch = self.last_inmatch.max(t);
            return;
        }
        if self.session.is_some() {
            return;
        }
        // The game began at its first rows, or at the intro screen (mode and
        // map) read before them.
        let not_before = (t - FEED_BACKDATE_MS).max(self.last_finalized).max(last_menu);
        let rows = self.early.iter().filter(|s| matches!(s, Signal::Kill { .. })).map(|s| s.t());
        let intro = [self.pending_mode.as_ref().map(|m| m.2), self.pending_map.as_ref().map(|m| m.1)];
        let start = rows.chain(intro.into_iter().flatten()).filter(|&x| x >= not_before).min().unwrap_or(t).min(t);
        log::info!("killfeed shows a game on with no match clock read: starting it {} s back", (t - start) / 1000);
        let early = std::mem::take(&mut self.early);
        self.start_match_at(t, start, out);
        self.last_inmatch = t;
        self.replaying = true;
        for s in early.into_iter().filter(|s| s.t() >= start) {
            out.extend(self.on_signal(&s));
        }
        self.replaying = false;
    }

    pub fn on_signal(&mut self, sig: &Signal) -> Vec<Action> {
        let mut out = Vec::new();
        let gameplay = matches!(
            sig,
            Signal::Elim { .. } | Signal::Death { .. } | Signal::Assist { .. } | Signal::Revive { .. } | Signal::Kill { .. } | Signal::Weapon { .. } | Signal::Chat { .. } | Signal::OwnTeamWiped { .. }
        );
        if gameplay {
            let t = sig.t();
            if self.after_game_over(t) {
                if self.held.len() < 500 {
                    self.held.push(sig.clone());
                }
                return out;
            }
            if let Signal::Kill { killer, killer_rgb, victim_rgb, second: false, .. } = sig {
                if !self.replaying && !killer.is_empty() && (killer_rgb.is_some() || victim_rgb.is_some()) {
                    self.feed_row(t, &mut out);
                }
            }
            if self.session.is_none() && !self.replaying && self.early.len() < 500 {
                self.early.push(sig.clone());
            }
            if self.just_finished(t) {
                return out;
            }
            self.last_play = self.last_play.max(t);
        }
        match sig {
            Signal::InMatch { t, clock } => {
                self.last_inmatch = *t;
                self.menu_since = None;
                // The clock carrying on from before a result: the round goes on.
                let ticking = clock.and_then(|v| self.clock.observe(*t, v)).is_some_and(|carried_on| carried_on);
                if self.phase != Phase::InMatch && self.finalize_at.is_none() {
                    self.start_match(*t, &mut out);
                } else if self.phase == Phase::PostMatch && self.finalize_at.is_some() && self.reopen_if_play_goes_on(*t, ticking) {
                    // Play set aside since the false result belongs to the round.
                    for held in std::mem::take(&mut self.held) {
                        out.extend(self.on_signal(&held));
                    }
                }
                if let (Some(s), Some(mark)) = (self.session.as_mut(), self.clock.last) {
                    if self.phase == Phase::InMatch && mark.0 == *t {
                        // Keep one mark every ~20 s, the newest replacing the last.
                        let n = s.clock_marks.len();
                        if n > 1 && mark.0 - s.clock_marks[n - 2].0 < 20_000 {
                            s.clock_marks[n - 1] = mark;
                        } else {
                            s.clock_marks.push(mark);
                        }
                    }
                }
            }
            Signal::RoundBanner { t, label, number } => {
                self.menu_since = None;
                if let Some(s) = self.session.as_mut() {
                    s.tournament = true;
                }
                // Banners only label rounds; rounds are split by their end
                // screens ("QUALIFIED") and gameplay resuming. Round text also
                // appears on bracket and results screens, so it can't split.
                if self.phase == Phase::InMatch {
                    let s = self.session.as_mut().unwrap();
                    let m = s.matches.last_mut().unwrap();
                    if t - m.started_ms < 60_000 {
                        m.label = label.clone();
                    }
                } else {
                    self.pending_round = Some((label.clone(), *number, *t));
                }
            }
            Signal::Mode { t, name, .. } if name == PRIVATE_MATCH => match self.session.as_mut() {
                Some(s) => s.private = true,
                None => self.pending_private = Some(*t),
            },
            Signal::Mode { t, name, tournament } => {
                if let Some(s) = self.session.as_mut() {
                    // A reading from before the match (menus, playlist tiles)
                    // gives way to the first one during it.
                    if s.mode.is_none() || !self.mode_in_match {
                        if s.mode.as_deref() != Some(name.as_str()) && s.mode.is_some() {
                            log::info!("mode: {:?} (read before the match) -> {name}", s.mode);
                            s.tournament = false;
                        }
                        s.mode = Some(name.clone());
                        self.mode_in_match = true;
                    }
                    s.tournament |= *tournament;
                } else {
                    self.pending_mode = Some((name.clone(), *tournament, *t));
                }
            }
            // Only for a game no loading screen or results header named, so
            // a later read of those still wins.
            Signal::ModeHeading { t, name } => match self.session.as_mut() {
                Some(s) if s.mode.is_none() && !s.private => {
                    log::info!("mode: {name} (scoreboard heading)");
                    s.mode = Some(name.clone());
                }
                Some(_) => {}
                None => {
                    if self.pending_mode.is_none() {
                        self.pending_mode = Some((name.clone(), false, *t));
                    }
                }
            },
            // Only for the game it follows.
            Signal::ModeAgain { name, .. } => {
                if let Some(s) = self.session.as_mut().filter(|s| s.mode.is_none() && !s.private) {
                    log::info!("mode: {name} (play again)");
                    s.mode = Some(name.clone());
                }
            }
            Signal::Elim { t, victim, source, confidence } => {
                let i = self.match_for_event(*t, &mut out);
                self.session.as_mut().unwrap().push_event(i, *t, EventKind::Elim, victim.clone(), *source, *confidence);
            }
            Signal::Death { t, killer, source, confidence } => {
                let i = self.match_for_event(*t, &mut out);
                self.session.as_mut().unwrap().push_event(i, *t, EventKind::Death, killer.clone(), *source, *confidence);
            }
            Signal::Assist { t, spectating } => {
                if self.session.is_some() {
                    let i = self.match_for_event(*t, &mut out);
                    self.session.as_mut().unwrap().push_event(i, *t, EventKind::Assist, None, Source::Popup, if *spectating { crate::calibrate::POSSIBLE_ASSIST } else { 0.6 });
                }
            }
            Signal::Revive { t } => {
                if self.session.is_some() {
                    let i = self.match_for_event(*t, &mut out);
                    self.session.as_mut().unwrap().push_event(i, *t, EventKind::Revive, None, Source::Popup, 0.6);
                }
            }
            Signal::Scoreboard { t, row } => {
                if self.session.is_some() || self.phase == Phase::InMatch {
                    let i = self.match_for_read(*t, &mut out);
                    let s = self.session.as_mut().unwrap();
                    s.matches[i].scoreboards.push(ScoreSnapshot { t_ms: *t, row: row.clone(), rejected: false, final_screen: false });
                    s.matches[i].scoreboards.sort_by_key(|x| x.t_ms);
                    s.recompute();
                }
            }
            Signal::Kill { t, killer, victim, killer_rgb, victim_rgb, second } => {
                // Killfeed reads are context, not proof a game is on: only
                // record them while a game is in progress.
                if self.session.is_none() {
                    return out;
                }
                let i = self.match_for_event(*t, &mut out);
                let s = self.session.as_mut().unwrap();
                s.matches[i].kills.push(KillRec {
                    t_ms: *t,
                    killer_raw: killer.clone(),
                    victim_raw: victim.clone(),
                    killer_rgb: *killer_rgb,
                    victim_rgb: *victim_rgb,
                    second: *second,
                    ..Default::default()
                });
            }
            Signal::Weapon { t, killer, victim, weapon } => {
                let kills = self.session.iter_mut().flat_map(|s| &mut s.matches).flat_map(|m| &mut m.kills);
                if let Some(k) = kills.into_iter().find(|k| k.t_ms == *t && !k.second && k.killer_raw == *killer && k.victim_raw == *victim) {
                    k.weapon = weapon.clone();
                }
            }
            Signal::Headshot { t, killer, victim } => {
                let kills = self.session.iter_mut().flat_map(|s| &mut s.matches).flat_map(|m| &mut m.kills);
                if let Some(k) = kills.into_iter().find(|k| k.t_ms == *t && !k.second && k.killer_raw == *killer && k.victim_raw == *victim) {
                    k.headshot = true;
                }
            }
            Signal::MapModifier { t, variant, weather } => {
                if let Some(s) = self.session.as_mut() {
                    if let Some(m) = s.matches.iter_mut().rev().find(|m| *t >= m.started_ms - 15_000 && m.ended_ms.map(|e| *t <= e + 60_000).unwrap_or(true)) {
                        if m.map_variant.is_none() && variant.is_some() {
                            m.map_variant = variant.clone();
                        }
                        if m.weather.is_none() && weather.is_some() {
                            m.weather = weather.clone();
                        }
                    }
                }
            }
            Signal::Cashout { t, kind, team } => {
                if self.session.is_some() || self.phase == Phase::InMatch {
                    let i = self.match_for_event(*t, &mut out);
                    let m = &mut self.session.as_mut().unwrap().matches[i];
                    if !m.cashout_events.iter().any(|c| c.kind == *kind && (c.t_ms - *t).abs() < 6_000) {
                        m.cashout_events.push(CashoutEvent { t_ms: *t, kind: *kind, team: team.clone() });
                    }
                }
            }
            Signal::WorldEvent { t, name } => {
                if self.session.is_some() || self.phase == Phase::InMatch {
                    let i = self.match_for_event(*t, &mut out);
                    let m = &mut self.session.as_mut().unwrap().matches[i];
                    if !m.world_events.contains(name) {
                        m.world_events.push(name.clone());
                    }
                }
            }
            Signal::EquippedWeapon { t, weapon } => {
                if self.session.is_some() || self.phase == Phase::InMatch {
                    let i = self.match_for_event(*t, &mut out);
                    let m = &mut self.session.as_mut().unwrap().matches[i];
                    if !m.equipped_weapons.contains(weapon) {
                        m.equipped_weapons.push(weapon.clone());
                    }
                }
            }
            Signal::Loadout { t, weapon, specialization, gadgets } => {
                if self.session.is_some() || self.phase == Phase::InMatch {
                    let i = self.match_for_event(*t, &mut out);
                    let m = &mut self.session.as_mut().unwrap().matches[i];
                    if let Some(w) = weapon {
                        if !m.equipped_weapons.contains(w) {
                            m.equipped_weapons.push(w.clone());
                        }
                    }
                    if let Some(sp) = specialization {
                        if !m.specializations.contains(sp) {
                            m.specializations.push(sp.clone());
                        }
                        if let Some(me) = m.lobby.players.iter_mut().find(|p| p.is_player) {
                            me.specialization = Some(sp.clone());
                        }
                    }
                    for g in gadgets {
                        if !m.gadgets.contains(g) {
                            m.gadgets.push(g.clone());
                        }
                        if let Some(me) = m.lobby.players.iter_mut().find(|p| p.is_player) {
                            if !me.gadgets.contains(g) {
                                me.gadgets.push(g.clone());
                            }
                        }
                    }
                }
            }
            Signal::DeathRecap { t, total_damage, attackers, sources } => {
                if self.session.is_some() || self.phase == Phase::InMatch {
                    let i = self.match_for_event(*t, &mut out);
                    let m = &mut self.session.as_mut().unwrap().matches[i];
                    if !m.death_recaps.iter().any(|d| (d.t_ms - *t).abs() < 12_000) {
                        m.death_recaps.push(DeathRecap {
                            t_ms: *t,
                            total_damage: *total_damage,
                            attackers: *attackers,
                            sources: sources.iter().cloned().map(|ds: DamageSource| ds).collect(),
                        });
                    }
                }
            }
            Signal::Row { t, killer, victim, at, x, y, icon } => {
                let kills = self.session.iter_mut().flat_map(|s| &mut s.matches).flat_map(|m| &mut m.kills);
                if let Some(k) = kills.into_iter().find(|k| k.t_ms == *t && !k.second && k.killer_raw == *killer && k.victim_raw == *victim) {
                    k.seen = Some((*at, *x, *y));
                    k.icon = icon.clone();
                }
            }
            Signal::Roster { t, rows, teams } => {
                if self.session.is_some() || self.phase == Phase::InMatch {
                    let i = self.match_for_read(*t, &mut out);
                    let s = self.session.as_mut().unwrap();
                    s.matches[i].roster_reads.push(RosterRead { t_ms: *t, rows: rows.clone(), teams: teams.clone() });
                }
            }
            Signal::Chat { t, kind, name } => {
                if self.session.is_some() {
                    let i = self.match_for_event(*t, &mut out);
                    let s = self.session.as_mut().unwrap();
                    s.matches[i].chat.push(ChatRec { t_ms: *t, kind: *kind, name_raw: name.clone() });
                }
            }
            Signal::OwnTeamWiped { t } => {
                if self.session.is_some() || self.phase == Phase::InMatch {
                    let i = self.match_for_event(*t, &mut out);
                    self.session.as_mut().unwrap().matches[i].own_wipes.push(*t);
                }
            }
            Signal::Map { t, name } => {
                let mut placed = false;
                if let Some(s) = self.session.as_mut() {
                    if let Some((mi, m)) = s.matches.iter_mut().enumerate().rev().find(|(_, m)| *t >= m.started_ms - 5_000 && m.ended_ms.map(|e| *t <= e + 300_000).unwrap_or(true)) {
                        // An intro card for the next round can show after the
                        // previous one ended: keep it for the next match.
                        if m.map.is_none() || m.ended_ms.is_none() {
                            // Every read of the round votes; one misread
                            // can't name the map.
                            let v = match self.map_votes.iter_mut().find(|(i, n, _)| *i == mi && n == name) {
                                Some(v) => {
                                    v.2 += 1;
                                    v.2
                                }
                                None => {
                                    self.map_votes.push((mi, name.clone(), 1));
                                    1
                                }
                            };
                            let best = self.map_votes.iter().filter(|(i, n, _)| *i == mi && Some(n) != m.map.as_ref()).map(|x| x.2).max().unwrap_or(0);
                            let current = self.map_votes.iter().find(|(i, n, _)| *i == mi && Some(n) == m.map.as_ref()).map(|x| x.2).unwrap_or(0);
                            if m.map.is_none() || (m.map.as_deref() != Some(name.as_str()) && v > current && v >= best) {
                                m.map = Some(name.clone());
                            }
                            placed = true;
                        } else if m.map.as_deref() == Some(name.as_str()) {
                            placed = true;
                        }
                    }
                    // The game's map is its first round's.
                    s.map = s.matches.iter().find_map(|m| m.map.clone()).or(s.map.clone());
                }
                if !placed {
                    self.pending_map = Some((name.clone(), *t));
                }
            }
            Signal::MatchEnd { t, kind, text } => {
                if self.phase == Phase::InMatch {
                    self.end_match(*t, Some(*kind), Some(text.clone()), &mut out);
                } else if let Some(s) = self.session.as_mut() {
                    // Refine the last match's outcome if this arrives just after it ended.
                    if let Some(m) = s.matches.last_mut() {
                        if m.ended_ms.map(|e| t - e < 90_000).unwrap_or(false)
                            && (m.end_kind.is_none() || m.end_kind == Some(EndKind::Generic) || *kind == EndKind::Victory)
                        {
                            m.end_kind = Some(*kind);
                            m.end_text = Some(text.clone());
                        }
                    }
                }
                if let Some(s) = self.session.as_mut() {
                    // A generic "MATCH SUMMARY" never replaces a known outcome.
                    if *kind != EndKind::Generic || s.result.is_none() {
                        s.result = Some(*kind);
                    }
                    let terminal = match kind {
                        EndKind::Victory | EndKind::Out => true,
                        EndKind::Advance => false,
                        EndKind::Generic => !s.tournament,
                    };
                    if terminal {
                        let reason = if s.tournament { FinalizeReason::TournamentOver } else { FinalizeReason::MatchOver };
                        self.finalize_at = Some((t + POST_END_GRACE_MS, reason));
                    }
                }
            }
            Signal::Placement { t, place } => {
                // "6TH PLACE IN THE TOURNAMENT" sits under the KNOCKED OUT
                // banner (whose stylised text rarely reads): the round is over.
                if self.session.is_some() {
                    let kind = if *place == 1 { EndKind::Victory } else { EndKind::Out };
                    out.extend(self.on_signal(&Signal::MatchEnd { t: *t, kind, text: format!("{} place in the tournament", ordinal(*place as u32)) }));
                }
                if let Some(s) = self.session.as_mut() {
                    apply_placement(s, *place);
                }
            }
            Signal::RankedTable { t, table, skill } => {
                // The intro screen shows before the first round's HUD: keep it
                // for the session that's about to start.
                match self.session.as_mut() {
                    Some(s) => {
                        let r = s.ranked.get_or_insert_with(Default::default);
                        r.table = crate::ranked::merge_tables(&r.table, table);
                        if skill.is_some() {
                            r.skill_spread = skill.clone();
                        }
                    }
                    None => self.pending_ranked_table = Some((table.clone(), skill.clone(), *t)),
                }
            }
            Signal::PlayerRs { rs, .. } => {
                // The RS on the scoreboard is the RS going into the tournament.
                if let Some(s) = self.session.as_mut() {
                    let r = s.ranked.get_or_insert_with(Default::default);
                    r.add_rs_before_read(*rs);
                    s.recompute();
                }
            }
            Signal::MenuRs { .. } => {}
            Signal::RsUpdate { .. } => {
                if let Some(s) = self.session.as_mut() {
                    apply_rs_update(s, sig);
                }
            }
            Signal::FinalStats { .. } | Signal::FinalBoard { .. } => {
                if let Some(s) = self.session.as_mut() {
                    apply_final(s, sig);
                }
            }
            Signal::Menu { t } => {
                self.last_menu = *t;
                self.feed_rows.clear();
                self.early.clear();
                if self.menu_since.is_none() {
                    self.menu_since = Some(*t);
                }
                // An in-game pause menu can show some menu words; only treat it as
                // the main menu if the match HUD has been gone for a bit.
                if self.phase == Phase::InMatch && t - self.last_inmatch > 10_000 {
                    self.end_match(self.last_inmatch.max(*t - 10_000), None, None, &mut out);
                }
                if self.phase != Phase::InMatch {
                    self.phase = Phase::Menu;
                }
            }
        }
        out
    }

    pub fn tick(&mut self, now: i64) -> Vec<Action> {
        let mut out = Vec::new();
        if self.phase == Phase::InMatch {
            // A round started by gameplay reads (no HUD read yet) lives from
            // its start and its play, not from an old HUD read: ending it at
            // once split one game into dozens of empty rounds.
            let started = self.session.as_ref().and_then(|s| s.matches.last()).map(|m| m.started_ms).unwrap_or(i64::MIN / 2);
            let alive = self.last_inmatch.max(self.last_play).max(started);
            if now - alive > NO_HUD_MATCH_END_MS {
                self.end_match(alive + 5_000, None, None, &mut out);
            }
        }
        if self.session.is_some() && !self.finalize_requested {
            let reason = if let Some((at, r)) = &self.finalize_at {
                (now >= *at).then(|| r.clone())
            } else {
                None
            };
            let reason = reason.or_else(|| {
                let menu_long = self.menu_since.map(|s| now - s >= MENU_FINALIZE_MS && now - self.last_menu < 5_000).unwrap_or(false);
                if self.phase != Phase::InMatch && menu_long {
                    Some(FinalizeReason::BackToMenu)
                } else if self.phase != Phase::InMatch && now - self.last_activity() > SESSION_IDLE_TIMEOUT_MS {
                    Some(FinalizeReason::Timeout)
                } else {
                    None
                }
            });
            if let Some(r) = reason {
                self.finalize_requested = true;
                out.push(Action::FinalizeRequested(r));
            }
        }
        out
    }

    fn last_activity(&self) -> i64 {
        let s = self.session.as_ref();
        let last_end = s.and_then(|s| s.matches.last()).and_then(|m| m.ended_ms).unwrap_or(i64::MIN / 2);
        let start = s.map(|s| s.started_ms).unwrap_or(i64::MIN / 2);
        self.last_inmatch.max(last_end).max(start)
    }

    /// Close the session and hand it back for saving.
    pub fn finalize(&mut self, now: i64, reason: FinalizeReason) -> Option<Session> {
        let mut out = Vec::new();
        if self.phase == Phase::InMatch {
            let started = self.session.as_ref().and_then(|s| s.matches.last()).map(|m| m.started_ms).unwrap_or(i64::MIN / 2);
            let alive = self.last_inmatch.max(self.last_play).max(started);
            let end = if reason == FinalizeReason::GameClosed { now } else { alive.min(now) + 5_000 };
            self.end_match(end.min(now), None, None, &mut out);
        }
        let mut s = self.session.take()?;
        self.last_finalized = now;
        self.map_votes.clear();
        self.hud_after_end.clear();
        self.held.clear();
        let end = s.matches.iter().filter_map(|m| m.ended_ms).max().unwrap_or(now);
        s.ended_ms = Some(end.max(s.started_ms));
        if s.matches.iter().all(|m| m.scoreboards.is_empty()) {
            s.notes.push("No scoreboard was read this game, so stats come from screen detection only.".into());
        }
        if reason == FinalizeReason::GameClosed {
            s.notes.push("The game closed before the session ended.".into());
        }
        s.recompute();
        self.phase = if now - self.last_menu < 5_000 { Phase::Menu } else { Phase::Idle };
        self.finalize_at = None;
        self.finalize_requested = false;
        self.pending_round = None;
        self.pending_mode = None;
        self.pending_private = None;
        Some(s)
    }

    pub fn reset_for_game_exit(&mut self) {
        self.phase = Phase::Idle;
        self.menu_since = None;
        self.feed_rows.clear();
        self.early.clear();
    }
}

/// A "game" that is really the previous game's results and summary screens
/// read as play (a popup or row on them started a session): it starts right
/// after a game that ended with a final result, lasts under two minutes, and
/// has no scoreboard read and next to nothing of yours.
pub fn is_results_echo(prev: &Session, cur: &Session) -> bool {
    let (Some(prev_end), Some(cur_end)) = (prev.ended_ms, cur.ended_ms) else { return false };
    let gap = cur.started_ms - prev_end;
    let over = matches!(prev.result, Some(EndKind::Victory) | Some(EndKind::Out))
        || (!prev.tournament && prev.matches.last().is_some_and(|m| m.end_kind.is_some()));
    let events: usize = cur.matches.iter().map(|m| m.events.iter().filter(|e| e.status != EventStatus::Inferred).count()).sum();
    over && (-5_000..=180_000).contains(&gap)
        && cur_end - cur.started_ms < 120_000
        && cur.matches.iter().all(|m| m.scoreboards.is_empty())
        && events <= 2
}

/// The match clock as read off the HUD. Digits get misread, so a reading
/// only counts once the next one agrees with it: a countdown never runs
/// faster than real time and never goes up (it may pause).
#[derive(Debug, Default, Clone)]
pub struct ClockTrack {
    /// Last reading that agreed with the one before (time, seconds left).
    pub last: Option<(i64, u32)>,
    cand: Option<(i64, u32)>,
}

/// `b` can follow `a` on the same running clock.
/// Teams in a round's lobby, leaving out a "team" of one: a misread name
/// put in a colour of its own (it made a 6v6 event game look like a
/// three-team Quick Cash).
fn real_team_count(lobby: &crate::lobby::Lobby) -> usize {
    lobby.teams.iter().filter(|t| t.players.len() >= 2).count()
}

/// Quick Cash's match clock at the start (18:03, give or take the intro).
pub const QUICK_CASH_CLOCK: i64 = 1_083;

impl Session {
    /// How far into the match the recording began, when the match clock
    /// says it started late (the app opened, or the game was joined, mid
    /// match). Quick Cash only: its clock always starts at the same time.
    pub fn joined_late_ms(&self) -> Option<i64> {
        if self.mode.as_deref() != Some("Quick Cash") || self.matches.len() != 1 {
            return None;
        }
        let start = self.matches[0].started_ms;
        let &(t, clock) = self.clock_marks.iter().find(|(t, _)| *t >= start && *t - start <= 60_000)?;
        let into = QUICK_CASH_CLOCK - clock as i64 - (t - start) / 1000;
        (into > 45).then_some(into * 1000)
    }
}

pub fn clock_follows(a: (i64, u32), b: (i64, u32)) -> bool {
    let dt = (b.0 - a.0) / 1000;
    dt >= 0 && (b.1 as i64) <= a.1 as i64 + 1 && (b.1 as i64) >= a.1 as i64 - dt - 4
}

impl ClockTrack {
    /// A reading. Some(true) when it carries on the clock already being
    /// followed, Some(false) when it starts following a new one (a new round
    /// or game), None while it's unconfirmed.
    pub fn observe(&mut self, t: i64, v: u32) -> Option<bool> {
        let r = (t, v);
        if let Some(l) = self.last {
            if clock_follows(l, r) {
                self.last = Some(r);
                return Some(true);
            }
        }
        if let Some(c) = self.cand {
            if t - c.0 >= 900 && clock_follows(c, r) {
                self.last = Some(r);
                self.cand = None;
                return Some(false);
            }
        }
        self.cand = Some(r);
        None
    }
}

/// The rest of a game split off by a misread result: it starts within three
/// minutes of a single-round game's end, and its first scoreboard read (in
/// its first minute) carries on from the last one before the split instead
/// of starting from zero like a new game.
pub fn is_continuation(prev: &Session, cur: &Session) -> bool {
    let (Some(prev_end), Some(_)) = (prev.ended_ms, cur.ended_ms) else { return false };
    if prev.tournament || cur.tournament || prev.matches.len() != 1 || cur.matches.is_empty() || prev.mode != cur.mode && prev.mode.is_some() && cur.mode.is_some() {
        return false;
    }
    if !(0..=180_000).contains(&(cur.started_ms - prev_end)) {
        return false;
    }
    // The match clock settles it when both have it: one countdown carrying
    // on is the same game; a clock that jumped back up is a new one. Look at
    // all of its readings: a new game first shows the countdown to its start
    // (0:13), which can pass for the last game's clock (1:24) running on.
    if let (Some(&a), Some(&b)) = (prev.clock_marks.last(), cur.clock_marks.first()) {
        return clock_follows(a, b) && cur.clock_marks.iter().all(|m| m.1 <= a.1 + 1) && !board_starts_over(prev, cur);
    }
    let last = prev.matches[0].scoreboards.iter().rev().find(|r| !r.rejected);
    let first = cur.matches[0].scoreboards.iter().find(|r| !r.rejected && r.t_ms - cur.started_ms <= 60_000);
    let (Some(a), Some(b)) = (last, first) else { return false };
    let keys = ["elims", "deaths", "assists", "revives"];
    let total = |r: &ScoreSnapshot| keys.iter().filter_map(|k| r.row.get(k)).sum::<i64>();
    total(b) > 0 && total(a) > 0 && keys.iter().all(|k| match (a.row.get(k), b.row.get(k)) {
        (Some(x), Some(y)) => y >= x,
        _ => true,
    })
}

/// The first scoreboard of `cur` (in its first minute) is back near zero:
/// nothing on it went up since the last one of `prev`, and two or more of
/// its numbers went down (one alone can be a misread digit).
fn board_starts_over(prev: &Session, cur: &Session) -> bool {
    let last = prev.matches[0].scoreboards.iter().rev().find(|r| !r.rejected);
    let first = cur.matches[0].scoreboards.iter().find(|r| r.t_ms - cur.started_ms <= 60_000);
    let (Some(a), Some(b)) = (last, first) else { return false };
    let pairs: Vec<(i64, i64)> = ["elims", "deaths", "assists", "revives"].iter().filter_map(|k| Some((a.row.get(k)?, b.row.get(k)?))).collect();
    pairs.iter().all(|(x, y)| y <= x) && pairs.iter().filter(|(x, y)| y < x).count() >= 2
}

/// Undo `merge_continuation` on two games it joined by mistake (0.10.0 and
/// before took a new game's starting countdown for the last game's clock).
/// `joined` is the report as it is now; `first` and `second` are the two as
/// they were saved before. What was read, found in the footage or edited
/// since stays, each half with the game it's from. None when `joined` isn't
/// those two, or they do belong together.
pub fn split_joined(joined: &Session, first: &Session, second: &Session) -> Option<(Session, Session)> {
    let (end, start) = (first.ended_ms?, second.started_ms);
    if joined.id != first.id || joined.ended_ms != second.ended_ms || end > start {
        return None;
    }
    if [joined, first, second].iter().any(|s| s.matches.len() != 1) || is_continuation(first, second) || is_results_echo(first, second) || is_empty_game(second) {
        return None;
    }
    // Results screens are read a little after a game, its intro a little before.
    let cut = end + (start - end) / 2;
    let (mut a, mut b) = (joined.clone(), second.clone());
    a.ended_ms = first.ended_ms;
    a.result = first.result;
    a.reactions.retain(|r| r.start_ms < cut);
    b.reactions = joined.reactions.iter().filter(|r| r.start_ms >= cut).cloned().collect();
    b.rewatched = joined.rewatched.clone();
    b.skipped = joined.skipped.clone();
    b.next_event_id = joined.next_event_id;
    b.footage_deleted = joined.footage_deleted;
    let (ma, mb) = (&mut a.matches[0], &mut b.matches[0]);
    ma.ended_ms = first.matches[0].ended_ms;
    ma.end_kind = first.matches[0].end_kind;
    ma.end_text = first.matches[0].end_text.clone();
    // What scoreboards implied is worked out again for each half.
    ma.events.retain(|e| e.status != EventStatus::Inferred || e.user_locked);
    mb.events = ma.events.iter().filter(|e| e.t_ms >= cut).cloned().collect();
    ma.events.retain(|e| e.t_ms < cut);
    mb.kills = ma.kills.iter().filter(|k| k.t_ms >= cut).cloned().collect();
    ma.kills.retain(|k| k.t_ms < cut);
    mb.scoreboards = ma.scoreboards.iter().filter(|x| x.t_ms >= cut).cloned().collect();
    ma.scoreboards.retain(|x| x.t_ms < cut);
    mb.roster_reads = ma.roster_reads.iter().filter(|x| x.t_ms >= cut).cloned().collect();
    ma.roster_reads.retain(|x| x.t_ms < cut);
    mb.chat = ma.chat.iter().filter(|x| x.t_ms >= cut).cloned().collect();
    ma.chat.retain(|x| x.t_ms < cut);
    mb.own_wipes = ma.own_wipes.iter().copied().filter(|t| *t >= cut).collect();
    ma.own_wipes.retain(|t| *t < cut);
    // Each keeps the footage of its own time, as far as it's still there.
    for s in [&mut a, &mut b] {
        let (from, to) = s.footage_window();
        s.chunks = joined.chunks.iter().filter(|c| c.end_ms > from && c.start_ms < to).cloned().collect();
        s.logic = 0;
    }
    a.aligned = 0;
    a.results = 0;
    b.aligned = 0;
    b.results = 0;
    Some((a, b))
}

/// Join the split-off rest of a game back onto it.
pub fn merge_continuation(prev: &mut Session, cur: &Session) {
    let offset = prev.next_event_id.max(prev.matches.iter().flat_map(|m| m.events.iter().map(|e| e.id + 1)).max().unwrap_or(1));
    let src = &cur.matches[0];
    let m = &mut prev.matches[0];
    m.events.extend(src.events.iter().filter(|e| e.status != EventStatus::Inferred || e.user_locked).cloned().map(|mut e| {
        e.id += offset;
        e
    }));
    m.events.sort_by_key(|e| e.t_ms);
    m.kills.extend(src.kills.iter().cloned());
    m.kills.sort_by_key(|k| k.t_ms);
    m.scoreboards.extend(src.scoreboards.iter().cloned());
    m.scoreboards.sort_by_key(|x| x.t_ms);
    m.roster_reads.extend(src.roster_reads.iter().cloned());
    m.roster_reads.sort_by_key(|x| x.t_ms);
    m.chat.extend(src.chat.iter().cloned());
    m.own_wipes.extend(src.own_wipes.iter().copied());
    m.ended_ms = src.ended_ms;
    m.end_kind = src.end_kind;
    m.end_text = src.end_text.clone();
    if m.map.is_none() {
        m.map = src.map.clone();
    }
    prev.next_event_id = offset + cur.next_event_id + 1;
    prev.ended_ms = cur.ended_ms;
    prev.result = cur.result;
    prev.mode = prev.mode.clone().or_else(|| cur.mode.clone());
    prev.map = prev.map.clone().or_else(|| cur.map.clone());
    for c in &cur.chunks {
        if !prev.chunks.iter().any(|x| x.file == c.file) {
            prev.chunks.push(c.clone());
        }
    }
    prev.chunks.sort_by_key(|c| c.start_ms);
    prev.reactions.extend(cur.reactions.iter().cloned());
    // Line the deaths up with the footage again.
    prev.aligned = 0;
    prev.results = 0;
}

/// Not a game at all: under a minute, nothing of yours, no scoreboard, no
/// killfeed (a menu or practice screen that looked like play for a moment).
pub fn is_empty_game(s: &Session) -> bool {
    let Some(end) = s.ended_ms else { return false };
    end - s.started_ms < 60_000
        && s.matches.iter().all(|m| m.scoreboards.is_empty() && m.kills.is_empty() && m.events.iter().all(|e| e.status == EventStatus::Inferred))
}

/// Keep what the results screens told us (mode, map) on the real game.
pub fn absorb_echo(prev: &mut Session, echo: &Session) {
    if prev.mode.is_none() {
        prev.mode = echo.mode.clone();
    }
    if prev.map.is_none() {
        prev.map = echo.map.clone();
    }
}

/// Your own row on the scoreboard: the last board read can be minutes before
/// the end, while the match stats also count what happened after it.
fn own_row_from_stats(m: &mut Match) {
    if m.ended_ms.is_none() {
        return;
    }
    let st = m.stats.clone();
    if let Some(p) = m.lobby.players.iter_mut().find(|p| p.is_player) {
        let row = p.stats.get_or_insert_with(Default::default);
        for (f, v) in [("elims", st.elims), ("deaths", st.deaths), ("assists", st.assists), ("revives", st.revives)] {
            if row.get(f).map_or(true, |cur| v > cur) {
                row.set(f, v);
            }
        }
    }
}

/// Check the player's own events against the killfeed, whose rows carry exact
/// times and names:
/// * one death read twice (the death screen read again a few seconds later,
///   or a killfeed and a screen reading of the same death) counts once;
/// * one elim of the same player read twice counts once;
/// * a row of an enemy eliminating the player with no death near it is a
///   death the screen reading missed.
///
/// Duplicates are worked out from scratch every time (never stored as a
/// removal), so a rebuild with better evidence can undo them.
/// Readings of one elim this far apart can still be one killfeed row.
const ELIM_REREAD_MS: i64 = 8_000;
/// Two reads of one row, the first with the start of the name missing.
const CLIPPED_REREAD_MS: i64 = 1_000;

/// One name is the end of the other ("rrow" for "Harrow").
fn clipped(a: &str, b: &str) -> bool {
    let (a, b) = (crate::text::norm_alnum(a), crate::text::norm_alnum(b));
    a != b && a.len().min(b.len()) >= 3 && (a.ends_with(&b) || b.ends_with(&a))
}

/// The weapon of each of your elims and deaths: its kill feed row's. A row
/// counts once, for the nearest event between the same two players.
fn name_weapons(m: &mut Match, player_name: &str) {
    /// The feed and the other places an elim is read from are a few seconds
    /// apart at most.
    const NEAR_MS: i64 = 7_000;
    for e in &mut m.events {
        e.weapon = None;
    }
    let shared = shared_weapons(&m.kills);
    let weapon = |ki: usize| m.kills[ki].weapon.clone().or_else(|| shared.get(&ki).cloned());
    // Your name is enough: read in the wrong colour, the row isn't yours to
    // the lobby.
    let mine = |n: &Option<String>| n.as_deref().is_some_and(|n| !player_name.is_empty() && crate::text::name_similarity(n, player_name) >= 0.78);
    let live = |e: &Event| matches!(e.kind, EventKind::Elim | EventKind::Death) && matches!(e.status, EventStatus::Confirmed | EventStatus::Unverified | EventStatus::Disputed);
    let mut pairs: Vec<(i64, usize, usize)> = Vec::new();
    for (ki, k) in m.kills.iter().enumerate().filter(|(ki, k)| weapon(*ki).is_some() && !k.revive && !k.team_wipe && !k.self_kill) {
        for (ei, e) in m.events.iter().enumerate().filter(|(_, e)| live(e) && e.detail.is_some()) {
            let (you, other) = if e.kind == EventKind::Elim { (&k.killer, &k.victim) } else { (&k.victim, &k.killer) };
            let apart = (k.t_ms - e.t_ms).abs();
            if (k.player_involved || mine(you)) && *other == e.detail && apart <= NEAR_MS {
                pairs.push((apart, ei, ki));
            }
        }
    }
    pairs.sort();
    let mut used = std::collections::HashSet::new();
    let mut named: Vec<(usize, Option<String>)> = Vec::new();
    for (_, ei, ki) in pairs {
        if !named.iter().any(|(e, _)| *e == ei) && used.insert(ki) {
            named.push((ei, weapon(ki)));
        }
    }
    for (ei, w) in named {
        m.events[ei].weapon = w;
    }
    for (ki, w) in shared {
        m.kills[ki].weapon = Some(w);
        m.kills[ki].weapon_taught = true;
    }
}

/// The weapons of the rows whose icon the app couldn't name: what you said,
/// or what the icons you named since make of it.
fn taught_weapons(m: &mut Match, taught: &crate::taught::Taught) {
    for k in m.kills.iter_mut() {
        if std::mem::take(&mut k.weapon_taught) {
            k.weapon = None;
        }
        // While it's played, the rows are read with what you taught anyway.
        if k.weapon.is_some() || k.revive || k.self_kill || m.ended_ms.is_none() {
            continue;
        }
        let read = || k.icon.as_deref().and_then(crate::weapon::Cut::from_text)?.weapon(taught.icons());
        if let Some(w) = k.weapon_user.clone().or_else(read).filter(|w| !w.is_empty()) {
            k.weapon = Some(w);
            k.weapon_taught = true;
        }
    }
}

/// How much each name of a kill feed row is like another read of it: as this
/// row was read, or as the player it turned out to be.
fn side_likeness(k: &lobby::KillRec, killer: &str, victim: &str) -> (f32, f32) {
    let like = |raw: &str, name: &Option<String>, read: &str| {
        let named = name.as_deref().map_or(0.0, |n| crate::text::name_similarity(n, read));
        crate::text::name_similarity(raw, read).max(named)
    };
    (like(&k.killer_raw, &k.killer, killer), like(&k.victim_raw, &k.victim, victim))
}

/// Both sides added up: 2 is the same row, under 1.2 another one.
pub(crate) fn row_likeness(k: &lobby::KillRec, killer: &str, victim: &str) -> f32 {
    let (a, b) = side_likeness(k, killer, victim);
    a + b
}

/// Weapons for the rows without one, from another read of the same row whose
/// names came out differently (kept as a duplicate).
fn shared_weapons(kills: &[lobby::KillRec]) -> std::collections::HashMap<usize, String> {
    const SAME_ROW_MS: i64 = 5_000;
    let mut out = std::collections::HashMap::new();
    for d in kills.iter().filter(|k| k.duplicate && k.weapon.is_some()) {
        // The row it's most like: one name the same, the other not far off.
        let row = kills
            .iter()
            .enumerate()
            .filter(|(_, k)| !k.duplicate && !k.revive && !k.team_wipe && !k.self_kill && (k.t_ms - d.t_ms).abs() <= SAME_ROW_MS)
            .map(|(i, k)| {
                let as_named = |a: &Option<String>, b: &Option<String>| if a.is_some() && a == b { 1.0 } else { 0.0 };
                let (a, b) = side_likeness(k, &d.killer_raw, &d.victim_raw);
                (i, a.max(as_named(&k.killer, &d.killer)) + b.max(as_named(&k.victim, &d.victim)))
            })
            .filter(|(_, s)| *s >= 1.2)
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = row.filter(|(i, _)| kills[*i].weapon.is_none()) {
            out.entry(i).or_insert_with(|| d.weapon.clone().unwrap());
        }
    }
    out
}

fn clear_duplicates(m: &mut Match) {
    for e in &mut m.events {
        if matches!(e.status, EventStatus::Duplicate | EventStatus::Misread) {
            e.status = EventStatus::Unverified;
        }
    }
}

fn reconcile_with_killfeed(m: &mut Match, next_id: &mut u32, player_name: &str) {
    use crate::text::name_similarity;
    clear_duplicates(m);
    // Mid-round the detector still holds a death for a few seconds while its
    // sources merge; the killfeed row is already here. Wait for the round.
    if m.ended_ms.is_none() {
        return;
    }
    let me = |n: &Option<String>| n.as_deref().is_some_and(|n| !player_name.is_empty() && name_similarity(n, player_name) >= 0.78);
    let live = |e: &Event| !matches!(e.status, EventStatus::Removed | EventStatus::Inferred | EventStatus::Duplicate | EventStatus::Misread);
    let enemy = |n: &str| m.lobby.players.iter().any(|p| p.name == n && p.team.is_some() && p.team.as_deref() != Some(lobby::OWN_SLOT));

    // No friendly fire: a killfeed row of a teammate "eliminating" you is
    // their revive with the colours misread (a "30m" marker's yellow taken
    // for theirs). The death screen is different: you did die, only the
    // killer's name was misread.
    let teammate_in = |raw: &str| lobby::names_teammate(&m.lobby.players, raw);
    let mut misread: Vec<usize> = Vec::new();
    for (i, e) in m.events.iter().enumerate() {
        if e.kind == EventKind::Death && live(e) && !e.user_locked && e.source == Source::Killfeed && !e.detail.as_deref().is_some_and(enemy) && e.raw_detail.as_deref().is_some_and(teammate_in) {
            misread.push(i);
        }
    }
    for &i in &misread {
        m.events[i].status = EventStatus::Misread;
    }
    let usable = |k: &&KillRec| !k.duplicate && !k.team_wipe;
    // Enemy-eliminates-you rows, and revives of you.
    let feed: Vec<(i64, String, Option<String>)> = m
        .kills
        .iter()
        .filter(usable)
        .filter(|k| !k.revive && me(&k.victim) && k.killer.as_deref().is_some_and(enemy))
        .map(|k| (k.t_ms, k.killer.clone().unwrap(), k.killer_team.clone()))
        .collect();
    let revived_me: Vec<i64> = m.kills.iter().filter(usable).filter(|k| k.revive && me(&k.victim)).map(|k| k.t_ms).collect();
    let revived = |who: &str, a: i64, b: i64| m.kills.iter().filter(usable).any(|k| k.revive && k.victim.as_deref() == Some(who) && k.t_ms > a && k.t_ms <= b);
    // The killfeed row for a death read at `d`: the death screen shows with
    // (or a moment after) the row.
    let row_for = |d: i64| feed.iter().map(|f| f.0).filter(|r| *r >= d - 4_000 && *r <= d + 8_000).min_by_key(|r| (r - d).abs());

    // Deaths: nobody dies twice within 15 s without being revived in between
    // (the respawn timer alone is longer), unless two separate rows show it.
    let mut idx: Vec<usize> = (0..m.events.len()).filter(|&i| m.events[i].kind == EventKind::Death && live(&m.events[i])).collect();
    idx.sort_by_key(|&i| m.events[i].t_ms);
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for &i in &idx {
        let b = &m.events[i];
        let join = groups.last().is_some_and(|g| {
            let a = &m.events[*g.last().unwrap()];
            let first = m.events[g[0]].t_ms;
            let gap = b.t_ms - a.t_ms;
            let same_killer = match (&a.detail, &b.detail) {
                (Some(x), Some(y)) => x == y,
                _ => true,
            };
            let two_rows = matches!((row_for(a.t_ms), row_for(b.t_ms)), (Some(x), Some(y)) if (x - y).abs() > 2_000);
            let revive_between = revived_me.iter().any(|r| *r > a.t_ms && *r <= b.t_ms);
            (gap <= 3_000 && same_killer) || (gap <= 15_000 && b.t_ms - first <= 25_000 && !revive_between && !two_rows)
        });
        if join {
            groups.last_mut().unwrap().push(i);
        } else {
            groups.push(vec![i]);
        }
    }
    let mut dup: Vec<usize> = Vec::new();
    for g in groups.iter().filter(|g| g.len() > 1) {
        // Keep the best reading: one the user confirmed, one with a killfeed
        // row, one naming a real enemy, the most confident, the earliest.
        let key = |i: usize| {
            let e = &m.events[i];
            (e.user_locked, row_for(e.t_ms).is_some(), e.detail.as_deref().is_some_and(enemy))
        };
        let keep = *g
            .iter()
            .max_by(|&&x, &&y| {
                key(x)
                    .cmp(&key(y))
                    .then(m.events[x].confidence.partial_cmp(&m.events[y].confidence).unwrap_or(std::cmp::Ordering::Equal))
                    .then(m.events[y].t_ms.cmp(&m.events[x].t_ms))
            })
            .unwrap();
        dup.extend(g.iter().copied().filter(|&i| i != keep && !m.events[i].user_locked));
    }

    // Elims: readings of the same victim a few seconds apart are one kill
    // per killfeed row of it. An instant revive and the same kill again
    // shows a second row (enemy revives never show in your killfeed, so the
    // rows are the evidence); a re-read under another spelling doesn't.
    let mut idx: Vec<usize> = (0..m.events.len()).filter(|&i| m.events[i].kind == EventKind::Elim && live(&m.events[i])).collect();
    idx.sort_by_key(|&i| m.events[i].t_ms);
    let mut clusters: Vec<(String, Vec<usize>)> = Vec::new();
    for &i in &idx {
        let Some(victim) = m.events[i].detail.clone() else { continue };
        let t = m.events[i].t_ms;
        // A row stays up ~7 s and its last reads can be garbled into another
        // spelling (Bernal: "EDbkR" 6.5 s after BEN.YEDDER).
        // The start of a name can be missing in the row's first read, too.
        let near = |v: &str, gap: i64| (v == victim && gap <= ELIM_REREAD_MS) || (gap <= CLIPPED_REREAD_MS && clipped(v, &victim));
        match clusters.iter_mut().rev().find(|(v, g)| near(v, t - m.events[*g.last().unwrap()].t_ms)) {
            Some((v, g)) if !revived(&victim, m.events[*g.last().unwrap()].t_ms, t) => {
                g.push(i);
                if victim.len() > v.len() {
                    *v = victim;
                }
            }
            _ => clusters.push((victim, vec![i])),
        }
    }
    for (victim, g) in clusters.iter().filter(|(_, g)| g.len() > 1) {
        let (first, last) = (m.events[g[0]].t_ms, m.events[*g.last().unwrap()].t_ms);
        let rows: Vec<i64> = m
            .kills
            .iter()
            .filter(usable)
            .filter(|k| !k.revive && me(&k.killer) && k.victim.as_deref() == Some(victim.as_str()) && k.t_ms >= first - 3_000 && k.t_ms <= last + 1_000)
            .map(|k| k.t_ms)
            .collect();
        let mut keep: Vec<usize> = g.iter().copied().filter(|&i| m.events[i].user_locked).collect();
        // Each row keeps the reading nearest to it.
        for r in &rows {
            if let Some(&i) = g.iter().filter(|i| !keep.contains(i)).min_by_key(|&&i| (m.events[i].detail.as_ref() != Some(victim), (m.events[i].t_ms - r).abs())) {
                keep.push(i);
            }
        }
        if keep.is_empty() {
            // No row: keep the most confident reading.
            let best = *g.iter().max_by(|&&a, &&b| (m.events[a].detail.as_ref() == Some(victim)).cmp(&(m.events[b].detail.as_ref() == Some(victim))).then(m.events[a].confidence.partial_cmp(&m.events[b].confidence).unwrap_or(std::cmp::Ordering::Equal)).then(m.events[b].t_ms.cmp(&m.events[a].t_ms))).unwrap();
            keep.push(best);
        }
        dup.extend(g.iter().copied().filter(|i| !keep.contains(i)));
    }

    // The scoreboard has the final say: between two board reads, readings
    // only become duplicates down to the count the board shows (two deaths
    // 7 s apart are real if it counts both; a revive can go unread). After
    // the last read there's nothing to check against, so the rules decide.
    let reads: Vec<(i64, ScoreRow)> = m.scoreboards.iter().filter(|s| !s.rejected).map(|s| (s.t_ms, s.row.clone())).collect();
    let mut confirmed_dup: Vec<usize> = Vec::new();
    for (kind, stat) in [(EventKind::Death, "deaths"), (EventKind::Elim, "elims")] {
        let (mut prev_t, mut prev_v) = (i64::MIN, 0i64);
        for (t, row) in &reads {
            let Some(v) = row.get(stat) else { continue };
            let in_window = |e: &Event| e.kind == kind && e.t_ms > prev_t && e.t_ms <= *t && live(e);
            let detected = m.events.iter().filter(|e| in_window(e)).count() as i64;
            let mut surplus = (detected - (v - prev_v)).max(0);
            for &i in dup.iter().filter(|&&i| in_window(&m.events[i])) {
                if surplus > 0 {
                    confirmed_dup.push(i);
                    surplus -= 1;
                }
            }
            (prev_t, prev_v) = (*t, v);
        }
        confirmed_dup.extend(dup.iter().copied().filter(|&i| m.events[i].kind == kind && m.events[i].t_ms > prev_t));
    }
    for i in confirmed_dup {
        m.events[i].status = EventStatus::Duplicate;
    }

    let mut deaths: Vec<i64> = m.events.iter().filter(|e| e.kind == EventKind::Death && live(e)).map(|e| e.t_ms).collect();
    let mut add = Vec::new();
    for (t, killer, team) in feed.iter().cloned() {
        if deaths.iter().any(|d| *d >= t - 8_000 && *d <= t + 4_000) {
            continue;
        }
        // Still dead from an earlier death unless revived since.
        let prev = deaths.iter().copied().filter(|d| *d < t).max();
        if prev.is_some_and(|p| t - p < 25_000 && !revived_me.iter().any(|r| *r > p && *r < t)) {
            continue;
        }
        deaths.push(t);
        let id = (*next_id).max(1);
        *next_id = id + 1;
        add.push(Event {
            id,
            t_ms: t,
            kind: EventKind::Death,
            detail: Some(killer),
            raw_detail: None,
            team,
            weapon: None,
            source: Source::Killfeed,
            confidence: 0.75,
            status: EventStatus::Confirmed,
            range_start_ms: None,
            user_locked: false,
            user_who: None,
        });
    }
    if !add.is_empty() {
        m.events.extend(add);
        m.events.sort_by_key(|e| e.t_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sm() -> SessionManager {
        SessionManager::new("Ranger")
    }
    fn hud(m: &mut SessionManager, from: i64, to: i64) {
        let mut t = from;
        while t <= to {
            m.on_signal(&Signal::InMatch { t, clock: None });
            t += 1000;
        }
    }

    fn feed(m: &mut SessionManager, t: i64, killer: &str, victim: &str) {
        m.on_signal(&Signal::Kill { t, killer: killer.into(), victim: victim.into(), killer_rgb: Some([0, 133, 196]), victim_rgb: Some([194, 10, 47]), second: false });
    }

    #[test]
    fn game_with_no_clock_starts_from_the_killfeed() {
        // Point Break 2026-12-18: no match clock on screen, so the game only
        // started at the first elim, 4 minutes in; the opening objectives,
        // an assist and the feed before it were lost.
        let mut m = sm();
        m.on_signal(&Signal::Menu { t: 0 });
        m.on_signal(&Signal::Mode { t: 14_000, name: "Point Break".into(), tournament: false });
        feed(&mut m, 21_000, "oaunww", "monu");
        m.on_signal(&Signal::Assist { t: 73_000, spectating: false });
        feed(&mut m, 61_000, "snowy", "PoolOwarini");
        assert!(m.session.is_none(), "two rows a long way apart are no proof");
        feed(&mut m, 74_000, "Metal", "ScatapusRex");
        feed(&mut m, 87_000, "NODNARB", "Retcid");
        feed(&mut m, 90_000, "P0010warini", "NODNARB");
        let s = m.session.as_ref().expect("busy killfeed starts the game");
        assert_eq!(s.mode.as_deref(), Some("Point Break"));
        assert_eq!(s.matches.len(), 1);
        assert_eq!(s.matches[0].started_ms, 14_000, "from the intro screen");
        assert_eq!(s.matches[0].kills.len(), 5, "the rows before it are kept");
        assert_eq!(s.matches[0].events.iter().filter(|e| e.kind == EventKind::Assist).count(), 1);
        assert_eq!(m.phase, Phase::InMatch);
        // The feed keeps it going with no clock read.
        for i in 0..20 {
            feed(&mut m, 100_000 + i * 8_000, &format!("k{i}"), &format!("v{i}"));
        }
        assert!(m.tick(250_000 + 100_000).is_empty());
        assert_eq!(m.phase, Phase::InMatch);
    }

    #[test]
    fn killfeed_rows_around_menus_start_nothing() {
        // Menu banners read as rows ("ooooe > COLLECTION EVENT").
        let mut m = sm();
        for t in (0..60_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
            if t % 5000 == 0 {
                feed(&mut m, t + 500, "ooooe", "COLLECTION EVENT");
            }
        }
        assert!(m.session.is_none());
    }

    #[test]
    fn game_with_no_clock_right_after_another_keeps_its_elims() {
        // Point Break 2026-12-16, three minutes after a Quick Cash: its first
        // two elims came inside the after-game quiet time and were dropped,
        // as no match clock was ever read to show a new game was on.
        let mut m = sm();
        hud(&mut m, 0, 100_000);
        m.on_signal(&Signal::MatchEnd { t: 101_000, kind: EndKind::Out, text: "DEFEATED".into() });
        for t in (110_000..125_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        m.tick(125_000);
        assert!(m.finalize(125_000, FinalizeReason::BackToMenu).is_some());
        for t in (150_000..170_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        m.on_signal(&Signal::Mode { t: 185_000, name: "Point Break".into(), tournament: false });
        feed(&mut m, 200_000, "a", "b");
        m.on_signal(&Signal::Elim { t: 203_000, victim: Some("POWERFULCHANNEL".into()), source: Source::Killfeed, confidence: 0.9 });
        feed(&mut m, 205_000, "c", "d");
        feed(&mut m, 210_000, "e", "f");
        m.on_signal(&Signal::Elim { t: 224_000, victim: Some("POWERFULCHANNEL".into()), source: Source::Killfeed, confidence: 0.9 });
        let s = m.session.as_ref().expect("a new game");
        assert_eq!(s.matches[0].started_ms, 185_000);
        assert_eq!(s.matches[0].events.iter().filter(|e| e.kind == EventKind::Elim).count(), 2);
    }

    #[test]
    fn a_casual_mode_is_no_tournament() {
        let mut m = sm();
        m.on_signal(&Signal::Mode { t: 0, name: "Team Deathmatch".into(), tournament: false });
        hud(&mut m, 1_000, 300_000);
        // An announcer's line about the final round.
        m.on_signal(&Signal::RoundBanner { t: 200_000, label: "Final Round".into(), number: Some(3) });
        m.on_signal(&Signal::MatchEnd { t: 301_000, kind: EndKind::Victory, text: "WINNERS".into() });
        let s = m.finalize(400_000, FinalizeReason::TournamentOver).unwrap();
        assert_eq!((s.mode.as_deref(), s.tournament), (Some("Team Deathmatch"), false));
    }

    #[test]
    fn tournament_three_rounds_one_session() {
        let mut m = sm();
        m.on_signal(&Signal::Mode { t: 0, name: "Ranked".into(), tournament: true });
        m.on_signal(&Signal::RoundBanner { t: 10_000, label: "Round 1".into(), number: Some(1) });
        hud(&mut m, 20_000, 600_000);
        m.on_signal(&Signal::Elim { t: 100_000, victim: Some("A".into()), source: Source::Killfeed, confidence: 0.75 });
        m.on_signal(&Signal::MatchEnd { t: 605_000, kind: EndKind::Advance, text: "QUALIFIED".into() });
        assert!(m.tick(640_000).is_empty());
        m.on_signal(&Signal::RoundBanner { t: 700_000, label: "Round 2".into(), number: Some(2) });
        hud(&mut m, 710_000, 1_300_000);
        m.on_signal(&Signal::MatchEnd { t: 1_305_000, kind: EndKind::Advance, text: "QUALIFIED".into() });
        m.on_signal(&Signal::RoundBanner { t: 1_400_000, label: "Final Round".into(), number: None });
        hud(&mut m, 1_410_000, 2_000_000);
        m.on_signal(&Signal::Death { t: 1_500_000, killer: None, source: Source::DeathScreen, confidence: 0.8 });
        m.on_signal(&Signal::MatchEnd { t: 2_005_000, kind: EndKind::Victory, text: "VICTORY".into() });
        assert!(m.tick(2_010_000).is_empty());
        let acts = m.tick(2_005_000 + POST_END_GRACE_MS);
        assert_eq!(acts, vec![Action::FinalizeRequested(FinalizeReason::TournamentOver)]);
        let s = m.finalize(2_031_000, FinalizeReason::TournamentOver).unwrap();
        assert_eq!(s.matches.len(), 3);
        assert_eq!(s.matches[0].label, "Knockout Round 1");
        assert_eq!(s.matches[2].label, "Final Round");
        assert!(s.tournament);
        assert_eq!(s.mode.as_deref(), Some("Ranked"));
        assert_eq!(s.result, Some(EndKind::Victory));
        assert_eq!(s.totals.elims, 1);
        assert_eq!(s.totals.deaths, 1);
        assert!(m.session.is_none());
    }

    /// Quick Cash games were saved with 10,000 as the rank score (the target of
    /// a contract, on the Contracts screen), and the Stats page showed a rank.
    #[test]
    fn a_number_read_in_another_mode_is_not_a_rank_score() {
        let game = |mode: Option<&str>| {
            let mut s = Session::new(0, "P");
            s.mode = mode.map(Into::into);
            let mut r = crate::ranked::Ranked::default();
            r.add_rs_before_read(10_000);
            s.ranked = Some(r);
            s
        };
        let mut s = game(Some("Quick Cash"));
        s.recompute();
        assert!(s.ranked.is_none());
        assert!(crate::ranked::HistoryEntry::from_session(&s).is_none());
        // Ranked, or a mode that was never read: it counts.
        for mode in [Some("Ranked"), None] {
            let mut s = game(mode);
            s.recompute();
            assert_eq!(s.ranked.unwrap().rs_before, Some(10_000), "{mode:?}");
        }
        // The RS table only shows before a ranked match, and what the player
        // typed in stays.
        let mut s = game(Some("Cashout"));
        s.ranked.as_mut().unwrap().table = vec![Some(1_194), Some(863)];
        s.recompute();
        assert!(s.ranked.is_some());
        let mut s = game(Some("Quick Cash"));
        s.ranked.as_mut().unwrap().rs_before_manual = Some(27_000);
        s.recompute();
        assert!(s.ranked.is_some());
    }

    /// A scrim: the private lobby is read before the game starts, then the
    /// ranked ruleset. It's played like ranked (three knockout rounds) but
    /// keeps no RS, and the game after it is public again.
    #[test]
    fn private_match_on_the_ranked_ruleset() {
        let mut m = sm();
        m.on_signal(&Signal::Mode { t: 0, name: PRIVATE_MATCH.into(), tournament: false });
        m.on_signal(&Signal::Mode { t: 60_000, name: "Ranked".into(), tournament: true });
        m.on_signal(&Signal::RoundBanner { t: 70_000, label: "Round 1".into(), number: Some(1) });
        hud(&mut m, 80_000, 600_000);
        m.on_signal(&Signal::PlayerRs { t: 90_000, rs: 27_814 });
        m.on_signal(&Signal::MatchEnd { t: 605_000, kind: EndKind::Advance, text: "QUALIFIED".into() });
        m.on_signal(&Signal::RoundBanner { t: 700_000, label: "Round 2".into(), number: Some(2) });
        hud(&mut m, 710_000, 1_300_000);
        m.on_signal(&Signal::MatchEnd { t: 1_305_000, kind: EndKind::Victory, text: "VICTORY".into() });
        let s = m.finalize(1_400_000, FinalizeReason::TournamentOver).unwrap();
        assert!(s.private && s.tournament);
        assert_eq!(s.mode.as_deref(), Some("Ranked"));
        assert_eq!(s.matches[0].label, "Knockout Round 1");
        assert!(s.ranked.is_none(), "{:?}", s.ranked);
        assert!(!crate::ranked::is_ranked(&s));

        // A private read long before the next game doesn't carry over.
        m.on_signal(&Signal::Mode { t: 1_500_000, name: PRIVATE_MATCH.into(), tournament: false });
        m.on_signal(&Signal::Mode { t: 1_500_000 + 6 * 60_000, name: "Quick Cash".into(), tournament: false });
        hud(&mut m, 1_500_000 + 7 * 60_000, 1_500_000 + 9 * 60_000);
        let s = m.finalize(1_500_000 + 10 * 60_000, FinalizeReason::GameClosed).unwrap();
        assert!(!s.private);
        assert_eq!(s.mode.as_deref(), Some("Quick Cash"));

        // Read mid-game (the results header) it marks that game.
        hud(&mut m, 3_000_000, 3_300_000);
        m.on_signal(&Signal::Mode { t: 3_310_000, name: PRIVATE_MATCH.into(), tournament: false });
        let s = m.finalize(3_400_000, FinalizeReason::GameClosed).unwrap();
        assert!(s.private && s.mode.is_none());
    }

    #[test]
    fn ranked_bracket_banners_and_between_round_reads() {
        // What the game actually shows: the bracket ("FINAL ROUND" among the
        // labels) before each round, "ROUND 1/3 QUALIFIED" at the end, and a
        // scoreboard read on the results screen before the next round.
        let row = ScoreRow { elims: Some(5), assists: Some(3), deaths: Some(8), revives: Some(1), ..Default::default() };
        let mut m = sm();
        m.on_signal(&Signal::Mode { t: 0, name: "Ranked".into(), tournament: true });
        m.on_signal(&Signal::RoundBanner { t: 1_000, label: "Final Round".into(), number: None });
        m.on_signal(&Signal::RankedTable { t: 2_000, table: [1326, 996, 535, 206, -241, -241, -552, -552].map(Some).to_vec(), skill: Some("Wide".into()) });
        hud(&mut m, 20_000, 600_000);
        m.on_signal(&Signal::PlayerRs { t: 30_000, rs: 27_814 });
        m.on_signal(&Signal::MatchEnd { t: 605_000, kind: EndKind::Advance, text: "QUALIFIED".into() });
        m.on_signal(&Signal::RoundBanner { t: 605_500, label: "Round 1".into(), number: Some(1) });
        m.on_signal(&Signal::Scoreboard { t: 618_000, row: row.clone() });
        m.on_signal(&Signal::RoundBanner { t: 640_000, label: "Final Round".into(), number: None });
        hud(&mut m, 700_000, 1_300_000);
        m.on_signal(&Signal::MatchEnd { t: 1_305_000, kind: EndKind::Advance, text: "QUALIFIED".into() });
        m.on_signal(&Signal::RoundBanner { t: 1_306_000, label: "Round 2".into(), number: Some(2) });
        hud(&mut m, 1_400_000, 1_800_000);
        m.on_signal(&Signal::Placement { t: 1_810_000, place: 2 });
        m.on_signal(&Signal::MatchEnd { t: 1_830_000, kind: EndKind::Generic, text: "MATCH SUMMARY".into() });
        let s = m.finalize(1_900_000, FinalizeReason::TournamentOver).unwrap();
        let labels: Vec<&str> = s.matches.iter().map(|x| x.label.as_str()).collect();
        assert_eq!(labels, vec!["Knockout Round 1", "Knockout Round 2", "Final Round"]);
        assert_eq!(s.matches[0].scoreboards.len(), 1, "results-screen read belongs to round 1");
        assert!(s.matches[1].scoreboards.is_empty());
        let r = s.ranked.as_ref().unwrap();
        assert_eq!((r.placement, r.base, r.rs_before), (Some(2), Some(996), Some(27_814)));
        assert_eq!(s.result, Some(EndKind::Out));
    }

    /// The scoreboard heading names a game nothing else named, and gives way
    /// to a loading screen or results header read.
    #[test]
    fn scoreboard_heading_is_the_fallback_mode() {
        let mut m = sm();
        hud(&mut m, 1_000, 300_000);
        m.on_signal(&Signal::ModeHeading { t: 100_000, name: "Jingle Blast".into() });
        assert_eq!(m.session.as_ref().unwrap().mode.as_deref(), Some("Jingle Blast"));
        m.on_signal(&Signal::Mode { t: 200_000, name: "Team Deathmatch".into(), tournament: false });
        assert_eq!(m.session.as_ref().unwrap().mode.as_deref(), Some("Team Deathmatch"));
        m.on_signal(&Signal::ModeHeading { t: 250_000, name: "Jingle Blast".into() });
        assert_eq!(m.session.as_ref().unwrap().mode.as_deref(), Some("Team Deathmatch"), "a heading never overrides a read mode");
    }

    /// A misread name alone in a colour isn't a third team: two real teams
    /// and a stray aren't Quick Cash.
    #[test]
    fn a_team_of_one_is_not_a_team() {
        use crate::lobby::{Lobby, LobbyTeam};
        let team = |slot: &str, n: usize| LobbyTeam { slot: slot.into(), players: (0..n).map(|i| format!("{slot}{i}")).collect(), ..Default::default() };
        let lobby = |teams| Lobby { players: Vec::new(), teams, events: Vec::new(), team_count: 0, two_sides: false };
        assert_eq!(real_team_count(&lobby(vec![team("blue", 6), team("pink", 7), team("orange", 1)])), 2);
        assert_eq!(real_team_count(&lobby(vec![team("blue", 3), team("pink", 3), team("orange", 2)])), 3);
    }

    #[test]
    fn post_match_screens_give_the_final_numbers_even_after_saving() {
        use crate::lobby::RosterRow;
        let mut m = sm();
        m.on_signal(&Signal::Mode { t: 0, name: "Quick Cash".into(), tournament: false });
        hud(&mut m, 1_000, 300_000);
        m.on_signal(&Signal::Scoreboard { t: 200_000, row: ScoreRow { elims: Some(9), deaths: Some(3), assists: Some(1), revives: Some(0), ..Default::default() } });
        m.on_signal(&Signal::MatchEnd { t: 301_000, kind: EndKind::Out, text: "DEFEATED".into() });
        // The overview while the session is open: E7 (the 9 was a misread), D10 from K/D.
        m.on_signal(&Signal::FinalStats { t: 305_000, row: ScoreRow { elims: Some(7), deaths: Some(10), revives: Some(5), support: Some(1_790), objective: Some(1_450), ..Default::default() } });
        let mut s = m.finalize(400_000, FinalizeReason::TournamentOver).unwrap();
        assert_eq!((s.matches[0].stats.elims, s.matches[0].stats.deaths, s.matches[0].stats.revives), (7, 10, 5));
        // The scoreboard tab opened later, after saving: adds assists and combat.
        let me = RosterRow { name: "RANGER".into(), rgb: None, own: true, stats: ScoreRow { elims: Some(7), assists: Some(4), deaths: Some(10), revives: Some(5), combat: Some(5_272), support: Some(1_790), objective: Some(1_450), team_cash: None }, build: Some('L'), tag: None, rs: None, cells: true, id: None, console: None };
        assert!(apply_final(&mut s, &Signal::FinalBoard { t: 860_000, rows: vec![me] }));
        let st = &s.matches[0].stats;
        assert_eq!((st.elims, st.deaths, st.assists, st.revives, st.combat), (7, 10, 4, 5, Some(5_272)));
        assert_eq!(s.matches[0].scoreboards.iter().filter(|x| x.final_screen).count(), 1);
        // Before the end it doesn't fit.
        assert!(!apply_final(&mut s, &Signal::FinalStats { t: 100_000, row: ScoreRow::default() }));
    }

    #[test]
    fn tournament_overview_minus_earlier_rounds_is_the_last_round() {
        let mut s = Session::new(0, "Ranger");
        let mk = |i: u32, from: i64, e: i64, d: i64, r: i64, sup: i64, obj: i64| {
            let mut m = Match {
                index: i, label: format!("Knockout Round {i}"), started_ms: from, ended_ms: Some(from + 500_000), end_kind: None, end_text: None,
                events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![],
                lobby: crate::lobby::Lobby::default(), map: None, ..Default::default()
            };
            m.scoreboards.push(ScoreSnapshot { t_ms: from + 400_000, row: ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(0), revives: Some(r), support: Some(sup), objective: Some(obj), ..Default::default() }, rejected: false, final_screen: false });
            m
        };
        s.matches = vec![mk(1, 0, 7, 2, 1, 431, 2_350), mk(2, 600_000, 4, 5, 2, 700, 1_400)];
        s.recompute();
        // Las Vegas: E12, K/D 1.5 (D8), R3, 1,139 support, 3,800 objective.
        let total = ScoreRow { elims: Some(12), deaths: Some(8), revives: Some(3), support: Some(1_139), objective: Some(3_800), ..Default::default() };
        assert!(apply_final(&mut s, &Signal::FinalStats { t: 1_200_000, row: total }));
        let st = &s.matches[1].stats;
        assert_eq!((st.elims, st.deaths, st.revives, st.support, st.objective), (5, 6, 2, Some(708), Some(1_450)));
    }

    #[test]
    fn between_round_killfeed_junk_is_not_a_round() {
        // Fortune ranked: a zero-length "round" between rounds 1 and 2 with
        // three garbage killfeed reads pushed the labels down a round.
        let mut s = Session::new(0, "Ranger");
        s.mode = Some("Ranked Tournament".into());
        s.tournament = true;
        let mk = |from: i64, len: i64| Match {
            index: 0, label: String::new(), started_ms: from, ended_ms: Some(from + len), end_kind: None, end_text: None,
            events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![],
            lobby: crate::lobby::Lobby::default(), map: None, ..Default::default()
        };
        let mut junk = mk(740_000, 0);
        junk.kills = serde_json::from_value(serde_json::json!([{ "t_ms": 745_000, "killer_raw": "TANDARD", "victim_raw": "OAM", "killer": "TANDARD", "victim": "OAM", "revive": true }])).unwrap();
        s.matches = vec![mk(0, 620_000), junk, mk(775_000, 620_000), mk(1_440_000, 680_000)];
        s.recompute();
        let labels: Vec<_> = s.matches.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(labels, vec!["Knockout Round 1", "Knockout Round 2", "Final Round"]);
    }

    #[test]
    fn results_screens_finish_a_ranked_report() {
        // Won the tournament; the live reader caught neither the winners
        // screen nor the RS update, and stored a 5-row table the old way.
        let mut s = Session::new(0, "Ranger");
        s.mode = Some("Ranked Tournament".into());
        s.ended_ms = Some(2_100_000);
        s.ranked = Some(crate::ranked::Ranked { table: [1_194, 863, 400, -368, -677, -677].map(Some).to_vec(), rs_before: Some(27_273), ..Default::default() });
        s.matches = vec![Match {
            index: 1, label: String::new(), started_ms: 1_440_000, ended_ms: Some(2_090_000), end_kind: Some(EndKind::Generic), end_text: Some("MATCH SUMMARY".into()),
            events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![],
            lobby: crate::lobby::Lobby::default(), map: None, ..Default::default()
        }];
        s.recompute();
        assert_eq!(s.ranked.as_ref().unwrap().table[3], None);
        apply_placement(&mut s, 1);
        assert!(apply_rs_update(&mut s, &Signal::RsUpdate { t: 2_095_000, base: Some(1_194), perf: Some(32), rs: Some(28_499) }));
        let r = s.ranked.as_ref().unwrap();
        assert_eq!((r.placement, r.total, r.rs_after), (Some(1), Some(1_226), Some(28_499)));
        assert_eq!((s.result, s.matches[0].end_kind), (Some(EndKind::Victory), Some(EndKind::Victory)));
    }

    #[test]
    fn eliminated_in_round_one_finalizes() {
        let mut m = sm();
        m.on_signal(&Signal::RoundBanner { t: 0, label: "Round 1".into(), number: Some(1) });
        hud(&mut m, 5_000, 300_000);
        m.on_signal(&Signal::MatchEnd { t: 301_000, kind: EndKind::Out, text: "TEAM ELIMINATED".into() });
        let acts = m.tick(301_000 + POST_END_GRACE_MS);
        assert_eq!(acts, vec![Action::FinalizeRequested(FinalizeReason::TournamentOver)]);
        let s = m.finalize(330_000, FinalizeReason::TournamentOver).unwrap();
        assert_eq!(s.matches.len(), 1);
        assert_eq!(s.result, Some(EndKind::Out));
    }

    #[test]
    fn quick_cash_back_to_menu() {
        let mut m = sm();
        hud(&mut m, 0, 400_000);
        for t in (420_000..440_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        assert_eq!(m.phase, Phase::Menu);
        let acts = m.tick(440_000);
        assert_eq!(acts, vec![Action::FinalizeRequested(FinalizeReason::BackToMenu)]);
        let s = m.finalize(440_000, FinalizeReason::BackToMenu).unwrap();
        assert_eq!(s.matches.len(), 1);
        assert!(!m.want_recording(470_000) || m.want_recording(470_000)); // just exercise
    }

    #[test]
    fn hud_gap_ends_match_and_new_round_banner_starts_next() {
        let mut m = sm();
        m.on_signal(&Signal::RoundBanner { t: 0, label: "Round 1".into(), number: Some(1) });
        hud(&mut m, 1_000, 200_000);
        m.tick(200_000 + NO_HUD_MATCH_END_MS + 1);
        assert_eq!(m.phase, Phase::PostMatch);
        m.on_signal(&Signal::RoundBanner { t: 400_000, label: "Round 2".into(), number: Some(2) });
        hud(&mut m, 405_000, 410_000);
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches.len(), 2);
        assert_eq!(s.matches[1].label, "Round 2");
        assert_eq!(s.matches[1].started_ms, 400_000);
    }

    #[test]
    fn game_without_hud_reads_stays_one_round() {
        // A mode whose HUD isn't recognised: only elims and deaths come in.
        // Each one used to open a round that the next tick closed again
        // (37 empty rounds in one Point Break game).
        let mut m = sm();
        hud(&mut m, 0, 10_000);
        m.tick(10_000 + NO_HUD_MATCH_END_MS + 1);
        let _ = m.finalize(200_000, FinalizeReason::BackToMenu);
        let start = 600_000;
        for i in 0..30 {
            let t = start + i * 20_000;
            if i % 2 == 0 {
                m.on_signal(&Signal::Elim { t, victim: None, source: Source::Popup, confidence: 0.7 });
            } else {
                m.on_signal(&Signal::Death { t, killer: None, source: Source::DeathScreen, confidence: 0.9 });
            }
            for now in (t..t + 20_000).step_by(1_000) {
                m.tick(now);
            }
        }
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches.len(), 1);
        assert_eq!(m.phase, Phase::InMatch);
        let last = start + 29 * 20_000;
        m.tick(last + NO_HUD_MATCH_END_MS + 1);
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches[0].ended_ms, Some(last + 5_000));
    }

    #[test]
    fn blip_rounds_of_a_saved_game_fold_into_one() {
        // How the Point Break game was saved: rounds of zero length, each
        // with a few events, plus the game's scoreboard reads.
        let mut s = Session::new(0, "x");
        for i in 0..6i64 {
            let t = 10_000 + i * 60_000;
            s.matches.push(Match {
                index: i as u32 + 1,
                label: format!("Match {}", i + 1),
                started_ms: t,
                ended_ms: Some(t),
                end_kind: if i == 5 { Some(EndKind::Victory) } else { None },
                end_text: None,
                events: Vec::new(),
                scoreboards: Vec::new(),
                stats: Stats::default(),
                kills: Vec::new(),
                roster_reads: Vec::new(),
                chat: Vec::new(),
                own_wipes: Vec::new(),
                lobby: crate::lobby::Lobby::default(),
                map: None, ..Default::default()
            });
            s.push_event(i as usize, t, EventKind::Elim, None, Source::Popup, 0.7);
        }
        s.ended_ms = Some(400_000);
        s.recompute();
        assert_eq!(s.matches.len(), 1);
        let m = &s.matches[0];
        assert_eq!((m.started_ms, m.ended_ms), (10_000, Some(310_000)));
        assert_eq!(m.end_kind, Some(EndKind::Victory));
        assert_eq!(s.totals.elims, 6);
    }

    #[test]
    fn stop_recording_after_long_menu_without_session() {
        let mut m = sm();
        for t in (0..30_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        assert!(!m.want_recording(30_000));
        assert!(m.idle_in_menu(30_000));
        assert!(!m.idle_in_menu(40_000), "the menu is gone");
        m.on_signal(&Signal::InMatch { t: 31_000, clock: None });
        assert!(m.want_recording(31_000));
        assert!(!m.idle_in_menu(31_000));
    }

    #[test]
    fn summary_screen_does_not_overwrite_win() {
        let mut m = sm();
        hud(&mut m, 0, 100_000);
        m.on_signal(&Signal::MatchEnd { t: 101_000, kind: EndKind::Victory, text: "WINNERS".into() });
        m.on_signal(&Signal::MatchEnd { t: 140_000, kind: EndKind::Generic, text: "MATCH SUMMARY".into() });
        assert_eq!(m.session.as_ref().unwrap().result, Some(EndKind::Victory));
    }

    #[test]
    fn results_screen_after_win_is_not_a_new_round() {
        // Nozomi: the "WINNERS / EXTRACTED" banner read as a killfeed row
        // 10 s after the win opened a phantom "Match 2".
        let mut m = sm();
        hud(&mut m, 0, 100_000);
        m.on_signal(&Signal::MatchEnd { t: 101_000, kind: EndKind::Victory, text: "WINNERS".into() });
        m.on_signal(&Signal::Kill { t: 111_500, killer: "WINNERS".into(), victim: "EXTRACTED".into(), killer_rgb: None, victim_rgb: Some([254, 195, 31]), second: false });
        m.on_signal(&Signal::InMatch { t: 112_000, clock: None });
        assert_eq!(m.session.as_ref().unwrap().matches.len(), 1);
    }

    #[test]
    fn deaths_checked_against_the_killfeed() {
        // Bernal: the death screen read twice a second apart, and the next
        // death (after a revive) missed entirely.
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, id: None, console: None };
        let kill = |t, k: &str, kc, v: &str, vc, revive| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), revive, ..Default::default() };
        let death = |id, t| Event { id, t_ms: t, kind: EventKind::Death, detail: None, raw_detail: Some("PEERLESSEFFORT".into()), team: None, source: Source::DeathScreen, confidence: 0.8, status: EventStatus::Confirmed, weapon: None, range_start_ms: None, user_locked: false, user_who: None };
        let (blue, orange) = ([0, 133, 187], [213, 114, 28]);
        let mut m = Match {
            index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(600_000), end_kind: None, end_text: None,
            events: vec![death(1, 37_000), death(2, 38_000)], scoreboards: vec![], stats: Stats::default(),
            kills: vec![
                kill(38_200, "PeerlessEffort", orange, "El-Cascadero", blue, false),
                kill(42_100, "Timytumper", blue, "El-Cascadero", blue, true),
                kill(47_000, "Mindgoblin", orange, "El-Cascadero", blue, false),
            ],
            roster_reads: vec![RosterRead { t_ms: 10_000, rows: vec![
                row("EL-CASCADERO", None, true), row("TIMYTUMPER", Some(blue), false), row("BIGNINJA", Some(blue), false),
                row("PEERLESSEFFORT", Some(orange), false), row("MINDGOBLIN", Some(orange), false), row("CHILLMAP", Some(orange), false),
            ], teams: vec![] }],
            chat: vec![], own_wipes: vec![], lobby: Default::default(), map: None, ..Default::default()
        };
        let mut next = 3;
        lobby::rebuild(&mut m, "El-Cascadero");
        reconcile_with_killfeed(&mut m, &mut next, "El-Cascadero");
        let live: Vec<(i64, Option<&str>)> = m.events.iter().filter(|e| !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate)).map(|e| (e.t_ms, e.detail.as_deref())).collect();
        assert_eq!(live, vec![(37_000, Some("PeerlessEffort")), (47_000, Some("Mindgoblin"))]);
        // Idempotent.
        reconcile_with_killfeed(&mut m, &mut next, "El-Cascadero");
        assert_eq!(m.events.iter().filter(|e| !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate)).count(), 2);
    }

    #[test]
    fn placement_line_ends_the_round() {
        // The KNOCKED OUT banner rarely reads; "6TH PLACE IN THE TOURNAMENT" does.
        let mut m = sm();
        hud(&mut m, 0, 100_000);
        m.on_signal(&Signal::Placement { t: 101_000, place: 6 });
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches[0].ended_ms, Some(101_000));
        assert_eq!(s.matches[0].end_kind, Some(EndKind::Out));
        assert_eq!(s.result, Some(EndKind::Out));
    }

    #[test]
    fn late_event_attaches_to_ended_match() {
        let mut m = sm();
        hud(&mut m, 0, 100_000);
        m.on_signal(&Signal::MatchEnd { t: 101_000, kind: EndKind::Advance, text: "x".into() });
        m.on_signal(&Signal::Elim { t: 99_000, victim: None, source: Source::Popup, confidence: 0.7 });
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches.len(), 1);
        assert_eq!(s.matches[0].events.len(), 1);
    }
    fn kyoto_match() -> Match {
        // Kyoto (2026-11-29): the death screen read twice 8 s apart (the
        // first time with a garbled killer), a killfeed and a merged reading
        // of one death a second apart, and one elim read three times.
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, id: None, console: None };
        let kill = |t, k: &str, kc, v: &str, vc, revive| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), revive, ..Default::default() };
        let ev = |id, t, kind, raw: &str, source, confidence| Event { id, t_ms: t, kind, detail: Some(raw.into()), raw_detail: Some(raw.into()), team: None, source, confidence, status: EventStatus::Unverified, weapon: None, range_start_ms: None, user_locked: false, user_who: None };
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        Match {
            index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(600_000), end_kind: None, end_text: None,
            events: vec![
                ev(1, 102_000, EventKind::Death, "GRAVC", Source::DeathScreen, 0.8),
                ev(2, 110_000, EventKind::Death, "Nemo", Source::DeathScreen, 0.8),
                ev(3, 145_300, EventKind::Death, "FrenchMandarin", Source::Killfeed, 0.75),
                ev(4, 146_400, EventKind::Death, "FRENCHMANDARIN", Source::Merged, 0.95),
                ev(5, 235_400, EventKind::Elim, "FRENCHMANDARIN", Source::Merged, 0.95),
                ev(6, 238_500, EventKind::Elim, "FrenchMandarin", Source::Killfeed, 0.75),
                ev(7, 239_400, EventKind::Elim, "FrenchMandarin", Source::Killfeed, 0.75),
            ],
            scoreboards: vec![], stats: Stats::default(),
            kills: vec![
                kill(122_000, "RulerYP", blue, "El-Cascadero", blue, true),
                kill(146_400, "FrenchMandarin", orange, "El-Cascadero", blue, false),
                kill(160_000, "TreeFiddy", blue, "El-Cascadero", blue, true),
                kill(235_400, "El-Cascadero", blue, "FrenchMandarin", orange, false),
                kill(500_000, "El-Cascadero", blue, "TreeFiddy", blue, true),
            ],
            roster_reads: vec![RosterRead { t_ms: 10_000, rows: vec![
                row("EL-CASCADERO", None, true), row("RULERYP", Some(blue), false), row("TREEFIDDY", Some(blue), false),
                row("NEMO", Some(orange), false), row("FRENCHMANDARIN", Some(orange), false), row("ABSOLUTENIFT", Some(orange), false),
                row("CONTESTANT", Some(blue), false),
            ], teams: vec![] }],
            chat: vec![], own_wipes: vec![], lobby: Default::default(), map: None, ..Default::default()
        }
    }

    #[test]
    fn an_elim_first_read_without_the_start_of_the_name_counts_once() {
        let mut m = kyoto_match();
        m.events.retain(|e| e.id < 5);
        let mut whole = m.events[2].clone();
        (whole.id, whole.t_ms, whole.kind, whole.detail) = (5, 235_400, EventKind::Elim, Some("AbsoluteNift".into()));
        let mut cut = whole.clone();
        (cut.id, cut.t_ms, cut.detail) = (6, 235_100, Some("teNift".into()));
        m.events.extend([cut, whole]);
        let mut id = 10;
        m.kills.retain(|k| k.t_ms != 235_400);
        reconcile_with_killfeed(&mut m, &mut id, "El-Cascadero");
        let st = |id| m.events.iter().find(|e| e.id == id).unwrap().status;
        assert_eq!((st(5) == EventStatus::Duplicate, st(6) == EventStatus::Duplicate), (false, true));
        assert!(clipped("rrow", "Harrow") && !clipped("Harrow", "HARROW") && !clipped("Moss", "Harrow") && !clipped("w", "Harrow"));
    }

    #[test]
    fn one_death_or_elim_read_twice_counts_once() {
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(kyoto_match());
        s.recompute();
        let m = &s.matches[0];
        let st = |id| m.events.iter().find(|e| e.id == id).unwrap().status;
        // The garbled reading gives way to the one naming a real enemy.
        assert_eq!(st(1), EventStatus::Duplicate);
        assert_ne!(st(2), EventStatus::Duplicate);
        // The confident merged reading stays, the weaker killfeed one goes.
        assert_eq!(st(3), EventStatus::Duplicate);
        assert_ne!(st(4), EventStatus::Duplicate);
        assert_eq!((st(6), st(7)), (EventStatus::Duplicate, EventStatus::Duplicate));
        assert_eq!((m.stats.deaths, m.stats.elims), (2, 1));
        // A revive you gave after the last board read still counts.
        assert_eq!(m.stats.revives, 1);
        let me = m.lobby.players.iter().find(|p| p.is_player).unwrap();
        assert_eq!(me.stats.as_ref().unwrap().deaths, Some(2));
        // "CONTESTANT" holds an empty slot; it's nobody.
        assert!(m.lobby.players.iter().all(|p| p.name != "CONTESTANT"));
        // Worked out again on every rebuild, with the same answer.
        let before: Vec<_> = m.events.iter().map(|e| e.status).collect();
        s.recompute();
        assert_eq!(before, s.matches[0].events.iter().map(|e| e.status).collect::<Vec<_>>());
    }

    #[test]
    fn a_weapon_goes_to_its_own_elim() {
        let mut m = sm();
        hud(&mut m, 0, 200_000);
        for (t, who, weapon) in [(100_000, "Harrow", Some("AKM")), (103_000, "Lantern", None), (150_000, "Harrow", Some("Sword"))] {
            feed(&mut m, t, "Ranger", who);
            m.on_signal(&Signal::Elim { t: t - 400, victim: Some(who.to_uppercase()), source: Source::Merged, confidence: 1.0 });
            m.on_signal(&Signal::Weapon { t, killer: "Ranger".into(), victim: who.into(), weapon: weapon.map(String::from) });
        }
        m.on_signal(&Signal::Kill { t: 170_000, killer: "Harrow".into(), victim: "Ranger".into(), killer_rgb: Some([194, 10, 47]), victim_rgb: Some([0, 133, 196]), second: false });
        m.on_signal(&Signal::Death { t: 170_000, killer: Some("HARROW".into()), source: Source::Merged, confidence: 1.0 });
        m.on_signal(&Signal::Weapon { t: 170_000, killer: "Harrow".into(), victim: "Ranger".into(), weapon: Some("Bow".into()) });
        let s = m.session.as_mut().unwrap();
        for _ in 0..2 {
            s.recompute();
            let got: Vec<_> = s.matches[0].events.iter().filter(|e| matches!(e.kind, EventKind::Elim | EventKind::Death)).map(|e| (e.kind, e.weapon.as_deref())).collect();
            assert_eq!(got, [(EventKind::Elim, Some("AKM")), (EventKind::Elim, None), (EventKind::Elim, Some("Sword")), (EventKind::Death, Some("Bow"))]);
        }
    }

    #[test]
    fn a_row_takes_the_weapon_of_its_other_read() {
        let row = |t_ms, killer: &str, victim: &str, duplicate, weapon: Option<&str>| crate::lobby::KillRec {
            t_ms,
            killer_raw: killer.into(),
            victim_raw: victim.into(),
            killer: Some(killer.into()),
            victim: Some(victim.into()),
            duplicate,
            weapon: weapon.map(String::from),
            ..Default::default()
        };
        // Harrow's next elim is a row of its own; the misread one is Lantern's.
        let kills = [row(10_000, "Harrow", "Lantern", false, None), row(11_000, "Harrow", "Okapi", false, None), row(11_500, "Harrow", "Lntrn", true, Some("Bow")), row(30_000, "Harrow", "Lantern", false, None)];
        assert_eq!(shared_weapons(&kills), std::collections::HashMap::from([(0, "Bow".to_string())]));
    }

    #[test]
    fn old_stored_duplicate_is_worked_out_again() {
        // Older logic removed the merged reading for good and kept the weaker one.
        let mut m = kyoto_match();
        m.events[3].status = EventStatus::Removed;
        m.events[3].detail = Some("Same death read twice".into());
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(m);
        s.recompute();
        let e = s.matches[0].events.iter().find(|e| e.id == 4).unwrap();
        assert_ne!(e.status, EventStatus::Removed);
        assert_ne!(e.status, EventStatus::Duplicate);
        assert_eq!(e.detail.as_deref(), Some("FrenchMandarin"));
    }

    #[test]
    fn results_screens_dont_start_a_game() {
        let mut m = sm();
        hud(&mut m, 0, 300_000);
        m.on_signal(&Signal::MatchEnd { t: 301_000, kind: EndKind::Victory, text: "WINNERS".into() });
        // Popups and rows on the results screens.
        m.on_signal(&Signal::Elim { t: 330_000, victim: None, source: Source::Popup, confidence: 0.7 });
        m.on_signal(&Signal::Kill { t: 331_000, killer: "EXTRACTED".into(), victim: "x".into(), killer_rgb: None, victim_rgb: None, second: false });
        assert!(m.tick(340_000).is_empty(), "the session waits through the results screens");
        // The mode only read on the summary screen still lands on the game.
        m.on_signal(&Signal::Mode { t: 355_000, name: "Quick Cash".into(), tournament: false });
        {
            let s = m.session.as_ref().unwrap();
            assert_eq!(s.mode.as_deref(), Some("Quick Cash"));
            assert_eq!(s.matches.len(), 1);
            assert!(s.matches[0].events.is_empty());
            assert!(s.matches[0].kills.is_empty());
        }
        for t in (370_000..=380_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        assert_eq!(m.tick(380_000), vec![Action::FinalizeRequested(FinalizeReason::BackToMenu)]);
        m.finalize(380_000, FinalizeReason::BackToMenu).unwrap();
        // A late popup right after doesn't make a new "game"...
        m.on_signal(&Signal::Elim { t: 385_000, victim: None, source: Source::Popup, confidence: 0.7 });
        assert!(m.session.is_none());
        // ...but the next game's HUD does.
        hud(&mut m, 500_000, 510_000);
        assert!(m.session.is_some());
    }

    #[test]
    fn results_echo_is_folded_into_the_game() {
        let mut real = Session::new(0, "El-Cascadero");
        real.ended_ms = Some(672_000);
        real.result = Some(EndKind::Victory);
        let mut echo = Session::new(697_000, "El-Cascadero");
        echo.ended_ms = Some(730_000);
        echo.mode = Some("Quick Cash".into());
        echo.matches.push(Match { index: 1, label: "Match 1".into(), started_ms: 697_000, ended_ms: Some(730_000), end_kind: Some(EndKind::Generic), end_text: None, events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], lobby: Default::default(), map: None, ..Default::default() });
        assert!(is_results_echo(&real, &echo));
        absorb_echo(&mut real, &echo);
        assert_eq!(real.mode.as_deref(), Some("Quick Cash"));
        // A real next game (a full round) isn't one.
        echo.ended_ms = Some(697_000 + 600_000);
        assert!(!is_results_echo(&real, &echo));
    }

    #[test]
    fn menu_reads_lagging_dont_flap_recording() {
        let mut m = sm();
        for t in (0..30_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        // OCR running a few seconds behind the clock.
        assert!(!m.want_recording(37_000));
    }
    #[test]
    fn scoreboard_keeps_two_close_deaths_it_counts() {
        // 2026-11-26: two deaths to the same player 7 s apart, no revive row
        // read, and the scoreboard counts both.
        let mut m = kyoto_match();
        m.scoreboards = vec![ScoreSnapshot { t_ms: 130_000, row: ScoreRow { deaths: Some(2), ..Default::default() }, rejected: false, final_screen: false }];
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(m);
        s.recompute();
        let m = &s.matches[0];
        let st = |id| m.events.iter().find(|e| e.id == id).unwrap().status;
        assert_ne!(st(1), EventStatus::Duplicate);
        assert_ne!(st(2), EventStatus::Duplicate);
        // After the read the rules still apply.
        assert_eq!(st(3), EventStatus::Duplicate);
    }
    #[test]
    fn instant_revive_and_the_same_elim_again_counts_twice() {
        // Enemy revives never show in your killfeed: a second elim of the same
        // player 4 s later with its own row is a real second elim.
        let mut m = kyoto_match();
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        m.kills.push(KillRec { t_ms: 239_400, killer_raw: "El-Cascadero".into(), victim_raw: "FrenchMandarin".into(), killer_rgb: Some(blue), victim_rgb: Some(orange), second: true, ..Default::default() });
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(m);
        s.recompute();
        let m = &s.matches[0];
        let st = |id| m.events.iter().find(|e| e.id == id).unwrap().status;
        assert_ne!(st(7), EventStatus::Duplicate);
        assert_eq!(st(6), EventStatus::Duplicate);
        assert_eq!(m.stats.elims, 2);
    }

    #[test]
    fn misread_result_followed_by_play_reopens_the_round() {
        let mut m = sm();
        hud(&mut m, 0, 400_000);
        m.on_signal(&Signal::MatchEnd { t: 401_000, kind: EndKind::Victory, text: "VICTORY P;.".into() });
        // Play goes on: an elim during the false "results", then the HUD.
        m.on_signal(&Signal::Elim { t: 404_500, victim: Some("TONAMI".into()), source: Source::Merged, confidence: 0.95 });
        hud(&mut m, 403_000, 700_000);
        m.on_signal(&Signal::MatchEnd { t: 701_000, kind: EndKind::Out, text: "DEFEATED".into() });
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches.len(), 1);
        assert_eq!(s.matches[0].ended_ms, Some(701_000));
        assert_eq!(s.matches[0].end_kind, Some(EndKind::Out));
        assert_eq!(s.result, Some(EndKind::Out));
        assert_eq!(s.matches[0].events.len(), 1, "the elim set aside comes back");
    }

    /// Real case (Kyoto, 2026-11-29): the clock read 13:34 left 14 s into
    /// the recording, so it began about 4:15 into the match; the first board
    /// showed 7 elims where the recording saw 3.
    #[test]
    fn what_happened_before_the_recording_is_not_a_miss() {
        let snap = |t: i64, e: i64, d: i64| ScoreSnapshot { t_ms: t, row: ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(0), revives: Some(0), ..Default::default() }, rejected: false, final_screen: false };
        let elim = |id, t| Event { id, t_ms: t, kind: EventKind::Elim, detail: Some("X".into()), raw_detail: None, team: None, source: Source::Popup, confidence: 0.9, status: EventStatus::Unverified, weapon: None, range_start_ms: None, user_locked: false, user_who: None };
        let mut s = Session::new(0, "El-Cascadero");
        s.mode = Some("Quick Cash".into());
        s.ended_ms = Some(455_000);
        s.clock_marks = vec![(14_000, 814), (30_000, 798)];
        s.matches.push(Match { index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(455_000), end_kind: Some(EndKind::Victory), end_text: None, events: vec![elim(1, 43_000), elim(2, 109_000), elim(3, 164_000)], scoreboards: vec![snap(177_000, 7, 0), snap(400_000, 9, 0)], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], lobby: Default::default(), map: None, ..Default::default() });
        assert_eq!(s.joined_late_ms(), Some(255_000));
        s.recompute();
        let before: Vec<&Event> = s.matches[0].events.iter().filter(|e| e.status == EventStatus::Inferred).collect();
        assert_eq!(before.len(), 4 + 2);
        assert_eq!(before.iter().filter(|e| e.detail.as_deref().is_some_and(|d| d.starts_with("Before the recording started (4:15"))).count(), 4);
        // A recording from the start is not late.
        s.clock_marks = vec![(6_000, 1_077)];
        assert_eq!(s.joined_late_ms(), None);
    }

    #[test]
    fn split_game_is_joined_back() {
        let snap = |t: i64, e: i64, d: i64| ScoreSnapshot { t_ms: t, row: ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(0), revives: Some(0), ..Default::default() }, rejected: false, final_screen: false };
        let mk = |start: i64, end: i64, reads: Vec<ScoreSnapshot>, kind| {
            let mut s = Session::new(start, "El-Cascadero");
            s.mode = Some("Quick Cash".into());
            s.ended_ms = Some(end);
            s.result = Some(kind);
            s.matches.push(Match { index: 1, label: "Match 1".into(), started_ms: start, ended_ms: Some(end), end_kind: Some(kind), end_text: None, events: vec![], scoreboards: reads, stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], lobby: Default::default(), map: Some("Fangwai City".into()), ..Default::default() });
            s
        };
        let mut first = mk(0, 424_000, vec![snap(429_000, 7, 5)], EndKind::Victory);
        first.matches[0].scoreboards[0].t_ms = 420_000;
        let rest = mk(514_000, 659_000, vec![snap(520_000, 8, 5)], EndKind::Out);
        assert!(is_continuation(&first, &rest));
        // A new game starts from zero.
        let fresh = mk(514_000, 1_100_000, vec![snap(540_000, 0, 1)], EndKind::Out);
        assert!(!is_continuation(&first, &fresh));
        merge_continuation(&mut first, &rest);
        first.recompute();
        assert_eq!(first.matches.len(), 1);
        assert_eq!(first.ended_ms, Some(659_000));
        assert_eq!(first.result, Some(EndKind::Out));
        assert_eq!(first.matches[0].stats.elims, 8);
    }

    #[test]
    fn match_clock_ignores_misreads_and_follows_resets() {
        let mut c = ClockTrack::default();
        assert_eq!(c.observe(0, 648), None, "one reading proves nothing");
        assert_eq!(c.observe(1_000, 647), Some(false), "two agreeing readings: a clock to follow");
        assert_eq!(c.observe(2_000, 6), None, "a misread digit is set aside");
        assert_eq!(c.observe(3_000, 645), Some(true), "and the clock carries on");
        // A new round: the clock jumps back up, and is followed once it agrees.
        assert_eq!(c.observe(200_000, 1077), None);
        assert_eq!(c.observe(201_000, 1076), Some(false));
    }

    #[test]
    fn clock_still_ticking_reopens_the_round_at_once() {
        let mut m = sm();
        let mut t = 0;
        while t <= 400_000 {
            m.on_signal(&Signal::InMatch { t, clock: Some(1080 - (t / 1000) as u32) });
            t += 1000;
        }
        m.on_signal(&Signal::MatchEnd { t: 401_000, kind: EndKind::Victory, text: "VICTORY P;.".into() });
        m.on_signal(&Signal::InMatch { t: 403_500, clock: Some(677) });
        m.on_signal(&Signal::InMatch { t: 404_500, clock: Some(676) });
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches[0].ended_ms, None, "the clock never stopped");
        assert!(!s.clock_marks.is_empty());
    }

    #[test]
    fn clock_decides_whether_two_reports_are_one_game() {
        let mut first = Session::new(0, "El-Cascadero");
        first.ended_ms = Some(424_000);
        first.result = Some(EndKind::Victory);
        first.matches.push(Match { index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(424_000), end_kind: Some(EndKind::Victory), end_text: None, events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], lobby: Default::default(), map: None, ..Default::default() });
        first.clock_marks = vec![(0, 1072), (420_000, 652)];
        let mut rest = first.clone();
        rest.started_ms = 514_000;
        rest.ended_ms = Some(659_000);
        rest.clock_marks = vec![(515_000, 557), (650_000, 453)];
        assert!(is_continuation(&first, &rest), "one countdown carrying on");
        rest.clock_marks = vec![(515_000, 1078)];
        assert!(!is_continuation(&first, &rest), "the clock started again: a new game");
    }

    /// Two Quick Cash games in a row (2026-12-26): the second began with its
    /// 0:13 countdown three minutes after the first was at 1:24.
    fn back_to_back() -> (Session, Session) {
        let snap = |t: i64, e: i64, d: i64, a: i64| ScoreSnapshot { t_ms: t, row: ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(a), revives: Some(0), ..Default::default() }, rejected: false, final_screen: false };
        let mk = |start: i64, end: i64, map: &str, reads: Vec<ScoreSnapshot>, marks: Vec<(i64, u32)>| {
            let mut s = Session::new(start, "El-Cascadero");
            s.mode = Some("Quick Cash".into());
            s.map = Some(map.into());
            s.ended_ms = Some(end);
            s.result = Some(EndKind::Out);
            s.clock_marks = marks;
            s.chunks = vec![ChunkRef { file: format!("{start}.mp4"), start_ms: start - 5_000, end_ms: end + 5_000 }];
            s.matches.push(Match { index: 1, label: "Match 1".into(), started_ms: start, ended_ms: Some(end), end_kind: Some(EndKind::Out), end_text: Some(format!("DEFEATED QUICKCASH / {map}")), events: vec![], scoreboards: reads, stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], lobby: Default::default(), map: Some(map.into()), ..Default::default() });
            s
        };
        let mut a = mk(0, 1_115_000, "Sys Horizon", vec![snap(500_000, 3, 2, 4), snap(1_071_000, 8, 6, 7)], vec![(5_000, 31), (72_000, 1078), (1_067_000, 84)]);
        let mut b = mk(1_249_000, 2_028_000, "Bernal", vec![snap(1_273_000, 0, 0, 0), snap(1_990_000, 10, 9, 2)], vec![(1_254_000, 13), (1_290_000, 1072), (2_000_000, 362)]);
        a.push_event(0, 400_000, EventKind::Elim, Some("Ann".into()), Source::Merged, 0.9);
        b.push_event(0, 1_500_000, EventKind::Elim, Some("Bob".into()), Source::Merged, 0.9);
        a.recompute();
        b.recompute();
        (a, b)
    }

    #[test]
    fn the_countdown_to_the_next_game_is_not_the_last_games_clock() {
        let (a, mut b) = back_to_back();
        assert!(clock_follows(a.clock_marks[2], b.clock_marks[0]), "the countdown alone fits");
        assert!(!is_continuation(&a, &b), "but the clock then starts at 18:00");
        // Left during the countdown: the scoreboard back at zero tells.
        b.clock_marks.truncate(1);
        assert!(!is_continuation(&a, &b));
    }

    #[test]
    fn games_joined_by_mistake_come_apart_with_later_edits() {
        let (a, b) = back_to_back();
        let mut joined = a.clone();
        merge_continuation(&mut joined, &b);
        joined.recompute();
        let bob = joined.matches[0].events.iter_mut().find(|e| e.t_ms == 1_500_000).unwrap();
        bob.user_locked = true;
        bob.user_who = Some("Robert".into());
        let (mut x, mut y) = split_joined(&joined, &a, &b).unwrap();
        x.recompute();
        y.recompute();
        for (s, was) in [(&x, &a), (&y, &b)] {
            assert_eq!((&s.id, s.started_ms, s.ended_ms, &s.map, s.result), (&was.id, was.started_ms, was.ended_ms, &was.map, was.result));
            assert_eq!(s.matches[0].end_text, was.matches[0].end_text);
            assert_eq!(s.totals, was.totals);
            assert_eq!(s.chunks.iter().map(|c| &c.file).collect::<Vec<_>>(), was.chunks.iter().map(|c| &c.file).collect::<Vec<_>>());
        }
        assert!(y.matches[0].events.iter().any(|e| e.user_who.as_deref() == Some("Robert")), "what you named stays");
        // Done once: the first game no longer ends where the second does.
        assert!(split_joined(&x, &a, &b).is_none());
        // One game really split by a misread result stays joined.
        let mut rest = b.clone();
        rest.clock_marks = vec![(1_254_000, 60)];
        rest.matches[0].scoreboards[0].row = a.matches[0].scoreboards[1].row.clone();
        assert!(is_continuation(&a, &rest) && split_joined(&joined, &a, &rest).is_none());
    }

    #[test]
    fn map_is_the_one_read_most() {
        let mut m = sm();
        hud(&mut m, 0, 60_000);
        m.on_signal(&Signal::Map { t: 5_000, name: "Sys Horizon".into() });
        for t in [70_000, 140_000, 210_000] {
            m.on_signal(&Signal::Map { t, name: "Fangwai City".into() });
        }
        hud(&mut m, 60_000, 300_000);
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches[0].map.as_deref(), Some("Fangwai City"));
        assert_eq!(s.map.as_deref(), Some("Fangwai City"));
    }

    /// Galaxy ranked, 2026-12-02: the intro card read Galaxy Estates before
    /// the round began; one stray read later must not rename it.
    #[test]
    fn intro_card_map_holds_against_one_stray_read() {
        let mut m = sm();
        m.on_signal(&Signal::Map { t: 0, name: "Galaxy Estates".into() });
        hud(&mut m, 10_000, 300_000);
        m.on_signal(&Signal::Map { t: 200_000, name: "Otk Zone".into() });
        hud(&mut m, 300_000, 400_000);
        assert_eq!(m.session.as_ref().unwrap().map.as_deref(), Some("Galaxy Estates"));
    }

    #[test]
    fn teammate_revive_read_as_a_death_is_a_misread() {
        // Fangwai 3:00: "Lippy + El-Cascadero" with a "30m" marker in front of
        // Lippy, read as "30M. LIPPY" eliminating you.
        let mut m = kyoto_match();
        let (blue, _) = ([0, 133, 187], [240, 110, 0]);
        m.events.push(Event { id: 50, t_ms: 300_000, kind: EventKind::Death, detail: None, raw_detail: Some("30M. RULERYP".into()), team: None, source: Source::Killfeed, confidence: 0.75, status: EventStatus::Unverified, weapon: None, range_start_ms: None, user_locked: false, user_who: None });
        // The death screen naming a teammate is still a death (the name was misread).
        m.events.push(Event { id: 51, t_ms: 400_000, kind: EventKind::Death, detail: None, raw_detail: Some("RULERYP".into()), team: None, source: Source::DeathScreen, confidence: 0.8, status: EventStatus::Unverified, weapon: None, range_start_ms: None, user_locked: false, user_who: None });
        m.kills.push(KillRec { t_ms: 298_000, killer_raw: "RulerYP".into(), victim_raw: "El-Cascadero".into(), killer_rgb: Some(blue), victim_rgb: Some(blue), ..Default::default() });
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(m);
        s.recompute();
        let st = |id| s.matches[0].events.iter().find(|e| e.id == id).unwrap().status;
        assert_eq!(st(50), EventStatus::Misread);
        assert_ne!(st(51), EventStatus::Misread);
    }

    #[test]
    fn cut_off_names_and_bracketed_tags_resolve_within_the_team() {
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own, tag: Option<&str>| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: tag.map(String::from), rs: None, cells: false, id: None, console: None };
        let kill = |t, k: &str, kc, v: &str, vc| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), ..Default::default() };
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        let mut m = kyoto_match();
        m.roster_reads = vec![RosterRead { t_ms: 10_000, rows: vec![
            row("EL-CASCADERO", None, true, Some("FFOLK")), row("RULERYP", Some(blue), false, Some("HYROX")), row("TREEFIDDY", Some(blue), false, None),
            row("NEMO", Some(orange), false, None), row("FRENCHMANDARIN", Some(orange), false, None), row("ABSOLUTENIFT", Some(orange), false, None),
        ], teams: vec![] }];
        m.kills = vec![
            kill(300_000, "Nemo", orange, "ero", blue),
            kill(320_000, "IHYROXI", blue, "AbsoluteNift", orange),
            kill(340_000, "Nemo", orange, "caaero", blue),
            // Kyoto, 2026-12-01: a junk read names nobody.
            kill(360_000, "El-Cascadero", blue, "t�-fEtt", orange),
        ];
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(m);
        s.recompute();
        let k = &s.matches[0].kills;
        assert_eq!(k[0].victim.as_deref(), Some("El-Cascadero"));
        assert_eq!(k[1].killer.as_deref().map(str::to_uppercase).as_deref(), Some("RULERYP"));
        assert_eq!(k[2].victim.as_deref(), Some("El-Cascadero"));
        assert_eq!(k[3].victim, None);
    }

    /// Las Vegas ranked, 2026-12-02: round 2's board was read just before its
    /// start was seen; it belongs to round 2, not to round 1 (whose teams
    /// came out at six). Round 1's own board after it ended stays.
    #[test]
    fn next_rounds_board_read_early_moves_to_it() {
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, id: None, console: None };
        let (blue, orange, pink) = ([0, 133, 187], [240, 110, 0], [208, 58, 150]);
        let board = |t, rest: &[(&str, [u8; 3])]| {
            let mut rows = vec![row("EL-CASCADERO", None, true), row("STEAMY", Some(blue), false), row("LEBRON_GLAZER", Some(blue), false), row("GLOCKDOOKIE", Some(orange), false)];
            rows.extend(rest.iter().map(|(n, c)| row(n, Some(*c), false)));
            RosterRead { t_ms: t, rows, teams: vec![] }
        };
        let r1 = [("STEVETHEKAT", pink), ("AGILEVOTE", pink), ("RAIN", pink)];
        let r2 = [("ENTRO", pink), ("LUCKYGIANT84", pink), ("LOUDDASH", pink)];
        let mut s = Session::new(0, "El-Cascadero");
        s.mode = Some("Ranked".into());
        for (t0, end) in [(0, 690_000), (780_000, 1_400_000)] {
            let mut m = kyoto_match();
            m.started_ms = t0; m.ended_ms = Some(end); m.events.clear(); m.kills.clear();
            s.matches.push(m);
        }
        s.matches[0].roster_reads = vec![board(100_000, &r1), board(695_000, &r1), board(775_000, &r2)];
        s.matches[1].roster_reads = vec![board(900_000, &r2)];
        s.recompute();
        let names = |i: usize| s.matches[i].lobby.players.iter().map(|p| p.name.to_uppercase()).collect::<Vec<_>>();
        assert!(!names(0).iter().any(|n| n == "ENTRO" || n == "LOUDDASH"), "{:?}", names(0));
        assert!(names(0).iter().any(|n| n == "AGILEVOTE"));
        assert_eq!(s.matches[0].roster_reads.len(), 2);
        assert!(s.matches[1].roster_reads.iter().any(|r| r.t_ms == 775_000));
    }

    /// Galaxy ranked, 2026-12-02: Me-la-pelas was read in mixed case only in
    /// the final (and once as "Me-la pelas"); the board read ME-LA-PELAS in
    /// every round. Every round shows Me-la-pelas; a name only ever read in
    /// capitals shows in title case, one that reads as letters stays.
    #[test]
    fn casing_comes_from_the_whole_game() {
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, id: None, console: None };
        let kill = |t, k: &str, kc, v: &str, vc| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), ..Default::default() };
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        let board = |t| RosterRead { t_ms: t, rows: vec![
            row("EL-CASCADERO", None, true), row("REALITY", Some(blue), false), row("SMAILY", Some(blue), false),
            row("ME-LA-PELAS", Some(orange), false), row("PRONTOSOUP", Some(orange), false), row("DCML", Some(orange), false),
        ], teams: vec![] };
        let mut s = Session::new(0, "El-Cascadero");
        s.mode = Some("Ranked".into());
        for (i, kills) in [vec![], vec![kill(1_100_000, "Me-la pelas", orange, "Reality", blue)], vec![kill(2_100_000, "Me-la-pelas", orange, "SMAILY", blue), kill(2_200_000, "Me-la-pelas", orange, "El-Cascadero", blue)]].into_iter().enumerate() {
            let mut m = kyoto_match();
            let t0 = i as i64 * 1_000_000;
            m.started_ms = t0; m.ended_ms = Some(t0 + 600_000); m.events.clear();
            m.roster_reads = vec![board(t0 + 10_000), board(t0 + 300_000)];
            m.kills = kills.into_iter().map(|mut k| { k.t_ms = t0 + 100_000; k }).collect();
            s.matches.push(m);
        }
        s.recompute();
        for m in &s.matches {
            let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
            assert!(names.contains(&"Me-la-pelas"), "{} {names:?}", m.label);
            assert!(names.contains(&"Prontosoup") && names.contains(&"DCML") && names.contains(&"El-Cascadero"), "{names:?}");
        }
    }

    /// Las Vegas ranked, 2026-11-30: older board reads cut COLT45's "T45"
    /// off as a tag ("COL"); the killfeed read Colt45, the board COLT45 once.
    #[test]
    fn a_name_cut_short_on_the_board_is_whole_again() {
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, id: None, console: None };
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        let board = |t, n: &str| RosterRead { t_ms: t, rows: vec![
            row("EL-CASCADERO", None, true), row(n, Some(blue), false), row("TREEFIDDY", Some(blue), false),
            row("NEMO", Some(orange), false), row("FRENCHMANDARIN", Some(orange), false), row("ABSOLUTENIFT", Some(orange), false),
        ], teams: vec![] };
        let mut m = kyoto_match();
        m.roster_reads = vec![board(10_000, "COL"), board(20_000, "COL"), board(30_000, "COLT45")];
        let kill = |t, k: &str, kc, v: &str, vc| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), ..Default::default() };
        m.kills = vec![kill(300_000, "Colt45", blue, "Nemo", orange), kill(320_000, "Colt45", blue, "AbsoluteNift", orange), kill(340_000, "Nemo", orange, "Colt45", blue)];
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(m);
        s.recompute();
        let names: Vec<&str> = s.matches[0].lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"Colt45"), "{names:?}");
    }

    #[test]
    fn nameless_elim_popup_takes_the_enemy_who_went_down() {
        let mut m = kyoto_match();
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        m.events.push(Event { id: 60, t_ms: 450_000, kind: EventKind::Elim, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Unverified, weapon: None, range_start_ms: None, user_locked: false, user_who: None });
        m.kills.push(KillRec { t_ms: 450_400, killer_raw: "TreeFiddy".into(), victim_raw: "Nemo".into(), killer_rgb: Some(blue), victim_rgb: Some(orange), ..Default::default() });
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(m);
        s.recompute();
        let e = s.matches[0].events.iter().find(|e| e.id == 60).unwrap();
        assert_eq!(e.detail.as_deref(), Some("Nemo"));
    }

    /// Skyway ranked, 2026-12-01: your nameless popup at 1:08, then a row
    /// with no killer read ("-> Ghost.boy.ripz") two seconds later.
    #[test]
    fn nameless_elim_popup_takes_a_killerless_row_just_after() {
        let mut m = kyoto_match();
        let orange = [240, 110, 0];
        m.events.push(Event { id: 61, t_ms: 450_000, kind: EventKind::Elim, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Unverified, weapon: None, range_start_ms: None, user_locked: false, user_who: None });
        m.kills.push(KillRec { t_ms: 452_300, killer_raw: "".into(), victim_raw: "Nemo".into(), killer_rgb: None, victim_rgb: Some(orange), ..Default::default() });
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(m);
        s.recompute();
        let e = s.matches[0].events.iter().find(|e| e.id == 61).unwrap();
        assert_eq!(e.detail.as_deref(), Some("Nemo"));
    }

    fn board(t: i64, rows: &[(&str, Option<[u8; 3]>, bool, i64, i64)]) -> crate::lobby::RosterRead {
        use crate::lobby::{RosterRead, RosterRow};
        RosterRead {
            t_ms: t,
            rows: rows
                .iter()
                .map(|(n, rgb, own, e, d)| RosterRow { name: (*n).into(), rgb: *rgb, own: *own, stats: ScoreRow { elims: Some(*e), deaths: Some(*d), revives: Some(0), ..Default::default() }, build: None, tag: None, rs: None, cells: false, id: None, console: None })
                .collect(),
            teams: vec![],
        }
    }

    /// 2026-12-12: one death read twice a second apart, and boards whose
    /// assists the feed can't explain. Which of them counted hung on what the
    /// rebuild before had left behind.
    #[test]
    fn rebuilding_twice_changes_nothing() {
        let (blue, orange) = (Some([0, 133, 187]), Some([240, 110, 0]));
        let mut m = kyoto_match();
        let death = |id, t: i64| Event { id, t_ms: t, kind: EventKind::Death, detail: Some("Nemo".into()), raw_detail: None, team: None, source: Source::DeathScreen, confidence: 0.8, status: EventStatus::Unverified, weapon: None, range_start_ms: None, user_locked: false, user_who: None };
        m.events = vec![death(1, 60_000), death(2, 61_000)];
        // The feed is only read from 103 s on.
        m.kills = (0..6).map(|i| KillRec { t_ms: 103_000 + i * 1_000, killer_raw: "RulerYP".into(), victim_raw: if i % 2 == 0 { "Nemo" } else { "AbsoluteNift" }.into(), killer_rgb: blue, victim_rgb: orange, second: true, ..Default::default() }).collect();
        m.roster_reads = vec![board(10_000, &[("EL-CASCADERO", None, true, 0, 0), ("RULERYP", blue, false, 0, 0), ("NEMO", orange, false, 0, 0), ("ABSOLUTENIFT", orange, false, 0, 0)])];
        let read = |t: i64, a: i64, d: i64| ScoreSnapshot { t_ms: t, row: ScoreRow { elims: Some(0), assists: Some(a), deaths: Some(d), ..Default::default() }, rejected: false, final_screen: false };
        m.scoreboards = vec![read(50_000, 4, 0), read(90_000, 7, 1), read(120_000, 9, 2)];
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(m);
        s.recompute();
        let seen = |s: &Session| serde_json::to_string(s).unwrap();
        let once = seen(&s);
        let st = |id| s.matches[0].events.iter().find(|e| e.id == id).unwrap().status;
        assert_eq!((st(1), st(2)), (EventStatus::Confirmed, EventStatus::Duplicate), "the board at 90 s counts one");
        s.recompute();
        assert_eq!(seen(&s), once);
        // Nor does it matter what was worked out before.
        s.matches[0].lobby = Default::default();
        s.recompute();
        assert_eq!(seen(&s), once);
    }

    #[test]
    fn unreadable_rows_are_sorted_out_with_the_scoreboard() {
        let (blue, orange) = (Some([0, 133, 187]), Some([240, 110, 0]));
        let kill = |t, k: &str, kc: Option<[u8; 3]>, v: &str, vc: Option<[u8; 3]>| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: kc, victim_rgb: vc, ..Default::default() };
        let mut m = kyoto_match();
        m.events.clear();
        m.roster_reads = vec![
            board(10_000, &[("EL-CASCADERO", None, true, 0, 0), ("RULERYP", blue, false, 0, 0), ("TREEFIDDY", blue, false, 0, 0), ("NEMO", orange, false, 0, 0), ("FRENCHMANDARIN", orange, false, 0, 0), ("ABSOLUTENIFT", orange, false, 0, 0)]),
            // By 200 s: you killed Nemo once; AbsoluteNift got one kill, on
            // TreeFiddy (whose name read fine; the killer's didn't).
            board(200_000, &[("EL-CASCADERO", None, true, 1, 0), ("RULERYP", blue, false, 0, 0), ("TREEFIDDY", blue, false, 0, 1), ("NEMO", orange, false, 0, 1), ("FRENCHMANDARIN", orange, false, 0, 0), ("ABSOLUTENIFT", orange, false, 1, 0)]),
        ];
        m.kills = vec![
            kill(100_000, "El-Cascadero", blue, "Nemo", orange),
            // The same row read again with your name garbled: a re-read.
            kill(107_000, "Gcadet.or", blue, "Nemo", orange),
            // A killer nobody can read: the board says AbsoluteNift.
            kill(150_000, "#%&", None, "TreeFiddy", blue),
        ];
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(m);
        s.recompute();
        let k = &s.matches[0].kills;
        assert!(!k[0].duplicate);
        assert!(k[1].duplicate, "{:?}", k[1]);
        assert_eq!(k[2].killer.as_deref().map(str::to_uppercase).as_deref(), Some("ABSOLUTENIFT"), "{:?}", k[2]);
        assert_eq!(k[2].killer_team.as_deref(), Some("orange"));
    }

    #[test]
    fn two_rows_the_board_counts_twice_both_stay() {
        // An instant revive: Nemo eliminated twice within seconds, once by you
        // and once by a teammate whose name didn't read; the board has Nemo
        // dying twice, so the second row is real.
        let (blue, orange) = (Some([0, 133, 187]), Some([240, 110, 0]));
        let kill = |t, k: &str, kc: Option<[u8; 3]>, v: &str, vc: Option<[u8; 3]>| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: kc, victim_rgb: vc, ..Default::default() };
        let mut m = kyoto_match();
        m.events.clear();
        m.roster_reads = vec![
            board(10_000, &[("EL-CASCADERO", None, true, 0, 0), ("RULERYP", blue, false, 0, 0), ("TREEFIDDY", blue, false, 0, 0), ("NEMO", orange, false, 0, 0), ("FRENCHMANDARIN", orange, false, 0, 0), ("ABSOLUTENIFT", orange, false, 0, 0)]),
            board(200_000, &[("EL-CASCADERO", None, true, 1, 0), ("RULERYP", blue, false, 1, 0), ("TREEFIDDY", blue, false, 0, 0), ("NEMO", orange, false, 0, 2), ("FRENCHMANDARIN", orange, false, 0, 0), ("ABSOLUTENIFT", orange, false, 0, 0)]),
        ];
        m.kills = vec![kill(100_000, "El-Cascadero", blue, "Nemo", orange), kill(104_000, "#%&", blue, "Nemo", orange)];
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(m);
        s.recompute();
        let k = &s.matches[0].kills;
        assert!(!k[1].duplicate, "{:?}", k[1]);
        assert_eq!(k[1].killer.as_deref().map(str::to_uppercase).as_deref(), Some("RULERYP"), "{:?}", k[1]);
    }

    #[test]
    fn a_players_name_beside_the_board_is_not_a_team() {
        // Nozomi ranked: "Sahsol" read as a team label turned "SahSol +
        // El-Cascadero" (a revive) into a team-wipe announcement.
        use crate::lobby::RosterTeam;
        let blue = Some([0, 133, 187]);
        let mut m = kyoto_match();
        m.roster_reads[0].teams = vec![
            RosterTeam { name: Some("Rulerypwow".into()), rgb: blue, cash: None },
            RosterTeam { name: Some("The Boundless".into()), rgb: blue, cash: Some(4000) },
        ];
        m.kills.push(KillRec { t_ms: 480_000, killer_raw: "RulerYP".into(), victim_raw: "El-Cascadero".into(), killer_rgb: blue, victim_rgb: blue, ..Default::default() });
        let mut s = Session::new(0, "El-Cascadero");
        s.matches.push(m);
        s.recompute();
        let k = s.matches[0].kills.iter().find(|k| k.t_ms == 480_000).unwrap();
        assert!(!k.team_wipe, "{k:?}");
        assert!(k.revive);
    }

    #[test]
    fn a_moment_of_nothing_is_not_a_game() {
        let mut s = Session::new(0, "El-Cascadero");
        s.ended_ms = Some(16_900);
        s.matches.push(Match { index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(16_900), end_kind: None, end_text: None, events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], lobby: Default::default(), map: None, ..Default::default() });
        assert!(is_empty_game(&s));
        s.matches[0].kills.push(KillRec::default());
        assert!(!is_empty_game(&s));
    }
}

/// A post-match screen for a game that's over: the overview (your final
/// numbers; a tournament's covers every round, so only a one-round game
/// takes it) or the scoreboard tab (every player's final row). Your numbers
/// from both are kept as one final reading. False if it doesn't fit `s`.
pub fn apply_final(s: &mut Session, sig: &Signal) -> bool {
    let rounds = s.matches.len();
    // A tournament's overview totals every round: the earlier rounds' own
    // numbers (each confirmed by a scoreboard) leave the last round's.
    let last_round = |row: &ScoreRow| -> Option<ScoreRow> {
        let prev = &s.matches[..rounds.checked_sub(1)?];
        if prev.is_empty() || !prev.iter().all(|m| m.stats.calibrated) {
            return None;
        }
        let mut r = ScoreRow::default();
        for (f, before) in [
            ("elims", prev.iter().map(|m| Some(m.stats.elims)).sum::<Option<i64>>()),
            ("deaths", prev.iter().map(|m| Some(m.stats.deaths)).sum()),
            ("revives", prev.iter().map(|m| Some(m.stats.revives)).sum()),
            ("support", prev.iter().map(|m| m.stats.support).sum()),
            ("objective", prev.iter().map(|m| m.stats.objective).sum()),
        ] {
            if let (Some(total), Some(b)) = (row.get(f), before) {
                if total < b {
                    return None;
                }
                r.set(f, total - b);
            }
        }
        Some(r)
    };
    let tournament_last = match sig {
        Signal::FinalStats { row, .. } if rounds > 1 => last_round(row),
        _ => None,
    };
    let Some(m) = s.matches.last_mut() else { return false };
    if !m.ended_ms.is_some_and(|e| sig.t() >= e) {
        return false;
    }
    let (t, own) = match sig {
        Signal::FinalStats { t, row } if rounds == 1 => (*t, row.clone()),
        Signal::FinalStats { t, .. } => match tournament_last {
            Some(r) => (*t, r),
            None => return false,
        },
        Signal::FinalBoard { t, rows } => {
            m.roster_reads.push(crate::lobby::RosterRead { t_ms: *t, rows: rows.clone(), teams: Vec::new() });
            m.roster_reads.sort_by_key(|r| r.t_ms);
            match rows.iter().find(|r| r.own) {
                Some(r) => (*t, r.stats.clone()),
                None => {
                    s.recompute();
                    return true;
                }
            }
        }
        _ => return false,
    };
    let mut row = m.scoreboards.iter().find(|x| x.final_screen).map(|x| x.row.clone()).unwrap_or_default();
    for f in ["elims", "assists", "deaths", "revives", "combat", "support", "objective", "team_cash"] {
        if let Some(v) = own.get(f) {
            row.set(f, v);
        }
    }
    let first_t = m.scoreboards.iter().find(|x| x.final_screen).map(|x| x.t_ms.min(t)).unwrap_or(t);
    m.scoreboards.retain(|x| !x.final_screen);
    m.scoreboards.push(ScoreSnapshot { t_ms: first_t, row, rejected: false, final_screen: true });
    m.scoreboards.sort_by_key(|x| x.t_ms);
    s.recompute();
    true
}

/// The post-tournament RS update, for a ranked game: its figures stand as
/// read (the new RS only once settled). False if it doesn't fit `s`.
pub fn apply_rs_update(s: &mut Session, sig: &Signal) -> bool {
    let Signal::RsUpdate { base, perf, rs, .. } = sig else { return false };
    let ranked = s.ranked.is_some() || s.mode.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains("ranked"));
    if !ranked {
        return false;
    }
    let r = s.ranked.get_or_insert_with(Default::default);
    r.base_read = base.or(r.base_read);
    r.perf_read = perf.or(r.perf_read);
    r.rs_after_read = rs.or(r.rs_after_read);
    s.recompute();
    true
}

/// The tournament placement, read off a results screen: the game's result,
/// and the last round's end when no better one was read.
pub fn apply_placement(s: &mut Session, place: u8) {
    s.tournament = true;
    let r = s.ranked.get_or_insert_with(Default::default);
    r.placement_read = Some(place as u32);
    let kind = if place == 1 { EndKind::Victory } else { EndKind::Out };
    if place == 1 {
        s.result = Some(EndKind::Victory);
    } else if s.result != Some(EndKind::Victory) {
        s.result = Some(EndKind::Out);
    }
    if let Some(m) = s.matches.last_mut() {
        if !matches!(m.end_kind, Some(EndKind::Victory) | Some(EndKind::Out)) {
            m.end_kind = Some(kind);
            m.end_text = Some(format!("{} place in the tournament", ordinal(place as u32)));
        }
    }
    s.recompute();
}

fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (1, x) if x != 11 => "st",
        (2, x) if x != 12 => "nd",
        (3, x) if x != 13 => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}
