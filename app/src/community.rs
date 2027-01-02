//! Opt-in anonymized match telemetry (Schema v2), deep community analytics,
//! open data export, and cached live community sync (#22, #23).
//!
//! PRIVACY BOUNDARY:
//!   * Nothing leaves the PC unless `settings.share_data` is true AND this build
//!     has `VSHUB_SHARE_URL` configured.
//!   * Every serialized row is strictly zero-PII: no player names, Embark IDs,
//!     club tags, teammates, opponents, chat lines, file paths, or IPs.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::company::company;
use crate::costs::{troubles, CostKind};
use crate::lobby::OWN_SLOT;
use crate::session::Session;
use crate::types::{CashoutEventKind, EndKind};
use crate::voice::ReactionKind;

pub const SCHEMA: u32 = 2;
pub const SOURCE_ID: &str = "vshub_clips";
pub const BATCH_SIZE: usize = 25;
pub const CACHE_TTL_MS: i64 = 15 * 60 * 1000;

pub const DEFAULT_SHARE_URL: &str = "https://clips.vshub.io";

/// Configured ingestion/community endpoint.
/// Defaults to `https://clips.vshub.io`. Compile with `VSHUB_SHARE_URL=off`
/// (or `none`) to disable network sync completely.
pub fn endpoint() -> Option<&'static str> {
    match option_env!("VSHUB_SHARE_URL").map(str::trim).filter(|s| !s.is_empty()) {
        Some("off") | Some("none") => None,
        Some(u) => Some(u),
        None => Some(DEFAULT_SHARE_URL),
    }
}

/// Wilson 95% score confidence interval for `wins / n` (z = 1.959964).
pub fn wilson_ci(wins: usize, n: usize) -> Option<(f32, f32)> {
    if n == 0 {
        return None;
    }
    let z = 1.959_964_f64;
    let nf = n as f64;
    let p = (wins as f64 / nf).clamp(0.0, 1.0);
    let z2 = z * z;
    let denom = 1.0 + z2 / nf;
    let center = (p + z2 / (2.0 * nf)) / denom;
    let margin = (z * ((p * (1.0 - p) + z2 / (4.0 * nf)) / nf).sqrt()) / denom;
    Some(((center - margin).clamp(0.0, 1.0) as f32, (center + margin).clamp(0.0, 1.0) as f32))
}

/// League tier name from RS, with dynamic Ruby cutoff (default fallback: 50,000 RS).
pub fn rank_tier(rs: i32, ruby_cutoff_rs: Option<i32>) -> &'static str {
    let ruby = ruby_cutoff_rs.unwrap_or(50_000);
    if rs >= ruby {
        "Ruby"
    } else if rs >= 40_000 {
        "Diamond"
    } else if rs >= 30_000 {
        "Platinum"
    } else if rs >= 20_000 {
        "Gold"
    } else if rs >= 10_000 {
        "Silver"
    } else {
        "Bronze"
    }
}

fn round_to(v: i32, step: i32) -> i32 {
    if step <= 1 {
        return v;
    }
    ((v + step / 2) / step) * step
}

fn short_hash(input: &str) -> String {
    let mut h = Sha256::new();
    h.update(input.as_bytes());
    let d = h.finalize();
    d[..16].iter().map(|b| format!("{b:02x}")).collect()
}

pub fn submission_hash(id: &str, started_ms: i64) -> String {
    short_hash(&format!("vshub-v2:{id}:{started_ms}"))
}

fn exp_bucket(matches_count: usize) -> &'static str {
    match matches_count {
        0..=19 => "<20",
        20..=99 => "20-99",
        100..=299 => "100-299",
        _ => "300+",
    }
}

fn canonical_comp(builds: &mut [char]) -> Option<String> {
    if builds.is_empty() {
        return None;
    }
    builds.sort_unstable();
    Some(builds.iter().collect())
}

// ============================================================================
// Schema v2 Payload Structs (Zero-PII)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoundTeamV2 {
    pub team_slot: u8,
    pub is_own_team: bool,
    pub comp: Option<String>,
    pub team_cash: Option<i64>,
    pub team_kills: u32,
    pub team_deaths: u32,
    pub wipes_suffered: u32,
    pub wipes_dealt: u32,
    pub had_leaver: bool,
    pub had_backfill: bool,
    pub round_placement: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoundPlayerV2 {
    pub team_slot: u8,
    pub player_slot: u8,
    pub is_submitter: bool,
    pub confirmed_board: bool,
    pub build: Option<char>,
    pub console: Option<bool>,
    pub rs_bucket: Option<i32>,
    pub rank_tier: Option<String>,
    pub equipped_weapon: Option<String>,
    pub primary_weapon: Option<String>,
    pub weapons_used: Vec<String>,
    pub specialization: Option<String>,
    pub gadgets: Vec<String>,
    pub elims: Option<i64>,
    pub deaths: Option<i64>,
    pub assists: Option<i64>,
    pub revives: Option<i64>,
    pub combat: Option<i64>,
    pub support: Option<i64>,
    pub objective: Option<i64>,
    pub left_early: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WeaponInteractionV2 {
    pub weapon_id: String,
    pub killer_build: Option<char>,
    pub victim_build: Option<char>,
    pub killer_is_sub: bool,
    pub victim_is_sub: bool,
    pub kills: u32,
    pub headshot_kills: u32,
    pub quick_revived: u32,
    pub traded: u32,
    pub wipe_finishes: u32,
    pub multi_attacker_deaths: u32,
    pub avg_damage_taken: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoundV2 {
    pub round_index: u32,
    pub round_stage: String,
    pub map: Option<String>,
    pub map_variant: Option<String>,
    pub weather: Option<String>,
    pub world_events: Vec<String>,
    pub duration_s: Option<i64>,
    pub result: Option<EndKind>,
    pub team_count: usize,
    pub two_sides: bool,
    pub cashouts_started: u32,
    pub cashouts_stolen: u32,
    pub cashouts_defended: u32,
    pub doubled_cashouts: u32,
    pub elims: i64,
    pub deaths: i64,
    pub assists: i64,
    pub revives: i64,
    pub combat: Option<i64>,
    pub support: Option<i64>,
    pub objective: Option<i64>,
    pub cost_wiped: u32,
    pub cost_lost_fight: u32,
    pub cost_late_death: u32,
    pub cost_same_player: u32,
    pub cost_died_again: u32,
    pub teams: Vec<RoundTeamV2>,
    pub players: Vec<RoundPlayerV2>,
    pub weapon_interactions: Vec<WeaponInteractionV2>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SubmissionV2 {
    pub schema_version: u32,
    pub source_id: String,
    pub app_version: String,
    pub logic_version: u32,
    pub submission_hash: String,
    pub played_hour: String,
    pub mode: Option<String>,
    pub tournament: bool,
    pub rounds_played: usize,
    pub duration_s: Option<i64>,
    pub result: Option<EndKind>,
    pub placement: Option<u32>,
    pub rank_tier: Option<String>,
    pub rs_bucket: Option<i32>,
    pub team_seed: Option<u32>,
    pub skill_spread: Option<String>,
    pub rs_base: Option<i32>,
    pub rs_perf_bonus: Option<i32>,
    pub lobby_rs_median: Option<i32>,
    pub lobby_rs_min: Option<i32>,
    pub lobby_rs_max: Option<i32>,
    pub lobby_console_pct: Option<f32>,
    pub cohort_hash: Option<String>,
    pub party_size: Option<u8>,
    pub player_exp_bucket: String,
    pub primary_build: Option<char>,
    pub primary_weapon: Option<String>,
    pub weapon_share_30d: Option<f32>,
    pub build_share_30d: Option<f32>,
    pub swapped_weapon: bool,
    pub swapped_build: bool,
    pub feeling: Option<u8>,
    pub feeling_tags: Vec<String>,
    pub feeling_source: Option<String>,
    pub feeling_delay_s: Option<i64>,
    pub reactions_laugh: u32,
    pub reactions_shout: u32,
    pub calibrated: bool,
    pub scoreboard_reads: u32,
    pub settled: bool,
    pub from_video: bool,
    pub lobby_fingerprint: Option<String>,
    pub rounds: Vec<RoundV2>,
}

struct SessionSummaryCtx<'a> {
    id: &'a str,
    started_ms: i64,
    private: bool,
    finished: bool,
    build: Option<char>,
    top_weapon: Option<&'a str>,
    mates: &'a [String],
}

/// Computes local 30-day weapon/build familiarity and inferred party size
/// without exporting any player identity or teammate names.
fn local_context_cached(
    s: &Session,
    ctxs: &[SessionSummaryCtx<'_>],
    this_mates: &[String],
    primary_build: Option<char>,
    primary_weapon: Option<&str>,
) -> (Option<f32>, Option<f32>, &'static str, Option<u8>) {
    let window_start = s.started_ms - 30 * 86_400_000;
    let total_finished = ctxs.iter().filter(|c| !c.private && c.finished).count();

    let mut build_n = 0usize;
    let mut build_match = 0usize;
    let mut weapon_n = 0usize;
    let mut weapon_match = 0usize;
    let mut mate_freq: HashMap<String, usize> = HashMap::new();

    for c in ctxs {
        if c.private || !c.finished || c.started_ms < window_start || c.started_ms > s.started_ms {
            continue;
        }
        if let Some(b) = c.build {
            build_n += 1;
            if Some(b) == primary_build {
                build_match += 1;
            }
        }
        if let Some(w) = c.top_weapon {
            weapon_n += 1;
            if primary_weapon == Some(w) {
                weapon_match += 1;
            }
        }
        if c.id != s.id {
            for m in c.mates {
                *mate_freq.entry(m.to_lowercase()).or_default() += 1;
            }
        }
    }

    let recurring_mates = this_mates.iter().filter(|m| mate_freq.get(&m.to_lowercase()).copied().unwrap_or(0) >= 1).count();
    let party_size = Some((1 + recurring_mates).min(6) as u8);
    let w_share = (weapon_n > 0 && primary_weapon.is_some()).then(|| weapon_match as f32 / weapon_n as f32);
    let b_share = (build_n > 0 && primary_build.is_some()).then(|| build_match as f32 / build_n as f32);
    (w_share, b_share, exp_bucket(total_finished), party_size)
}

fn session_build(s: &Session, comp: &crate::company::Company) -> Option<char> {
    comp.build.or_else(|| {
        s.matches
            .iter()
            .flat_map(|m| m.lobby.players.iter())
            .find(|p| p.is_player)
            .and_then(|p| p.build)
    })
}

/// Builds all strictly zero-PII v2 submissions from `all`, computing `company()`
/// once per session (O(N) instead of O(N^2)).
pub fn build_all(all: &[Session], app_version: &str, cohort_hash: Option<&str>, ruby_cutoff_rs: Option<i32>) -> Vec<SubmissionV2> {
    let companies: Vec<crate::company::Company> = all.iter().map(company).collect();
    let ctxs: Vec<SessionSummaryCtx<'_>> = all
        .iter()
        .zip(companies.iter())
        .map(|(s, c)| SessionSummaryCtx {
            id: &s.id,
            started_ms: s.started_ms,
            private: s.private,
            finished: s.ended_ms.is_some(),
            build: session_build(s, c),
            top_weapon: c.weapons.iter().max_by_key(|(_, n)| *n).map(|(w, _)| w.as_str()),
            mates: &c.mates,
        })
        .collect();
    all.iter()
        .zip(companies.iter())
        .filter_map(|(s, comp)| from_session_with_ctx(s, comp, &ctxs, app_version, cohort_hash, ruby_cutoff_rs))
        .collect()
}

/// Builds a strictly zero-PII v2 submission from a finished, non-private `Session`.
pub fn from_session(s: &Session, all: &[Session], app_version: &str, cohort_hash: Option<&str>, ruby_cutoff_rs: Option<i32>) -> Option<SubmissionV2> {
    if s.private {
        return None;
    }
    s.ended_ms?;
    let comp = company(s);
    let companies: Vec<crate::company::Company> = all.iter().map(company).collect();
    let ctxs: Vec<SessionSummaryCtx<'_>> = all
        .iter()
        .zip(companies.iter())
        .map(|(x, c)| SessionSummaryCtx {
            id: &x.id,
            started_ms: x.started_ms,
            private: x.private,
            finished: x.ended_ms.is_some(),
            build: session_build(x, c),
            top_weapon: c.weapons.iter().max_by_key(|(_, n)| *n).map(|(w, _)| w.as_str()),
            mates: &c.mates,
        })
        .collect();
    from_session_with_ctx(s, &comp, &ctxs, app_version, cohort_hash, ruby_cutoff_rs)
}

fn from_session_with_ctx(
    s: &Session,
    comp: &crate::company::Company,
    ctxs: &[SessionSummaryCtx<'_>],
    app_version: &str,
    cohort_hash: Option<&str>,
    ruby_cutoff_rs: Option<i32>,
) -> Option<SubmissionV2> {
    if s.private {
        return None;
    }
    let ended_ms = s.ended_ms?;

    let played_hour = chrono::DateTime::from_timestamp_millis(s.started_ms)
        .map(|d| d.format("%Y-%m-%dT%H:00:00Z").to_string())
        .unwrap_or_default();
    let bucket_5m = chrono::DateTime::from_timestamp_millis((s.started_ms / 300_000) * 300_000)
        .map(|d| d.format("%Y-%m-%dT%H:%M").to_string())
        .unwrap_or_default();

    let rs = s.ranked.as_ref().and_then(|r| r.rs_after.or(r.rs_start).or(r.rs_before));
    let sub_rank_tier = rs.map(|v| rank_tier(v, ruby_cutoff_rs).to_string());

    // Lobby RS distribution & console ratio across all scoreboard-visible players.
    let mut lobby_rs: Vec<i32> = Vec::new();
    let mut console_seen = 0usize;
    let mut console_yes = 0usize;
    for m in &s.matches {
        for r in &m.roster_reads {
            for row in &r.rows {
                if let Some(v) = row.rs {
                    lobby_rs.push(v);
                }
            }
        }
        for p in &m.lobby.players {
            if let Some(c) = p.console {
                console_seen += 1;
                if c {
                    console_yes += 1;
                }
            }
        }
    }
    lobby_rs.sort_unstable();
    let lobby_rs_median = (!lobby_rs.is_empty()).then(|| round_to(lobby_rs[lobby_rs.len() / 2], 500));
    let lobby_rs_min = lobby_rs.first().map(|&v| round_to(v, 500));
    let lobby_rs_max = lobby_rs.last().map(|&v| round_to(v, 500));
    let lobby_console_pct = (console_seen > 0).then(|| console_yes as f32 / console_seen as f32);

    // Primary weapon: killfeed elims first, falling back to HUD equipped weapon (fixes 0-elim bias).
    let primary_weapon = comp
        .weapons
        .iter()
        .max_by_key(|(_, n)| *n)
        .map(|(w, _)| w.clone())
        .or_else(|| s.matches.iter().flat_map(|m| m.equipped_weapons.iter()).next().cloned());

    // Detect swaps across rounds.
    let mut round_weapons: Vec<&str> = Vec::new();
    let mut round_builds: Vec<char> = Vec::new();
    for m in &s.matches {
        if let Some(w) = m.equipped_weapons.first() {
            round_weapons.push(w.as_str());
        } else if let Some(w) = m.kills.iter().filter(|k| k.player_involved && !k.revive && !k.duplicate).find_map(|k| k.weapon.as_deref()) {
            round_weapons.push(w);
        }
        if let Some(b) = m.lobby.players.iter().find(|p| p.is_player).and_then(|p| p.build) {
            round_builds.push(b);
        }
    }
    let swapped_weapon = round_weapons.windows(2).any(|w| w[0] != w[1]);
    let swapped_build = round_builds.windows(2).any(|w| w[0] != w[1]);

    let primary_build = session_build(s, comp);
    let (weapon_share_30d, build_share_30d, player_exp_bucket, party_size) =
        local_context_cached(s, ctxs, &comp.mates, primary_build, primary_weapon.as_deref());

    let tr_all = troubles(s);
    let mut rounds = Vec::with_capacity(s.matches.len());

    for (ri, m) in s.matches.iter().enumerate() {
        let round_stage = if !s.tournament || s.matches.len() <= 1 {
            "single"
        } else if s.tournament && ri == 2 {
            "final"
        } else {
            "knockout"
        };

        // Team slot mapping: 0 = own team, 1..=3 = other teams.
        let mut slot_map: HashMap<String, u8> = HashMap::new();
        let mut next_slot = 1u8;
        let mut teams_out = Vec::new();
        let mut team_cash_list: Vec<i64> = Vec::new();

        let mut ranked_cash: Vec<(String, i64)> = m.lobby.teams.iter().filter_map(|t| Some((t.slot.clone(), t.cash?))).collect();
        ranked_cash.sort_by(|a, b| b.1.cmp(&a.1));

        for t in &m.lobby.teams {
            let slot_id = if t.own || t.slot == OWN_SLOT {
                slot_map.insert(t.slot.clone(), 0);
                0
            } else {
                let id = next_slot.min(3);
                slot_map.insert(t.slot.clone(), id);
                next_slot = next_slot.saturating_add(1);
                id
            };
            if let Some(c) = t.cash {
                team_cash_list.push(c);
            }
            let mut builds: Vec<char> = m
                .lobby
                .players
                .iter()
                .filter(|p| p.team.as_deref() == Some(t.slot.as_str()))
                .filter_map(|p| p.build)
                .collect();
            let had_leaver = m.lobby.players.iter().any(|p| p.team.as_deref() == Some(t.slot.as_str()) && p.left_ms.is_some());
            let had_backfill = m.lobby.players.iter().any(|p| p.team.as_deref() == Some(t.slot.as_str()) && p.joined_ms.is_some());
            let wipes_dealt = m.lobby.events.iter().filter(|e| e.kind == crate::lobby::LobbyEventKind::Wipe && e.by_team.as_deref() == Some(t.slot.as_str())).count() as u32;
            let round_placement = ranked_cash.iter().position(|(s, _)| s == &t.slot).map(|idx| (idx + 1) as u8);
            teams_out.push(RoundTeamV2 {
                team_slot: slot_id,
                is_own_team: t.own || t.slot == OWN_SLOT,
                comp: canonical_comp(&mut builds),
                team_cash: t.cash,
                team_kills: t.kills,
                team_deaths: t.deaths,
                wipes_suffered: t.wipes,
                wipes_dealt,
                had_leaver,
                had_backfill,
                round_placement,
            });
        }

        // Lookup maps for anonymous player build/weapon/is_player.
        let mut build_by_name: HashMap<String, char> = HashMap::new();
        let mut weapon_counts_by_name: HashMap<String, HashMap<String, u32>> = HashMap::new();
        for p in &m.lobby.players {
            if let Some(b) = p.build {
                build_by_name.insert(p.name.to_lowercase(), b);
            }
        }
        for k in m.kills.iter().filter(|k| !k.duplicate && !k.revive && !k.team_wipe && !k.self_kill) {
            if let (Some(killer), Some(w)) = (k.killer.as_deref(), k.weapon.as_deref()) {
                *weapon_counts_by_name.entry(killer.to_lowercase()).or_default().entry(w.to_string()).or_default() += 1;
            }
        }

        let mut players_out = Vec::with_capacity(m.lobby.players.len());
        for (pi, p) in m.lobby.players.iter().enumerate() {
            let team_slot = p.team.as_deref().and_then(|ts| slot_map.get(ts).copied()).unwrap_or(if p.is_player { 0 } else { 1 });
            let w_map = weapon_counts_by_name.get(&p.name.to_lowercase());
            let mut weapons_used: Vec<String> = Vec::new();
            let mut player_spec = p.specialization.clone();
            let mut player_gadgets: Vec<String> = p.gadgets.clone();
            if p.is_player {
                if player_spec.is_none() {
                    player_spec = m.specializations.first().cloned();
                }
                for g in &m.gadgets {
                    if !player_gadgets.contains(g) {
                        player_gadgets.push(g.clone());
                    }
                }
            }
            if let Some(wm) = w_map {
                for item in wm.keys() {
                    match crate::loadout::classify_item(item) {
                        Some(info) if info.kind == "specialization" => {
                            if player_spec.is_none() {
                                player_spec = Some(info.name.clone());
                            }
                        }
                        Some(info) if info.kind == "gadget" => {
                            if !player_gadgets.contains(&info.name) {
                                player_gadgets.push(info.name.clone());
                            }
                        }
                        _ => {
                            if item != "Quick Melee" && !weapons_used.contains(item) {
                                weapons_used.push(item.clone());
                            }
                        }
                    }
                }
            }
            let equipped_weapon = if p.is_player { m.equipped_weapons.first().cloned() } else { None };
            if let Some(ew) = &equipped_weapon {
                if !weapons_used.contains(ew) {
                    weapons_used.push(ew.clone());
                }
            }
            weapons_used.sort();
            player_gadgets.sort();
            let primary_w = w_map
                .and_then(|wm| {
                    wm.iter()
                        .filter(|(w, _)| crate::loadout::is_weapon(w))
                        .max_by_key(|(_, c)| *c)
                        .map(|(w, _)| w.clone())
                })
                .or_else(|| equipped_weapon.clone())
                .or_else(|| w_map.and_then(|wm| wm.iter().max_by_key(|(_, c)| *c).map(|(w, _)| w.clone())));
            let player_rs = if p.is_player { rs } else { None };
            players_out.push(RoundPlayerV2 {
                team_slot,
                player_slot: pi.min(u8::MAX as usize) as u8,
                is_submitter: p.is_player,
                confirmed_board: p.confirmed,
                build: p.build,
                console: p.console,
                rs_bucket: player_rs.map(|v| round_to(v, 500)),
                rank_tier: player_rs.map(|v| rank_tier(v, ruby_cutoff_rs).to_string()),
                equipped_weapon,
                primary_weapon: primary_w,
                weapons_used,
                specialization: player_spec,
                gadgets: player_gadgets,
                elims: p.stats.as_ref().and_then(|st| st.elims),
                deaths: p.stats.as_ref().and_then(|st| st.deaths),
                assists: p.stats.as_ref().and_then(|st| st.assists),
                revives: p.stats.as_ref().and_then(|st| st.revives),
                combat: p.stats.as_ref().and_then(|st| st.combat),
                support: p.stats.as_ref().and_then(|st| st.support),
                objective: p.stats.as_ref().and_then(|st| st.objective),
                left_early: p.left_ms.is_some(),
            });
        }

        // Aggregated killfeed interactions (weapon x killer_build x victim_build).
        let me_name = m.lobby.players.iter().find(|p| p.is_player).map(|p| p.name.to_lowercase());
        let valid_kills: Vec<_> = m.kills.iter().filter(|k| !k.duplicate && !k.revive && !k.team_wipe && !k.self_kill).collect();
        let revives: Vec<_> = m.kills.iter().filter(|k| !k.duplicate && k.revive).collect();
        let wipe_times: Vec<i64> = m.lobby.events.iter().filter(|e| e.kind == crate::lobby::LobbyEventKind::Wipe).map(|e| e.t_ms).collect();

        #[allow(clippy::type_complexity)]
        let mut inter_map: BTreeMap<(String, Option<char>, Option<char>, bool, bool), WeaponInteractionV2> = BTreeMap::new();
        for k in &valid_kills {
            let Some(w) = k.weapon.as_deref() else { continue };
            let kl = k.killer.as_deref().map(str::to_lowercase);
            let vl = k.victim.as_deref().map(str::to_lowercase);
            let kb = kl.as_ref().and_then(|n| build_by_name.get(n).copied());
            let vb = vl.as_ref().and_then(|n| build_by_name.get(n).copied());
            let k_sub = me_name.is_some() && kl == me_name;
            let v_sub = me_name.is_some() && vl == me_name;
            let key = (w.to_string(), kb, vb, k_sub, v_sub);
            let entry = inter_map.entry(key).or_insert_with(|| WeaponInteractionV2 {
                weapon_id: w.to_string(),
                killer_build: kb,
                victim_build: vb,
                killer_is_sub: k_sub,
                victim_is_sub: v_sub,
                kills: 0,
                headshot_kills: 0,
                quick_revived: 0,
                traded: 0,
                wipe_finishes: 0,
                multi_attacker_deaths: 0,
                avg_damage_taken: None,
            });
            entry.kills += 1;
            if k.headshot {
                entry.headshot_kills += 1;
            }
            if let Some(vn) = vl.as_deref() {
                if revives.iter().any(|r| r.t_ms > k.t_ms && r.t_ms - k.t_ms <= 10_000 && r.victim.as_deref().map(str::to_lowercase).as_deref() == Some(vn)) {
                    entry.quick_revived += 1;
                }
            }
            if let Some(kn) = kl.as_deref() {
                if valid_kills.iter().any(|o| o.t_ms >= k.t_ms && o.t_ms - k.t_ms <= 3_000 && o.victim.as_deref().map(str::to_lowercase).as_deref() == Some(kn)) {
                    entry.traded += 1;
                }
            }
            if wipe_times.iter().any(|&wt| (wt - k.t_ms).abs() <= 1_500) {
                entry.wipe_finishes += 1;
            }
            if v_sub {
                if let Some(dr) = m.death_recaps.iter().find(|d| (d.t_ms - k.t_ms).abs() <= 10_000) {
                    if dr.attackers >= 2 {
                        entry.multi_attacker_deaths += 1;
                    }
                    entry.avg_damage_taken = Some(match entry.avg_damage_taken {
                        Some(prev) => (prev + dr.total_damage) / 2,
                        None => dr.total_damage,
                    });
                }
            }
        }

        let cost_of = |kind: CostKind| tr_all.iter().filter(|t| t.kind == kind && t.worst.round == ri).map(|t| t.times).sum::<u32>();
        let cashout_count = |kind: CashoutEventKind| m.cashout_events.iter().filter(|c| c.kind == kind).count() as u32;

        rounds.push(RoundV2 {
            round_index: m.index,
            round_stage: round_stage.to_string(),
            map: m.map.clone(),
            map_variant: m.map_variant.clone(),
            weather: m.weather.clone(),
            world_events: m.world_events.clone(),
            duration_s: m.ended_ms.map(|e| ((e - m.started_ms) / 1000).max(0)),
            result: m.end_kind,
            team_count: m.lobby.team_count,
            two_sides: m.lobby.two_sides,
            cashouts_started: cashout_count(CashoutEventKind::Started),
            cashouts_stolen: cashout_count(CashoutEventKind::Stolen),
            cashouts_defended: cashout_count(CashoutEventKind::Completed),
            doubled_cashouts: cashout_count(CashoutEventKind::Doubled),
            elims: m.stats.elims,
            deaths: m.stats.deaths,
            assists: m.stats.assists,
            revives: m.stats.revives,
            combat: m.stats.combat,
            support: m.stats.support,
            objective: m.stats.objective,
            cost_wiped: cost_of(CostKind::Wiped),
            cost_lost_fight: cost_of(CostKind::LostFight),
            cost_late_death: cost_of(CostKind::Late),
            cost_same_player: cost_of(CostKind::SamePlayer),
            cost_died_again: cost_of(CostKind::Again),
            teams: teams_out,
            players: players_out,
            weapon_interactions: inter_map.into_values().collect(),
        });

        let _ = team_cash_list;
    }

    let r1_cash = s.matches.first().map(|m| {
        let mut c: Vec<i64> = m.lobby.teams.iter().filter_map(|t| t.cash).collect();
        c.sort_unstable_by(|a, b| b.cmp(a));
        c.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",")
    }).unwrap_or_default();
    let lobby_fingerprint = (!bucket_5m.is_empty()).then(|| {
        format!("{}|{}|{}|{r1_cash}", bucket_5m, s.mode.as_deref().unwrap_or(""), s.map.as_deref().unwrap_or(""))
    });

    let reactions_laugh = s.reactions.iter().filter(|r| r.kind == ReactionKind::Laugh).count() as u32;
    let reactions_shout = s.reactions.iter().filter(|r| r.kind == ReactionKind::Shout).count() as u32;

    Some(SubmissionV2 {
        schema_version: SCHEMA,
        source_id: SOURCE_ID.to_string(),
        app_version: app_version.to_string(),
        logic_version: s.logic,
        submission_hash: submission_hash(&s.id, s.started_ms),
        played_hour,
        mode: s.mode.clone(),
        tournament: s.tournament,
        rounds_played: s.matches.len(),
        duration_s: Some(((ended_ms - s.started_ms) / 1000).max(0)),
        result: s.result,
        placement: s.ranked.as_ref().and_then(|r| r.placement),
        rank_tier: sub_rank_tier,
        rs_bucket: rs.map(|v| round_to(v, 500)),
        team_seed: s.ranked.as_ref().and_then(|r| r.seed),
        skill_spread: s.ranked.as_ref().and_then(|r| r.skill_spread.clone()),
        rs_base: s.ranked.as_ref().and_then(|r| r.base),
        rs_perf_bonus: s.ranked.as_ref().and_then(|r| r.perf_bonus),
        lobby_rs_median,
        lobby_rs_min,
        lobby_rs_max,
        lobby_console_pct,
        cohort_hash: cohort_hash.map(|c| short_hash(&format!("cohort:{c}"))),
        party_size,
        player_exp_bucket: player_exp_bucket.to_string(),
        primary_build,
        primary_weapon,
        weapon_share_30d: w_share_round(weapon_share_30d),
        build_share_30d: w_share_round(build_share_30d),
        swapped_weapon,
        swapped_build,
        feeling: s.feeling.filter(|f| (1..=5).contains(f)),
        feeling_tags: s.feeling_tags.clone(),
        feeling_source: s.feeling_source.clone(),
        feeling_delay_s: s.feeling_delay_s,
        reactions_laugh,
        reactions_shout,
        calibrated: s.totals.calibrated,
        scoreboard_reads: s.totals.scoreboard_reads,
        settled: s.settled,
        from_video: false,
        lobby_fingerprint,
        rounds,
    })
}

fn w_share_round(v: Option<f32>) -> Option<f32> {
    v.map(|x| (x * 100.0).round() / 100.0)
}

// ============================================================================
// Enriched Community Rollup v2 (Transparency + Deep Analysis)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BucketStat {
    pub key: String,
    pub matches: usize,
    pub decided: usize,
    pub wins: usize,
    pub wr_lo: Option<f32>,
    pub wr_hi: Option<f32>,
    pub elims: i64,
    pub deaths: i64,
    pub combat: i64,
    pub support: i64,
    pub objective: i64,
    pub feeling_sum: u64,
    pub feeling_n: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SpecialistStat {
    pub weapon_id: String,
    pub specialist_matches: usize,
    pub specialist_wins: usize,
    pub specialist_wr_lo: Option<f32>,
    pub specialist_wr_hi: Option<f32>,
    pub flex_matches: usize,
    pub flex_wins: usize,
    pub flex_wr_lo: Option<f32>,
    pub flex_wr_hi: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpportunityStat {
    pub weapon_id: String,
    pub teammate_rounds: usize,
    pub avg_mate_deaths: f32,
    pub avg_team_wipes: f32,
    pub avg_lost_fights: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MatchupStat {
    pub weapon_id: String,
    pub killer_build: Option<char>,
    pub victim_build: Option<char>,
    pub kills: u32,
    pub headshot_kills: u32,
    pub quick_revived: u32,
    pub traded: u32,
    pub wipe_finishes: u32,
    pub multi_attacker_deaths: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FrustrationStat {
    pub weapon_id: String,
    pub win_rated: usize,
    pub win_avg_feeling: Option<f32>,
    pub loss_rated: usize,
    pub loss_avg_feeling: Option<f32>,
    pub frustrated_reports: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CommunityFilter {
    pub days: Option<u32>,
    #[serde(default)]
    pub season: Option<u32>,
    #[serde(default)]
    pub patch: Option<String>,
    pub mode: Option<String>,
    pub build: Option<char>,
    #[serde(default, alias = "rankTier")]
    pub rank_tier: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TeamCompStat {
    pub comp: String,
    pub team_size: usize,
    pub rounds: usize,
    pub decided: usize,
    pub wins: usize,
    pub wr_lo: Option<f32>,
    pub wr_hi: Option<f32>,
    pub avg_cash: Option<f32>,
    pub avg_wipes: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompMatchupStat {
    pub team_size: usize,
    pub comp: String,
    pub vs_comp: String,
    pub matches: usize,
    pub wins: usize,
    pub wr: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SynergyStat {
    pub anchor: String,
    pub build: Option<char>,
    pub partner_kind: String,
    pub partner: String,
    pub matches: usize,
    pub decided: usize,
    pub wins: usize,
    pub wr_lo: Option<f32>,
    pub wr_hi: Option<f32>,
    pub wr_lift: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PatchImpactStat {
    pub patch_version: String,
    pub entity_type: String,
    pub entity_name: String,
    pub change_kind: String,
    pub pre_matches: usize,
    pub pre_wr: Option<f32>,
    pub post_matches: usize,
    pub post_wr: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BaselineStatus {
    pub ready: bool,
    pub min_contributors: usize,
    pub min_matches: usize,
    pub contributors: usize,
    pub matches: usize,
}

/// Filters submissions by season/patch/period, mode, build, and rank tier before aggregation.
pub fn filter_submissions(rows: &[SubmissionV2], filter: &CommunityFilter, now_ms: i64) -> Vec<SubmissionV2> {
    let time_window: Option<(i64, Option<i64>)> = if let Some(pv) = filter.patch.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        crate::patches::patch_window(pv)
    } else if let Some(sn) = filter.season.filter(|&s| s > 0) {
        crate::patches::season_window(sn)
    } else {
        filter.days.filter(|&d| d > 0).map(|d| (now_ms - (d as i64) * 86_400_000, None))
    };
    let mode_f = filter.mode.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
    let build_f = filter.build.map(|c| c.to_ascii_uppercase()).filter(|c| matches!(c, 'L' | 'M' | 'H'));
    let rank_f = filter.rank_tier.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);

    rows.iter()
        .filter(|r| {
            if let Some((start_ms, end_ms)) = time_window {
                let played = chrono::DateTime::parse_from_rfc3339(&r.played_hour)
                    .map(|dt| dt.timestamp_millis())
                    .unwrap_or(i64::MIN);
                if played < start_ms || end_ms.is_some_and(|e| played >= e) {
                    return false;
                }
            }
            if let Some(m) = &mode_f {
                if r.mode.as_deref().map(str::to_lowercase).as_deref() != Some(m.as_str()) {
                    return false;
                }
            }
            if let Some(b) = build_f {
                if r.primary_build.map(|c| c.to_ascii_uppercase()) != Some(b) {
                    return false;
                }
            }
            if let Some(rk) = &rank_f {
                if r.rank_tier.as_deref().map(str::to_lowercase).as_deref() != Some(rk.as_str()) {
                    return false;
                }
            }
            true
        })
        .cloned()
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WeaponMetaPoint {
    pub weapon_id: String,
    pub build: Option<char>,
    pub matches: usize,
    pub decided: usize,
    pub wins: usize,
    pub wr_lo: Option<f32>,
    pub wr_hi: Option<f32>,
    pub pick_share: f32,
    pub elims_per_match: f32,
    pub deaths_to_weapon: u32,
    pub frustrated_reports: usize,
    pub avg_enemy_feeling: Option<f32>,
    pub unfairness_score: f32,
    pub unfairness_has_feel: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DataSourceMeta {
    pub source_id: String,
    pub display_name: String,
    pub matches: usize,
    pub attribution_url: Option<String>,
    pub license: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CommunityRollupV2 {
    pub schema_version: u32,
    pub updated_at: String,
    pub total_matches: usize,
    pub total_wins: usize,
    pub total_decided: usize,
    pub total_elims: i64,
    pub total_deaths: i64,
    pub total_assists: i64,
    pub total_revives: i64,
    pub rated_matches: usize,
    pub avg_feeling: Option<f32>,
    pub feeling_counts: [usize; 5],
    pub maps: Vec<BucketStat>,
    pub modes: Vec<BucketStat>,
    pub builds: Vec<BucketStat>,
    pub weapons: Vec<BucketStat>,
    pub ranks: Vec<BucketStat>,
    pub specialist_vs_flex: Vec<SpecialistStat>,
    pub opportunity_cost: Vec<OpportunityStat>,
    pub matchups: Vec<MatchupStat>,
    pub social_carrying_capacity: Vec<FrustrationStat>,
    #[serde(default)]
    pub weapon_meta: Vec<WeaponMetaPoint>,
    #[serde(default)]
    pub baseline: Option<BaselineStatus>,
    #[serde(default)]
    pub ruby_cutoff_rs: Option<i32>,
    #[serde(default)]
    pub available_seasons: Vec<u32>,
    #[serde(default)]
    pub available_patches: Vec<crate::patches::PatchInfo>,
    #[serde(default)]
    pub team_comps: Vec<TeamCompStat>,
    #[serde(default)]
    pub comp_matchups: Vec<CompMatchupStat>,
    #[serde(default)]
    pub loadout_synergies: Vec<SynergyStat>,
    #[serde(default)]
    pub patch_impacts: Vec<PatchImpactStat>,
    pub sources: Vec<DataSourceMeta>,
}

fn build_name(c: char) -> &'static str {
    match c {
        'L' => "Light",
        'M' => "Medium",
        'H' => "Heavy",
        _ => "Unknown",
    }
}

fn push_bucket(map: &mut BTreeMap<String, BucketStat>, key: &str, r: &SubmissionV2) {
    let e = map.entry(key.to_string()).or_insert_with(|| BucketStat {
        key: key.to_string(),
        matches: 0,
        decided: 0,
        wins: 0,
        wr_lo: None,
        wr_hi: None,
        elims: 0,
        deaths: 0,
        combat: 0,
        support: 0,
        objective: 0,
        feeling_sum: 0,
        feeling_n: 0,
    });
    e.matches += 1;
    if matches!(r.result, Some(EndKind::Victory | EndKind::Out)) {
        e.decided += 1;
    }
    if r.result == Some(EndKind::Victory) {
        e.wins += 1;
    }
    for rd in &r.rounds {
        e.elims += rd.elims;
        e.deaths += rd.deaths;
        e.combat += rd.combat.unwrap_or(0);
        e.support += rd.support.unwrap_or(0);
        e.objective += rd.objective.unwrap_or(0);
    }
    if let Some(f) = r.feeling {
        e.feeling_sum += f as u64;
        e.feeling_n += 1;
    }
}

fn finalize_buckets(map: BTreeMap<String, BucketStat>) -> Vec<BucketStat> {
    let mut v: Vec<BucketStat> = map
        .into_values()
        .map(|mut b| {
            if let Some((lo, hi)) = wilson_ci(b.wins, b.decided) {
                b.wr_lo = Some(lo);
                b.wr_hi = Some(hi);
            }
            b
        })
        .collect();
    v.sort_by(|a, b| b.matches.cmp(&a.matches).then_with(|| a.key.cmp(&b.key)));
    v
}

fn push_player_bucket(
    map: &mut BTreeMap<String, BucketStat>,
    key: &str,
    win: bool,
    decided: bool,
    elims: i64,
    deaths: i64,
    combat: i64,
    support: i64,
    objective: i64,
) {
    let e = map.entry(key.to_string()).or_insert_with(|| BucketStat {
        key: key.to_string(),
        matches: 0,
        decided: 0,
        wins: 0,
        wr_lo: None,
        wr_hi: None,
        elims: 0,
        deaths: 0,
        combat: 0,
        support: 0,
        objective: 0,
        feeling_sum: 0,
        feeling_n: 0,
    });
    e.matches += 1;
    if decided {
        e.decided += 1;
    }
    if win {
        e.wins += 1;
    }
    e.elims += elims;
    e.deaths += deaths;
    e.combat += combat;
    e.support += support;
    e.objective += objective;
}

/// Aggregates v2 submissions (defaults to submitter scope for backwards compatibility).
pub fn summarize_v2(rows: &[SubmissionV2]) -> CommunityRollupV2 {
    summarize_v2_scoped(rows, false)
}

/// Aggregates v2 submissions into dashboard & deep-analysis views.
/// When `lobby_scope` is true, `builds`, `weapons`, and `weapon_meta` use
/// non-submitter lobby players (`!p.is_submitter`) to eliminate single-player
/// loadout skew (falling back to the submitter when a round has no parsed lobby).
pub fn summarize_v2_scoped(rows: &[SubmissionV2], lobby_scope: bool) -> CommunityRollupV2 {
    let (mut maps, mut modes, mut builds, mut weapons, mut ranks) = (
        BTreeMap::new(),
        BTreeMap::new(),
        BTreeMap::new(),
        BTreeMap::new(),
        BTreeMap::new(),
    );
    let mut spec_map: BTreeMap<String, (usize, usize, usize, usize)> = BTreeMap::new();
    let mut opp_map: BTreeMap<String, (usize, i64, u32, u32)> = BTreeMap::new();
    let mut match_map: BTreeMap<(String, Option<char>, Option<char>), MatchupStat> = BTreeMap::new();
    let mut frust_map: BTreeMap<String, (usize, u64, usize, u64, usize)> = BTreeMap::new();
    let mut weapon_builds: HashMap<String, BTreeMap<char, usize>> = HashMap::new();
    let mut deaths_to_weapon: HashMap<String, u32> = HashMap::new();
    let mut comp_map: BTreeMap<(usize, String), (usize, usize, usize, f64, usize, u32)> = BTreeMap::new();
    let mut comp_vs_map: BTreeMap<(usize, String, String), (usize, usize)> = BTreeMap::new();
    let mut syn_map: BTreeMap<(String, String, String), (Option<char>, usize, usize, usize)> = BTreeMap::new();
    let mut anchor_totals: HashMap<String, (usize, usize, usize)> = HashMap::new();
    let mut pre_patch_w: HashMap<String, (usize, usize, usize)> = HashMap::new();
    let mut post_patch_w: HashMap<String, (usize, usize, usize)> = HashMap::new();

    let active_patch = crate::patches::archive()
        .patches
        .iter()
        .find(|p| p.change_count > 0 && p.season == 12)
        .or_else(|| crate::patches::archive().patches.iter().find(|p| p.change_count > 0));
    let active_patch_ms = active_patch
        .and_then(|p| chrono::DateTime::parse_from_rfc3339(&p.released_at).ok())
        .map(|dt| dt.timestamp_millis());

    let (mut total_wins, mut total_decided) = (0usize, 0usize);
    let (mut total_elims, mut total_deaths, mut total_assists, mut total_revives) = (0i64, 0i64, 0i64, 0i64);
    let (mut feeling_sum, mut feeling_n) = (0u64, 0usize);
    let mut feeling_counts = [0usize; 5];

    for r in rows {
        if matches!(r.result, Some(EndKind::Victory | EndKind::Out)) {
            total_decided += 1;
        }
        if r.result == Some(EndKind::Victory) {
            total_wins += 1;
        }
        for rd in &r.rounds {
            total_elims += rd.elims;
            total_deaths += rd.deaths;
            total_assists += rd.assists;
            total_revives += rd.revives;
        }
        if let Some(f) = r.feeling {
            feeling_sum += f as u64;
            feeling_n += 1;
            if (1..=5).contains(&f) {
                feeling_counts[(f - 1) as usize] += 1;
            }
        }
        if let Some(m) = r.rounds.first().and_then(|rd| rd.map.as_deref()) {
            push_bucket(&mut maps, m, r);
        }
        if let Some(md) = r.mode.as_deref() {
            push_bucket(&mut modes, md, r);
        }
        if let Some(rk) = r.rank_tier.as_deref() {
            push_bucket(&mut ranks, rk, r);
        }
        let mut seen_weapons: BTreeSet<&str> = BTreeSet::new();
        if let Some(w) = r.primary_weapon.as_deref() {
            if let Some(share) = r.weapon_share_30d {
                let s_ent = spec_map.entry(w.to_string()).or_default();
                let decided = matches!(r.result, Some(EndKind::Victory | EndKind::Out));
                if decided {
                    if share >= 0.60 {
                        s_ent.0 += 1;
                        if r.result == Some(EndKind::Victory) {
                            s_ent.1 += 1;
                        }
                    } else if share < 0.20 {
                        s_ent.2 += 1;
                        if r.result == Some(EndKind::Victory) {
                            s_ent.3 += 1;
                        }
                    }
                }
            }
        }
        if !lobby_scope {
            if let Some(b) = r.primary_build {
                push_bucket(&mut builds, build_name(b), r);
            }
            if let Some(w) = r.primary_weapon.as_deref() {
                seen_weapons.insert(w);
                if let Some(b) = r.primary_build.filter(|c| matches!(c.to_ascii_uppercase(), 'L' | 'M' | 'H')) {
                    *weapon_builds.entry(w.to_string()).or_default().entry(b.to_ascii_uppercase()).or_default() += 1;
                }
            }
        } else {
            let mut saw_lobby = false;
            for rd in &r.rounds {
                let place_by_slot: HashMap<u8, Option<u8>> = rd.teams.iter().map(|t| (t.team_slot, t.round_placement)).collect();
                let others: Vec<_> = rd.players.iter().filter(|p| !p.is_submitter).collect();
                if others.is_empty() {
                    continue;
                }
                saw_lobby = true;
                for p in others {
                    let pl = place_by_slot.get(&p.team_slot).copied().flatten();
                    let p_dec = pl.is_some();
                    let p_win = pl == Some(1);
                    if let Some(b) = p.build.filter(|c| matches!(c.to_ascii_uppercase(), 'L' | 'M' | 'H')) {
                        push_player_bucket(
                            &mut builds,
                            build_name(b.to_ascii_uppercase()),
                            p_win,
                            p_dec,
                            p.elims.unwrap_or(0),
                            p.deaths.unwrap_or(0),
                            p.combat.unwrap_or(0),
                            p.support.unwrap_or(0),
                            p.objective.unwrap_or(0),
                        );
                    }
                    if let Some(pw) = p.primary_weapon.as_deref().or(p.equipped_weapon.as_deref()) {
                        push_player_bucket(
                            &mut weapons,
                            pw,
                            p_win,
                            p_dec,
                            p.elims.unwrap_or(0),
                            p.deaths.unwrap_or(0),
                            p.combat.unwrap_or(0),
                            p.support.unwrap_or(0),
                            p.objective.unwrap_or(0),
                        );
                        if let Some(b) = p.build.filter(|c| matches!(c.to_ascii_uppercase(), 'L' | 'M' | 'H')) {
                            *weapon_builds.entry(pw.to_string()).or_default().entry(b.to_ascii_uppercase()).or_default() += 1;
                        }
                    }
                }
            }
            if !saw_lobby {
                if let Some(b) = r.primary_build {
                    push_bucket(&mut builds, build_name(b), r);
                }
                if let Some(w) = r.primary_weapon.as_deref() {
                    seen_weapons.insert(w);
                    if let Some(b) = r.primary_build.filter(|c| matches!(c.to_ascii_uppercase(), 'L' | 'M' | 'H')) {
                        *weapon_builds.entry(w.to_string()).or_default().entry(b.to_ascii_uppercase()).or_default() += 1;
                    }
                }
            }
        }
        for rd in &r.rounds {
            let sub_ms = chrono::DateTime::parse_from_rfc3339(&r.played_hour)
                .map(|dt| dt.timestamp_millis())
                .unwrap_or(0);
            let is_post_patch = active_patch_ms.is_some_and(|pm| sub_ms >= pm);
            let is_5v5 = rd.two_sides || (rd.teams.len() == 2 && rd.players.len() >= 8);
            let place_by_slot: HashMap<u8, Option<u8>> = rd.teams.iter().map(|t| (t.team_slot, t.round_placement)).collect();

            // Team compositions & head-to-head matchups.
            let mut clean_comps: Vec<(usize, String, Option<u8>)> = Vec::new();
            for t in &rd.teams {
                let Some(raw_comp) = t.comp.as_deref() else { continue };
                let mut letters: Vec<char> = raw_comp
                    .chars()
                    .map(|c| c.to_ascii_uppercase())
                    .filter(|c| matches!(c, 'L' | 'M' | 'H'))
                    .collect();
                let valid = if is_5v5 { (4..=5).contains(&letters.len()) } else { letters.len() == 3 };
                if !valid {
                    continue;
                }
                letters.sort_unstable();
                let cc: String = letters.into_iter().collect();
                let size = cc.len();
                let ce = comp_map.entry((size, cc.clone())).or_default();
                ce.0 += 1;
                if let Some(pl) = t.round_placement {
                    ce.1 += 1;
                    if pl == 1 {
                        ce.2 += 1;
                    }
                }
                if let Some(cash) = t.team_cash {
                    ce.3 += cash as f64;
                    ce.4 += 1;
                }
                ce.5 += t.wipes_suffered;
                clean_comps.push((size, cc, t.round_placement));
            }
            for i in 0..clean_comps.len() {
                for j in 0..clean_comps.len() {
                    if i == j {
                        continue;
                    }
                    let (sa, ref ca, pa) = clean_comps[i];
                    let (sb, ref cb, pb) = clean_comps[j];
                    if sa != sb || ca == cb {
                        continue;
                    }
                    if let (Some(a_pl), Some(b_pl)) = (pa, pb) {
                        let me = comp_vs_map.entry((sa, ca.clone(), cb.clone())).or_default();
                        me.0 += 1;
                        if a_pl < b_pl {
                            me.1 += 1;
                        }
                    }
                }
            }

            // Loadout & teammate synergies.
            let mut team_players: HashMap<u8, Vec<&RoundPlayerV2>> = HashMap::new();
            for p in &rd.players {
                team_players.entry(p.team_slot).or_default().push(p);
            }
            for p in &rd.players {
                let pl = place_by_slot.get(&p.team_slot).copied().flatten();
                let p_dec = pl.is_some();
                let p_win = pl == Some(1);
                let anchor = p
                    .equipped_weapon
                    .as_deref()
                    .filter(|w| crate::loadout::is_weapon(w))
                    .or_else(|| p.primary_weapon.as_deref().filter(|w| crate::loadout::is_weapon(w)))
                    .or_else(|| p.weapons_used.iter().map(String::as_str).find(|w| crate::loadout::is_weapon(w)));
                let Some(anchor) = anchor else { continue };
                let at = anchor_totals.entry(anchor.to_string()).or_default();
                at.0 += 1;
                if p_dec {
                    at.1 += 1;
                    if p_win {
                        at.2 += 1;
                    }
                }
                let pm = if is_post_patch { &mut post_patch_w } else { &mut pre_patch_w };
                let pe = pm.entry(anchor.to_string()).or_default();
                pe.0 += 1;
                if p_dec {
                    pe.1 += 1;
                    if p_win {
                        pe.2 += 1;
                    }
                }
                let mut record_syn = |kind: &str, partner: &str| {
                    if partner.is_empty() || partner == anchor {
                        return;
                    }
                    let se = syn_map
                        .entry((anchor.to_string(), kind.to_string(), partner.to_string()))
                        .or_insert((p.build, 0, 0, 0));
                    se.1 += 1;
                    if p_dec {
                        se.2 += 1;
                        if p_win {
                            se.3 += 1;
                        }
                    }
                };
                if let Some(sp) = p.specialization.as_deref() {
                    record_syn("specialization", sp);
                }
                for g in &p.gadgets {
                    record_syn("gadget", g);
                }
                if let Some(mates) = team_players.get(&p.team_slot) {
                    for mt in mates {
                        if mt.player_slot == p.player_slot {
                            continue;
                        }
                        if let Some(mw) = mt.primary_weapon.as_deref().or(mt.equipped_weapon.as_deref()).filter(|w| crate::loadout::is_weapon(w)) {
                            record_syn("teammate_weapon", mw);
                        }
                    }
                }
            }

            if !lobby_scope {
                for p in rd.players.iter().filter(|p| p.is_submitter) {
                    for w in &p.weapons_used {
                        seen_weapons.insert(w.as_str());
                    }
                }
            }
            // Teammate opportunity cost for submitter's team.
            if let Some(w) = r.primary_weapon.as_deref() {
                let mates: Vec<_> = rd.players.iter().filter(|p| p.team_slot == 0 && !p.is_submitter).collect();
                let wipes = rd.teams.iter().find(|t| t.is_own_team).map(|t| t.wipes_suffered).unwrap_or(0);
                for mt in mates {
                    let o = opp_map.entry(w.to_string()).or_default();
                    o.0 += 1;
                    o.1 += mt.deaths.unwrap_or(0);
                    o.2 += wipes;
                    o.3 += rd.cost_lost_fight;
                }
            }
            // Weapon matchups + social carrying capacity.
            let mut killed_sub_by: BTreeSet<&str> = BTreeSet::new();
            for wi in &rd.weapon_interactions {
                let m_ent = match_map
                    .entry((wi.weapon_id.clone(), wi.killer_build, wi.victim_build))
                    .or_insert_with(|| MatchupStat {
                        weapon_id: wi.weapon_id.clone(),
                        killer_build: wi.killer_build,
                        victim_build: wi.victim_build,
                        kills: 0,
                        headshot_kills: 0,
                        quick_revived: 0,
                        traded: 0,
                        wipe_finishes: 0,
                        multi_attacker_deaths: 0,
                    });
                m_ent.kills += wi.kills;
                m_ent.headshot_kills += wi.headshot_kills;
                m_ent.quick_revived += wi.quick_revived;
                m_ent.traded += wi.traded;
                m_ent.wipe_finishes += wi.wipe_finishes;
                m_ent.multi_attacker_deaths += wi.multi_attacker_deaths;
                if let Some(kb) = wi.killer_build.filter(|c| matches!(c.to_ascii_uppercase(), 'L' | 'M' | 'H')) {
                    *weapon_builds.entry(wi.weapon_id.clone()).or_default().entry(kb.to_ascii_uppercase()).or_default() += wi.kills.max(1) as usize;
                }
                if wi.victim_is_sub {
                    *deaths_to_weapon.entry(wi.weapon_id.clone()).or_default() += wi.kills;
                    killed_sub_by.insert(wi.weapon_id.as_str());
                }
            }
            if let Some(f) = r.feeling {
                let frustrated = r.feeling_tags.iter().any(|t| t == "frustrating_weapon");
                for w in killed_sub_by {
                    let fe = frust_map.entry(w.to_string()).or_default();
                    if r.result == Some(EndKind::Victory) {
                        fe.0 += 1;
                        fe.1 += f as u64;
                    } else {
                        fe.2 += 1;
                        fe.3 += f as u64;
                    }
                    if frustrated {
                        fe.4 += 1;
                    }
                }
            }
        }
        for w in seen_weapons {
            push_bucket(&mut weapons, w, r);
        }
    }

    let specialist_vs_flex = spec_map
        .into_iter()
        .map(|(weapon_id, (sm, sw, fm, fw))| {
            let sci = wilson_ci(sw, sm);
            let fci = wilson_ci(fw, fm);
            SpecialistStat {
                weapon_id,
                specialist_matches: sm,
                specialist_wins: sw,
                specialist_wr_lo: sci.map(|x| x.0),
                specialist_wr_hi: sci.map(|x| x.1),
                flex_matches: fm,
                flex_wins: fw,
                flex_wr_lo: fci.map(|x| x.0),
                flex_wr_hi: fci.map(|x| x.1),
            }
        })
        .collect();

    let mut opportunity_cost: Vec<OpportunityStat> = opp_map
        .into_iter()
        .map(|(weapon_id, (n, md, w, lf))| OpportunityStat {
            weapon_id,
            teammate_rounds: n,
            avg_mate_deaths: if n > 0 { md as f32 / n as f32 } else { 0.0 },
            avg_team_wipes: if n > 0 { w as f32 / n as f32 } else { 0.0 },
            avg_lost_fights: if n > 0 { lf as f32 / n as f32 } else { 0.0 },
        })
        .collect();
    opportunity_cost.sort_by(|a, b| b.teammate_rounds.cmp(&a.teammate_rounds));

    let mut matchups: Vec<MatchupStat> = match_map.into_values().collect();
    matchups.sort_by(|a, b| b.kills.cmp(&a.kills));
    matchups.truncate(50);

    let weapon_buckets = finalize_buckets(weapons);
    let total_rows_f = if lobby_scope {
        weapon_buckets.iter().map(|b| b.matches).max().unwrap_or(1).max(1) as f32
    } else {
        rows.len().max(1) as f32
    };
    let mut weapon_meta: Vec<WeaponMetaPoint> = weapon_buckets
        .iter()
        .map(|b| {
            let build = weapon_builds
                .get(&b.key)
                .and_then(|bm| bm.iter().max_by_key(|(_, cnt)| *cnt).map(|(&ch, _)| ch));
            let pick_share = (b.matches as f32 / total_rows_f).clamp(0.0, 1.0);
            let elims_per_match = b.elims as f32 / b.matches.max(1) as f32;
            let deaths_to = deaths_to_weapon.get(&b.key).copied().unwrap_or(0);
            let (frustrated_reports, avg_enemy_feeling, unfairness_score, unfairness_has_feel) =
                if let Some(&(wn, ws, ln, ls, fr)) = frust_map.get(&b.key) {
                    let rated = wn + ln;
                    if rated > 0 {
                        let af = (ws + ls) as f32 / rated as f32;
                        let feel_unfair = ((5.0 - af) / 4.0).clamp(0.0, 1.0);
                        let tag_rate = (fr as f32 / rated as f32).clamp(0.0, 1.0);
                        let kill_pressure = (elims_per_match / 12.0).clamp(0.0, 1.0);
                        let score = ((0.55 * feel_unfair + 0.25 * tag_rate + 0.20 * kill_pressure) * 100.0).clamp(0.0, 100.0);
                        (fr, Some(af), score, true)
                    } else {
                        let kd_ratio = b.elims as f32 / b.deaths.max(1) as f32;
                        let kill_pressure = (elims_per_match / 12.0).clamp(0.0, 1.0);
                        let score = (((kd_ratio / 2.5).clamp(0.0, 1.0) * 0.45 + kill_pressure * 0.55) * 100.0).clamp(0.0, 100.0);
                        (fr, None, score, false)
                    }
                } else {
                    let kd_ratio = b.elims as f32 / b.deaths.max(1) as f32;
                    let kill_pressure = (elims_per_match / 12.0).clamp(0.0, 1.0);
                    let score = (((kd_ratio / 2.5).clamp(0.0, 1.0) * 0.45 + kill_pressure * 0.55) * 100.0).clamp(0.0, 100.0);
                    (0, None, score, false)
                };
            WeaponMetaPoint {
                weapon_id: b.key.clone(),
                build,
                matches: b.matches,
                decided: b.decided,
                wins: b.wins,
                wr_lo: b.wr_lo,
                wr_hi: b.wr_hi,
                pick_share,
                elims_per_match,
                deaths_to_weapon: deaths_to,
                frustrated_reports,
                avg_enemy_feeling,
                unfairness_score,
                unfairness_has_feel,
            }
        })
        .collect();

    // Include enemy-only weapons seen killing the submitter so the unfairness
    // chart captures frustrating opponent weapons even if the submitter never
    // equipped them.
    let meta_seen: BTreeSet<String> = weapon_meta.iter().map(|w| w.weapon_id.clone()).collect();
    for (wid, &(wn, ws, ln, ls, fr)) in &frust_map {
        if meta_seen.contains(wid) {
            continue;
        }
        let rated = wn + ln;
        if rated == 0 {
            continue;
        }
        let deaths_to = deaths_to_weapon.get(wid).copied().unwrap_or(0);
        let matches = rated.max(deaths_to as usize);
        let af = (ws + ls) as f32 / rated as f32;
        let feel_unfair = ((5.0 - af) / 4.0).clamp(0.0, 1.0);
        let tag_rate = (fr as f32 / rated as f32).clamp(0.0, 1.0);
        let deaths_per_match = deaths_to as f32 / matches.max(1) as f32;
        let kill_pressure = (deaths_per_match / 6.0).clamp(0.0, 1.0);
        let score = ((0.55 * feel_unfair + 0.25 * tag_rate + 0.20 * kill_pressure) * 100.0).clamp(0.0, 100.0);
        let (wr_lo, wr_hi) = wilson_ci(ln, rated).map(|(a, b)| (Some(a), Some(b))).unwrap_or((None, None));
        let build = weapon_builds
            .get(wid)
            .and_then(|bm| bm.iter().max_by_key(|(_, cnt)| *cnt).map(|(&ch, _)| ch));
        weapon_meta.push(WeaponMetaPoint {
            weapon_id: wid.clone(),
            build,
            matches,
            decided: rated,
            wins: ln,
            wr_lo,
            wr_hi,
            pick_share: (matches as f32 / total_rows_f).clamp(0.0, 1.0),
            elims_per_match: deaths_per_match,
            deaths_to_weapon: deaths_to,
            frustrated_reports: fr,
            avg_enemy_feeling: Some(af),
            unfairness_score: score,
            unfairness_has_feel: true,
        });
    }
    weapon_meta.sort_by(|a, b| b.matches.cmp(&a.matches).then_with(|| a.weapon_id.cmp(&b.weapon_id)));

    let mut social_carrying_capacity: Vec<FrustrationStat> = frust_map
        .into_iter()
        .map(|(weapon_id, (wn, ws, ln, ls, fr))| FrustrationStat {
            weapon_id,
            win_rated: wn,
            win_avg_feeling: (wn > 0).then(|| ws as f32 / wn as f32),
            loss_rated: ln,
            loss_avg_feeling: (ln > 0).then(|| ls as f32 / ln as f32),
            frustrated_reports: fr,
        })
        .collect();
    social_carrying_capacity.sort_by(|a, b| (b.win_rated + b.loss_rated).cmp(&(a.win_rated + a.loss_rated)));

    CommunityRollupV2 {
        schema_version: SCHEMA,
        updated_at: chrono::Utc::now().to_rfc3339(),
        total_matches: rows.len(),
        total_wins,
        total_decided,
        total_elims,
        total_deaths,
        total_assists,
        total_revives,
        rated_matches: feeling_n,
        avg_feeling: (feeling_n > 0).then(|| feeling_sum as f32 / feeling_n as f32),
        feeling_counts,
        maps: finalize_buckets(maps),
        modes: finalize_buckets(modes),
        builds: finalize_buckets(builds),
        weapons: weapon_buckets,
        ranks: finalize_buckets(ranks),
        specialist_vs_flex,
        opportunity_cost,
        matchups,
        social_carrying_capacity,
        weapon_meta,
        baseline: None,
        ruby_cutoff_rs: None,
        available_seasons: crate::patches::archive().seasons.clone(),
        available_patches: crate::patches::archive().patches.clone(),
        team_comps: {
            let mut v: Vec<TeamCompStat> = comp_map
                .into_iter()
                .map(|((size, comp), (rounds, decided, wins, cash_sum, cash_n, wipes))| {
                    let ci = wilson_ci(wins, decided);
                    TeamCompStat {
                        comp,
                        team_size: size,
                        rounds,
                        decided,
                        wins,
                        wr_lo: ci.map(|x| x.0),
                        wr_hi: ci.map(|x| x.1),
                        avg_cash: (cash_n > 0).then(|| (cash_sum / cash_n as f64) as f32),
                        avg_wipes: if rounds > 0 { wipes as f32 / rounds as f32 } else { 0.0 },
                    }
                })
                .collect();
            v.sort_by(|a, b| b.rounds.cmp(&a.rounds).then_with(|| a.comp.cmp(&b.comp)));
            v.truncate(40);
            v
        },
        comp_matchups: {
            let mut v: Vec<CompMatchupStat> = comp_vs_map
                .into_iter()
                .map(|((team_size, comp, vs_comp), (matches, wins))| CompMatchupStat {
                    team_size,
                    comp,
                    vs_comp,
                    matches,
                    wins,
                    wr: if matches > 0 { wins as f32 / matches as f32 } else { 0.0 },
                })
                .collect();
            v.sort_by(|a, b| b.matches.cmp(&a.matches));
            v.truncate(60);
            v
        },
        loadout_synergies: {
            let mut v: Vec<SynergyStat> = syn_map
                .into_iter()
                .map(|((anchor, partner_kind, partner), (build, matches, decided, wins))| {
                    let ci = wilson_ci(wins, decided);
                    let base_wr = anchor_totals.get(&anchor).filter(|t| t.1 > 0).map(|t| t.2 as f32 / t.1 as f32);
                    let pair_wr = (decided > 0).then(|| wins as f32 / decided as f32);
                    SynergyStat {
                        anchor,
                        build,
                        partner_kind,
                        partner,
                        matches,
                        decided,
                        wins,
                        wr_lo: ci.map(|x| x.0),
                        wr_hi: ci.map(|x| x.1),
                        wr_lift: match (base_wr, pair_wr) {
                            (Some(b), Some(p)) => Some(p - b),
                            _ => None,
                        },
                    }
                })
                .collect();
            v.sort_by(|a, b| b.matches.cmp(&a.matches));
            v.truncate(120);
            v
        },
        patch_impacts: match active_patch {
            Some(ap) => crate::patches::archive()
                .changes
                .iter()
                .filter(|c| c.patch_version == ap.version && matches!(c.entity_type.as_str(), "weapon" | "specialization" | "gadget"))
                .map(|c| {
                    let pre = pre_patch_w.get(&c.entity_name).copied().unwrap_or_default();
                    let post = post_patch_w.get(&c.entity_name).copied().unwrap_or_default();
                    PatchImpactStat {
                        patch_version: ap.version.clone(),
                        entity_type: c.entity_type.clone(),
                        entity_name: c.entity_name.clone(),
                        change_kind: c.change_kind.clone(),
                        pre_matches: pre.0,
                        pre_wr: (pre.1 > 0).then(|| pre.2 as f32 / pre.1 as f32),
                        post_matches: post.0,
                        post_wr: (post.1 > 0).then(|| post.2 as f32 / post.1 as f32),
                    }
                })
                .collect(),
            None => Vec::new(),
        },
        sources: vec![DataSourceMeta {
            source_id: SOURCE_ID.to_string(),
            display_name: "VSHUB Clips (Local Anonymized Preview)".to_string(),
            matches: rows.len(),
            attribution_url: Some("https://vshub.io".to_string()),
            license: Some("CC0-1.0".to_string()),
        }],
    }
}

fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn opt_num<T: ToString>(v: Option<T>) -> String {
    v.map(|x| x.to_string()).unwrap_or_default()
}

fn result_str(r: Option<EndKind>) -> &'static str {
    match r {
        Some(EndKind::Victory) => "victory",
        Some(EndKind::Out) => "out",
        Some(EndKind::Advance) => "advance",
        Some(EndKind::Generic) => "generic",
        None => "",
    }
}

/// Serializes v2 submissions to RFC 4180 CSV (match-level open dataset).
pub fn to_csv_v2(rows: &[SubmissionV2]) -> String {
    let mut out = String::from("schema_version,app_version,submission_hash,played_hour,mode,map,tournament,rounds_played,duration_s,result,placement,rank_tier,rs_bucket,lobby_rs_median,lobby_console_pct,party_size,player_exp_bucket,primary_build,primary_weapon,weapon_share_30d,build_share_30d,feeling,feeling_tags,feeling_source,feeling_delay_s,calibrated,settled\n");
    for r in rows {
        let map = r.rounds.first().and_then(|rd| rd.map.as_deref()).unwrap_or("");
        let fields = [
            r.schema_version.to_string(),
            csv_cell(&r.app_version),
            r.submission_hash.clone(),
            csv_cell(&r.played_hour),
            csv_cell(r.mode.as_deref().unwrap_or("")),
            csv_cell(map),
            r.tournament.to_string(),
            r.rounds_played.to_string(),
            opt_num(r.duration_s),
            result_str(r.result).to_string(),
            opt_num(r.placement),
            csv_cell(r.rank_tier.as_deref().unwrap_or("")),
            opt_num(r.rs_bucket),
            opt_num(r.lobby_rs_median),
            opt_num(r.lobby_console_pct),
            opt_num(r.party_size),
            csv_cell(&r.player_exp_bucket),
            r.primary_build.map(|c| c.to_string()).unwrap_or_default(),
            csv_cell(r.primary_weapon.as_deref().unwrap_or("")),
            opt_num(r.weapon_share_30d),
            opt_num(r.build_share_30d),
            opt_num(r.feeling),
            csv_cell(&r.feeling_tags.join(";")),
            csv_cell(r.feeling_source.as_deref().unwrap_or("")),
            opt_num(r.feeling_delay_s),
            r.calibrated.to_string(),
            r.settled.to_string(),
        ];
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    out
}

// ============================================================================
// Opt-in Upload Sync Ledger & Cached Live Rollup Fetch
// ============================================================================

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LedgerEntry {
    pub feeling: Option<u8>,
    pub tags_hash: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncLedger {
    pub entries: HashMap<String, LedgerEntry>,
}

impl SyncLedger {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        crate::store::write_atomic(path, &serde_json::to_vec_pretty(self)?)
    }

    pub fn needs_upload(&self, r: &SubmissionV2) -> bool {
        let th = short_hash(&r.feeling_tags.join(","));
        match self.entries.get(&r.submission_hash) {
            None => true,
            Some(e) => e.feeling != r.feeling || e.tags_hash != th,
        }
    }

    pub fn mark_uploaded(&mut self, hash: &str, feeling: Option<u8>, tags: &[String]) {
        self.entries.insert(hash.to_string(), LedgerEntry { feeling, tags_hash: short_hash(&tags.join(",")) });
    }
}

fn http_client_with_timeout(timeout: Duration) -> anyhow::Result<reqwest::blocking::Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(4))
        .timeout(timeout)
        .user_agent(concat!("VSHUB-Clips/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

fn http_client() -> anyhow::Result<reqwest::blocking::Client> {
    http_client_with_timeout(Duration::from_secs(10))
}

/// Uploads un-synced rows in batches of `BATCH_SIZE`. No-op unless `endpoint` is Some.
pub fn sync_pending(base_url: &str, rows: &[SubmissionV2], ledger_path: &Path) -> anyhow::Result<usize> {
    let mut ledger = SyncLedger::load(ledger_path);
    let pending: Vec<&SubmissionV2> = rows.iter().filter(|r| ledger.needs_upload(r)).collect();
    if pending.is_empty() {
        return Ok(0);
    }
    let client = http_client()?;
    let url = format!("{}/matches", base_url.trim_end_matches('/'));
    let mut sent = 0usize;
    for chunk in pending.chunks(BATCH_SIZE) {
        let resp = client.post(&url).json(&chunk).send()?;
        if !resp.status().is_success() {
            anyhow::bail!("community sync HTTP {}", resp.status());
        }
        for r in chunk {
            ledger.mark_uploaded(&r.submission_hash, r.feeling, &r.feeling_tags);
            sent += 1;
        }
    }
    let _ = ledger.save(ledger_path);
    Ok(sent)
}

/// Immediately updates a match's feeling rating & tags via PATCH.
pub fn sync_feeling(
    base_url: &str,
    hash: &str,
    feeling: Option<u8>,
    tags: &[String],
    source: Option<&str>,
    delay_s: Option<i64>,
    ledger_path: &Path,
) -> anyhow::Result<()> {
    let client = http_client()?;
    let url = format!("{}/matches/{hash}/feeling", base_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "feeling": feeling,
        "feeling_tags": tags,
        "feeling_source": source,
        "feeling_delay_s": delay_s,
    });
    let resp = client.patch(&url).json(&body).send()?;
    if !resp.status().is_success() {
        anyhow::bail!("community feeling PATCH HTTP {}", resp.status());
    }
    let mut ledger = SyncLedger::load(ledger_path);
    ledger.mark_uploaded(hash, feeling, tags);
    let _ = ledger.save(ledger_path);
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedRollup {
    fetched_at_ms: i64,
    #[serde(default)]
    query: String,
    rollup: CommunityRollupV2,
}

fn build_query(filter: Option<&CommunityFilter>) -> String {
    let Some(f) = filter else { return String::new() };
    let mut parts = Vec::new();
    if let Some(pv) = f.patch.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("patch={}", urlencoding_lite(pv)));
    } else if let Some(sn) = f.season.filter(|&s| s > 0) {
        parts.push(format!("season={sn}"));
    } else if let Some(d) = f.days.filter(|&d| d > 0) {
        parts.push(format!("days={d}"));
    }
    if let Some(m) = f.mode.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("mode={}", urlencoding_lite(m)));
    }
    if let Some(b) = f.build.map(|c| c.to_ascii_uppercase()).filter(|c| matches!(c, 'L' | 'M' | 'H')) {
        parts.push(format!("build={b}"));
    }
    if let Some(rk) = f.rank_tier.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("rank={}", urlencoding_lite(rk)));
    }
    if let Some(sc) = f.scope.as_deref().filter(|&s| s == "self" || s == "lobbies") {
        parts.push(format!("scope={sc}"));
    }
    if parts.is_empty() { String::new() } else { format!("?{}", parts.join("&")) }
}

fn urlencoding_lite(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Fetches the live community rollup with a 15-minute disk cache and offline fallback.
pub fn fetch_live_rollup(base_url: &str, filter: Option<&CommunityFilter>, cache_path: &Path) -> Option<CommunityRollupV2> {
    let now = chrono::Utc::now().timestamp_millis();
    let query = build_query(filter);
    let cached = std::fs::read_to_string(cache_path)
        .ok()
        .and_then(|t| serde_json::from_str::<CachedRollup>(&t).ok());
    if let Some(c) = &cached {
        if c.query == query && now - c.fetched_at_ms < CACHE_TTL_MS {
            return Some(c.rollup.clone());
        }
    }
    let url = format!("{}/community{query}", base_url.trim_end_matches('/'));
    match http_client_with_timeout(Duration::from_secs(5)) {
        Ok(client) => match client.get(&url).send() {
            Ok(resp) if resp.status().is_success() => match resp.json::<CommunityRollupV2>() {
                Ok(rollup) => {
                    let entry = CachedRollup { fetched_at_ms: now, query, rollup: rollup.clone() };
                    if let Ok(bytes) = serde_json::to_vec(&entry) {
                        let _ = crate::store::write_atomic(cache_path, &bytes);
                    }
                    return Some(rollup);
                }
                Err(e) => log::warn!("community rollup JSON parse failed for {url}: {e}"),
            },
            Ok(resp) => log::warn!("community rollup HTTP {} for {url}", resp.status()),
            Err(e) => log::warn!("community rollup request failed for {url}: {e}"),
        },
        Err(e) => log::warn!("community HTTP client build failed: {e}"),
    }
    cached.filter(|c| c.query == query).map(|c| c.rollup)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedPatches {
    fetched_at_ms: i64,
    archive: crate::patches::PatchArchive,
}

/// Fetches the live patch notes archive (15-min disk cache) with fallback to bundled archive.
pub fn fetch_live_patches(base_url: Option<&str>, cache_path: &Path) -> crate::patches::PatchArchive {
    let now = chrono::Utc::now().timestamp_millis();
    let cached = std::fs::read_to_string(cache_path)
        .ok()
        .and_then(|t| serde_json::from_str::<CachedPatches>(&t).ok());
    if let Some(c) = &cached {
        if now - c.fetched_at_ms < CACHE_TTL_MS && !c.archive.patches.is_empty() {
            return c.archive.clone();
        }
    }
    if let Some(base) = base_url {
        let url = format!("{}/patches", base.trim_end_matches('/'));
        if let Ok(client) = http_client_with_timeout(Duration::from_secs(5)) {
            if let Ok(resp) = client.get(&url).send() {
                if resp.status().is_success() {
                    if let Ok(archive) = resp.json::<crate::patches::PatchArchive>() {
                        if !archive.patches.is_empty() {
                            let entry = CachedPatches { fetched_at_ms: now, archive: archive.clone() };
                            if let Ok(bytes) = serde_json::to_vec(&entry) {
                                let _ = crate::store::write_atomic(cache_path, &bytes);
                            }
                            return archive;
                        }
                    }
                }
            }
        }
    }
    cached.map(|c| c.archive).unwrap_or_else(|| crate::patches::archive().clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lobby::{KillRec, Lobby, LobbyPlayer, LobbyTeam};
    use crate::ranked::Ranked;
    use crate::session::{Event, EventKind, EventStatus, Match, Stats};
    use crate::types::{ScoreRow, Source};

    fn make_session(id: &str, started_ms: i64, result: EndKind, private: bool, feeling: Option<u8>, tags: &[&str], weapon: &str, rs: i32) -> Session {
        let mut s = Session::new(started_ms, "SecretMe#1234");
        s.id = id.into();
        s.ended_ms = Some(started_ms + 600_000);
        s.mode = Some("Ranked Cashout".into());
        s.map = Some("Monaco".into());
        s.tournament = true;
        s.private = private;
        s.result = Some(result);
        s.feeling = feeling;
        s.feeling_tags = tags.iter().map(|t| t.to_string()).collect();
        s.feeling_source = feeling.map(|_| "popup".into());
        s.feeling_delay_s = feeling.map(|_| 8);
        s.ranked = Some(Ranked { rs_after: Some(rs), seed: Some(2), placement: Some(1), skill_spread: Some("Fair".into()), ..Default::default() });
        s.totals = Stats { elims: 8, deaths: 4, assists: 3, revives: 2, combat: Some(4200), support: Some(900), objective: Some(1500), calibrated: true, scoreboard_reads: 4, ..Default::default() };

        let lobby = Lobby {
            team_count: 4,
            two_sides: false,
            teams: vec![
                LobbyTeam { slot: "blue".into(), own: true, cash: Some(42000), kills: 15, deaths: 10, wipes: 1, ..Default::default() },
                LobbyTeam { slot: "pink".into(), own: false, cash: Some(22000), kills: 11, deaths: 12, wipes: 2, ..Default::default() },
            ],
            players: vec![
                LobbyPlayer { name: "SecretMe#1234".into(), team: Some("blue".into()), is_player: true, confirmed: true, build: Some('H'), console: Some(false), stats: Some(ScoreRow { elims: Some(8), deaths: Some(4), combat: Some(4200), ..Default::default() }), ..Default::default() },
                LobbyPlayer { name: "SecretMate#5678".into(), team: Some("blue".into()), is_player: false, confirmed: true, build: Some('M'), console: Some(true), stats: Some(ScoreRow { elims: Some(7), deaths: Some(6), combat: Some(3100), ..Default::default() }), ..Default::default() },
                LobbyPlayer { name: "SecretFoe#9999".into(), team: Some("pink".into()), is_player: false, confirmed: true, build: Some('L'), console: Some(false), stats: Some(ScoreRow { elims: Some(5), deaths: Some(7), combat: Some(2500), ..Default::default() }), ..Default::default() },
            ],
            events: vec![],
        };

        s.matches.push(Match {
            index: 1,
            label: "Knockout Round 1".into(),
            started_ms,
            ended_ms: Some(started_ms + 600_000),
            end_kind: Some(result),
            map: Some("Monaco".into()),
            map_variant: Some("Standard Issue".into()),
            weather: Some("Fog".into()),
            equipped_weapons: vec![weapon.into()],
            stats: s.totals.clone(),
            lobby,
            events: vec![Event { id: 1, t_ms: started_ms + 50_000, kind: EventKind::Elim, detail: Some("SecretFoe#9999".into()), raw_detail: None, team: Some("pink".into()), weapon: Some(weapon.into()), source: Source::Killfeed, confidence: 1.0, status: EventStatus::Confirmed, range_start_ms: None, user_locked: false, user_who: None }],
            kills: vec![
                KillRec { t_ms: started_ms + 50_000, killer: Some("SecretMe#1234".into()), victim: Some("SecretFoe#9999".into()), weapon: Some(weapon.into()), headshot: true, ..Default::default() },
                KillRec { t_ms: started_ms + 90_000, killer: Some("SecretFoe#9999".into()), victim: Some("SecretMe#1234".into()), weapon: Some("LH1".into()), ..Default::default() },
            ],
            ..Default::default()
        });
        s
    }

    #[test]
    fn wilson_ci_bounds_are_sensible() {
        assert_eq!(wilson_ci(0, 0), None);
        let (lo, hi) = wilson_ci(50, 100).unwrap();
        assert!(lo > 0.39 && lo < 0.41 && hi > 0.59 && hi < 0.61, "{lo}..{hi}");
    }

    #[test]
    fn v2_excludes_private_strips_pii_and_computes_deep_views() {
        let priv_s = make_session("p1", 1_760_000_000_000, EndKind::Victory, true, Some(5), &[], "Flamethrower", 52_000);
        assert!(from_session(&priv_s, &[], "0.27.0", Some("abc"), Some(51_000)).is_none());

        let s1 = make_session("s1", 1_760_000_000_000, EndKind::Victory, false, Some(5), &["great_fights"], "Flamethrower", 52_000);
        let s2 = make_session("s2", 1_760_003_600_000, EndKind::Out, false, Some(2), &["frustrating_weapon"], "Flamethrower", 41_000);
        let all = vec![s1.clone(), s2.clone()];

        let r1 = from_session(&s1, &all, "0.27.0", Some("raw-uuid"), Some(51_000)).unwrap();
        let r2 = from_session(&s2, &all, "0.27.0", Some("raw-uuid"), Some(51_000)).unwrap();
        let json = serde_json::to_string(&r1).unwrap();
        assert!(!json.contains("SecretMe") && !json.contains("SecretMate") && !json.contains("SecretFoe") && !json.contains("#1234") && !json.contains("raw-uuid"), "{json}");
        assert_eq!(r1.rank_tier.as_deref(), Some("Ruby"));
        assert_eq!(r2.rank_tier.as_deref(), Some("Diamond"));
        assert_eq!(r1.feeling_source.as_deref(), Some("popup"));
        assert_eq!(r1.feeling_delay_s, Some(8));
        assert_eq!(r1.lobby_console_pct, Some(1.0 / 3.0));
        assert_eq!(r1.rounds[0].map_variant.as_deref(), Some("Standard Issue"));
        assert_eq!(r1.rounds[0].weather.as_deref(), Some("Fog"));

        let rollup = summarize_v2(&[r1.clone(), r2.clone()]);
        assert_eq!((rollup.total_matches, rollup.total_wins, rollup.total_decided), (2, 1, 2));
        assert!(!rollup.specialist_vs_flex.is_empty());
        assert!(!rollup.opportunity_cost.is_empty());
        assert!(!rollup.matchups.is_empty());
        assert!(!rollup.social_carrying_capacity.is_empty());
        let csv = to_csv_v2(&[r1, r2]);
        assert!(csv.starts_with("schema_version,app_version,submission_hash,"));
        assert!(csv.contains("Flamethrower"));
    }

    #[test]
    fn sync_ledger_tracks_feeling_updates() {
        let s1 = make_session("s1", 1_760_000_000_000, EndKind::Victory, false, None, &[], "AKM", 25_000);
        let r1 = from_session(&s1, &[s1.clone()], "0.27.0", None, None).unwrap();
        let mut ledger = SyncLedger::default();
        assert!(ledger.needs_upload(&r1));
        ledger.mark_uploaded(&r1.submission_hash, None, &[]);
        assert!(!ledger.needs_upload(&r1));
        let mut r2 = r1.clone();
        r2.feeling = Some(4);
        assert!(ledger.needs_upload(&r2));
    }

    #[test]
    fn build_all_matches_from_session() {
        let priv_s = make_session("p1", 1_760_000_000_000, EndKind::Victory, true, Some(5), &[], "Flamethrower", 52_000);
        let s1 = make_session("s1", 1_760_000_000_000, EndKind::Victory, false, Some(5), &["great_fights"], "Flamethrower", 52_000);
        let s2 = make_session("s2", 1_760_003_600_000, EndKind::Out, false, Some(2), &["frustrating_weapon"], "AKM", 41_000);
        let all = vec![priv_s, s1, s2];
        let via_all = build_all(&all, "0.27.0", Some("raw-uuid"), Some(51_000));
        let via_each: Vec<_> = all.iter().filter_map(|s| from_session(s, &all, "0.27.0", Some("raw-uuid"), Some(51_000))).collect();
        assert_eq!(via_all, via_each);
    }

    #[test]
    fn filter_and_weapon_meta_compute_expected_scores() {
        let base_t = 1_760_000_000_000_i64;
        let s1 = make_session("s1", base_t, EndKind::Victory, false, Some(5), &[], "Flamethrower", 52_000);
        let mut s2 = make_session("s2", base_t + 10 * 86_400_000, EndKind::Out, false, Some(1), &["frustrating_weapon"], "AKM", 32_000);
        s2.mode = Some("Quick Cash".into());
        let rows = build_all(&[s1, s2], "0.27.0", None, Some(51_000));

        let by_mode = filter_submissions(&rows, &CommunityFilter { mode: Some("Quick Cash".into()), ..Default::default() }, base_t + 11 * 86_400_000);
        assert_eq!(by_mode.len(), 1);
        let by_days = filter_submissions(&rows, &CommunityFilter { days: Some(7), ..Default::default() }, base_t + 11 * 86_400_000);
        assert_eq!(by_days.len(), 1);
        let by_rank = filter_submissions(&rows, &CommunityFilter { rank_tier: Some("Ruby".into()), ..Default::default() }, base_t + 11 * 86_400_000);
        assert_eq!(by_rank.len(), 1);
        let by_build = filter_submissions(&rows, &CommunityFilter { build: Some('H'), ..Default::default() }, base_t + 11 * 86_400_000);
        assert_eq!(by_build.len(), 2);

        let rollup = summarize_v2(&rows);
        assert!(!rollup.weapon_meta.is_empty());
        let lh1 = rollup.weapon_meta.iter().find(|w| w.weapon_id == "LH1").expect("LH1 meta point");
        assert!(lh1.unfairness_has_feel);
        assert!(lh1.unfairness_score > 0.0 && lh1.unfairness_score <= 100.0);
        let flame = rollup.weapon_meta.iter().find(|w| w.weapon_id == "Flamethrower").expect("Flamethrower meta point");
        assert!(!flame.unfairness_has_feel);
        assert_eq!(flame.build, Some('H'));
        assert!(flame.pick_share > 0.0);

        // Lobby scope aggregates non-submitter players (Medium mate + Light foe), not submitter Heavy.
        let lobby_rollup = summarize_v2_scoped(&rows, true);
        let build_keys: BTreeSet<&str> = lobby_rollup.builds.iter().map(|b| b.key.as_str()).collect();
        assert!(build_keys.contains("Medium") && build_keys.contains("Light"), "{build_keys:?}");
        assert!(!build_keys.contains("Heavy"), "{build_keys:?}");
    }

    #[test]
    fn http_client_builds_without_panicking() {
        http_client().expect("http_client should build with rustls ring provider");
    }

    #[test]
    fn separates_killfeed_utility_and_computes_comps_synergies_and_patch_filters() {
        let p127 = crate::patches::patch_window("12.7.0").expect("12.7.0 window");
        let mut s = make_session("u1", p127.0 + 3_600_000, EndKind::Victory, false, Some(5), &[], "Flamethrower", 52_000);
        // Add lethal spec & gadget kills from submitter.
        s.matches[0].kills.push(KillRec {
            t_ms: p127.0 + 3_650_000,
            killer: Some("SecretMe#1234".into()),
            victim: Some("SecretFoe#9999".into()),
            weapon: Some("RPG-7".into()),
            ..Default::default()
        });
        s.matches[0].kills.push(KillRec {
            t_ms: p127.0 + 3_660_000,
            killer: Some("SecretMe#1234".into()),
            victim: Some("SecretFoe#9999".into()),
            weapon: Some("Charge 'N' Slam".into()),
            ..Default::default()
        });
        // Make own team 3-player HLM so canonical team comp is computed cleanly.
        s.matches[0].lobby.players.push(LobbyPlayer {
            name: "SecretMate2#2222".into(),
            team: Some("blue".into()),
            is_player: false,
            confirmed: true,
            build: Some('L'),
            ..Default::default()
        });
        let rows = build_all(&[s], "0.27.0", None, Some(51_000));
        let sub = &rows[0].rounds[0].players[0];
        assert!(sub.gadgets.contains(&"RPG-7".to_string()), "RPG-7 should be in gadgets: {:?}", sub.gadgets);
        assert_eq!(sub.specialization.as_deref(), Some("Charge 'N' Slam"));
        assert!(!sub.weapons_used.contains(&"RPG-7".to_string()));
        assert!(!sub.weapons_used.contains(&"Charge 'N' Slam".to_string()));

        let in_127 = filter_submissions(&rows, &CommunityFilter { patch: Some("12.7.0".into()), ..Default::default() }, p127.0 + 7_200_000);
        assert_eq!(in_127.len(), 1);
        let in_110 = filter_submissions(&rows, &CommunityFilter { season: Some(11), ..Default::default() }, p127.0 + 7_200_000);
        assert_eq!(in_110.len(), 0);

        let rollup = summarize_v2_scoped(&rows, true);
        assert!(rollup.team_comps.iter().any(|c| c.comp == "HLM" && c.team_size == 3), "{:?}", rollup.team_comps);
        assert!(rollup.loadout_synergies.iter().any(|sy| sy.anchor == "Flamethrower" && sy.partner == "RPG-7"), "{:?}", rollup.loadout_synergies);
        assert!(rollup.loadout_synergies.iter().any(|sy| sy.anchor == "Flamethrower" && sy.partner == "Charge 'N' Slam"), "{:?}", rollup.loadout_synergies);
        assert!(rollup.available_seasons.contains(&12));
    }
}
