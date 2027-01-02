//! Historic THE FINALS patch notes archive (Seasons 1–12) bundled for
//! offline/local season & patch timeframe filtering and balance badges.

use std::sync::OnceLock;

use chrono::DateTime;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PatchInfo {
    pub version: String,
    pub season: u32,
    pub title: String,
    pub released_at: String,
    pub ended_at: Option<String>,
    pub url: Option<String>,
    pub is_hotfix: bool,
    pub is_major: bool,
    pub change_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PatchChange {
    pub patch_version: String,
    pub season: u32,
    pub released_at: String,
    pub entity_type: String,
    pub entity_name: String,
    pub build: Option<char>,
    pub change_kind: String,
    pub summary: String,
    pub dev_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PatchArchive {
    pub generated_at: String,
    pub seasons: Vec<u32>,
    pub patches: Vec<PatchInfo>,
    pub changes: Vec<PatchChange>,
}

pub fn archive() -> &'static PatchArchive {
    static ARCH: OnceLock<PatchArchive> = OnceLock::new();
    ARCH.get_or_init(|| {
        let raw = include_str!("../assets/patches.json");
        serde_json::from_str(raw).expect("patches.json")
    })
}

fn parse_ms(iso: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(iso).ok().map(|dt| dt.timestamp_millis())
}

/// Returns `[start_ms, end_ms)` for a specific patch version.
pub fn patch_window(version: &str) -> Option<(i64, Option<i64>)> {
    let p = archive().patches.iter().find(|p| p.version == version)?;
    let start = parse_ms(&p.released_at)?;
    let end = p.ended_at.as_deref().and_then(parse_ms);
    Some((start, end))
}

/// Returns `[start_ms, end_ms)` spanning all patches of a season.
pub fn season_window(season: u32) -> Option<(i64, Option<i64>)> {
    let sp: Vec<&PatchInfo> = archive().patches.iter().filter(|p| p.season == season).collect();
    if sp.is_empty() {
        return None;
    }
    let start = sp.iter().filter_map(|p| parse_ms(&p.released_at)).min()?;
    let newest = sp.iter().max_by_key(|p| parse_ms(&p.released_at).unwrap_or(0))?;
    let end = newest.ended_at.as_deref().and_then(parse_ms);
    Some((start, end))
}

/// Maps a match timestamp (ms) to the active patch at that time.
pub fn patch_for_ms(t_ms: i64) -> Option<&'static PatchInfo> {
    archive().patches.iter().find(|p| {
        let Some(start) = parse_ms(&p.released_at) else { return false };
        let end = p.ended_at.as_deref().and_then(parse_ms);
        t_ms >= start && end.is_none_or(|e| t_ms < e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_patch_archive_covers_s1_to_s12() {
        let a = archive();
        assert!(a.patches.len() >= 100, "expected >=100 patches, got {}", a.patches.len());
        assert!(a.changes.len() >= 400, "expected >=400 changes, got {}", a.changes.len());
        assert!(a.seasons.contains(&1) && a.seasons.contains(&12), "{:?}", a.seasons);
        let (s12_lo, s12_hi) = season_window(12).expect("S12 window");
        assert!(s12_hi.is_none() || s12_hi.unwrap() > s12_lo);
        let (p_lo, p_hi) = patch_window("12.7.0").expect("12.7.0 window");
        assert!(p_hi.unwrap() > p_lo);
        let hit = patch_for_ms(p_lo + 3_600_000).expect("patch_for_ms");
        assert_eq!(hit.version, "12.7.0");
    }
}
