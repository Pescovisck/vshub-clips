//! Opt-in anonymized match summaries, community rollups, and open data export (#22, #23).
//!
//! Nothing leaves the PC unless the player turns sharing on AND this build has
//! `VSHUB_SHARE_URL` configured. Even then, summaries contain no player names,
//! Embark IDs, teammates, opponents, or file paths.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::store::SessionSummary;
use crate::types::EndKind;

pub const SCHEMA: u32 = 1;

/// Configured ingestion endpoint, if any.
pub fn endpoint() -> Option<&'static str> {
    option_env!("VSHUB_SHARE_URL").filter(|s| !s.trim().is_empty())
}

/// Strictly anonymized summary of one finished public match.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedMatch {
    pub schema: u32,
    pub app_version: String,
    pub match_hash: String,
    pub date: String,
    pub mode: Option<String>,
    pub map: Option<String>,
    pub tournament: bool,
    pub result: Option<EndKind>,
    pub rounds: usize,
    pub duration_s: Option<i64>,
    pub rank_tier: Option<String>,
    pub build: Option<String>,
    pub weapons: Vec<String>,
    pub elims: i64,
    pub deaths: i64,
    pub assists: i64,
    pub revives: i64,
    pub combat: Option<i64>,
    pub support: Option<i64>,
    pub objective: Option<i64>,
    pub feeling: Option<u8>,
}

/// Bucketed league tier name without exact RS.
fn rank_tier(rs: i32) -> &'static str {
    const TIERS: [&str; 5] = ["Bronze", "Silver", "Gold", "Platinum", "Diamond"];
    let i = (rs.max(0) / 10_000).min(4) as usize;
    TIERS[i]
}

fn build_name(c: char) -> &'static str {
    match c {
        'L' => "Light",
        'M' => "Medium",
        'H' => "Heavy",
        _ => "Unknown",
    }
}

fn anon_hash(id: &str, started_ms: i64) -> String {
    let mut h = Sha256::new();
    h.update(format!("vshub-v1:{id}:{started_ms}").as_bytes());
    let d = h.finalize();
    d[..16].iter().map(|b| format!("{b:02x}")).collect()
}

/// Builds an anonymized row from a finished, non-private match summary.
pub fn from_summary(s: &SessionSummary, app_version: &str) -> Option<SharedMatch> {
    if s.private {
        return None;
    }
    let ended_ms = s.ended_ms?;
    let date = chrono::DateTime::from_timestamp_millis(s.started_ms)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default();
    let rs = s.ranked.as_ref().and_then(|r| r.rs_after.or(r.rs_before));
    let mut weapon_set: BTreeSet<String> = s.company.weapons.keys().cloned().collect();
    for m in &s.moments {
        for w in m.moment.weapons.iter().flatten() {
            let w = w.trim();
            if !w.is_empty() {
                weapon_set.insert(w.to_string());
            }
        }
    }
    Some(SharedMatch {
        schema: SCHEMA,
        app_version: app_version.to_string(),
        match_hash: anon_hash(&s.id, s.started_ms),
        date,
        mode: s.mode.clone(),
        map: s.map.clone(),
        tournament: s.tournament,
        result: s.result,
        rounds: s.matches,
        duration_s: Some(((ended_ms - s.started_ms) / 1000).max(0)),
        rank_tier: rs.map(|v| rank_tier(v).to_string()),
        build: s.company.build.map(|c| build_name(c).to_string()),
        weapons: weapon_set.into_iter().collect(),
        elims: s.totals.elims,
        deaths: s.totals.deaths,
        assists: s.totals.assists,
        revives: s.totals.revives,
        combat: s.totals.combat,
        support: s.totals.support,
        objective: s.totals.objective,
        feeling: s.feeling.filter(|f| (1..=5).contains(f)),
    })
}

/// Aggregated statistics for one bucket (map, mode, build, weapon, or rank tier).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BucketStat {
    pub key: String,
    pub matches: usize,
    pub decided: usize,
    pub wins: usize,
    pub elims: i64,
    pub deaths: i64,
    pub feeling_sum: u64,
    pub feeling_n: usize,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct CommunityRollup {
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
}

fn push_bucket(map: &mut BTreeMap<String, BucketStat>, key: &str, r: &SharedMatch) {
    let entry = map.entry(key.to_string()).or_insert_with(|| BucketStat {
        key: key.to_string(),
        matches: 0,
        decided: 0,
        wins: 0,
        elims: 0,
        deaths: 0,
        feeling_sum: 0,
        feeling_n: 0,
    });
    entry.matches += 1;
    if matches!(r.result, Some(EndKind::Victory | EndKind::Out)) {
        entry.decided += 1;
    }
    if r.result == Some(EndKind::Victory) {
        entry.wins += 1;
    }
    entry.elims += r.elims;
    entry.deaths += r.deaths;
    if let Some(f) = r.feeling {
        entry.feeling_sum += f as u64;
        entry.feeling_n += 1;
    }
}

fn sorted(map: BTreeMap<String, BucketStat>) -> Vec<BucketStat> {
    let mut v: Vec<BucketStat> = map.into_values().collect();
    v.sort_by(|a, b| b.matches.cmp(&a.matches).then_with(|| a.key.cmp(&b.key)));
    v
}

/// Aggregates anonymized match rows into community-style breakdowns with sample sizes.
pub fn summarize(rows: &[SharedMatch]) -> CommunityRollup {
    let (mut maps, mut modes, mut builds, mut weapons, mut ranks) = (
        BTreeMap::new(),
        BTreeMap::new(),
        BTreeMap::new(),
        BTreeMap::new(),
        BTreeMap::new(),
    );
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
        total_elims += r.elims;
        total_deaths += r.deaths;
        total_assists += r.assists;
        total_revives += r.revives;
        if let Some(f) = r.feeling {
            feeling_sum += f as u64;
            feeling_n += 1;
            if (1..=5).contains(&f) {
                feeling_counts[(f - 1) as usize] += 1;
            }
        }
        if let Some(m) = &r.map {
            push_bucket(&mut maps, m, r);
        }
        if let Some(md) = &r.mode {
            push_bucket(&mut modes, md, r);
        }
        if let Some(b) = &r.build {
            push_bucket(&mut builds, b, r);
        }
        for w in &r.weapons {
            push_bucket(&mut weapons, w, r);
        }
        if let Some(rk) = &r.rank_tier {
            push_bucket(&mut ranks, rk, r);
        }
    }
    CommunityRollup {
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
        maps: sorted(maps),
        modes: sorted(modes),
        builds: sorted(builds),
        weapons: sorted(weapons),
        ranks: sorted(ranks),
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

/// Serializes anonymized match rows to RFC 4180 CSV.
pub fn to_csv(rows: &[SharedMatch]) -> String {
    let mut out = String::from("schema,app_version,match_hash,date,mode,map,tournament,result,rounds,duration_s,rank_tier,build,weapons,elims,deaths,assists,revives,combat,support,objective,feeling\n");
    for r in rows {
        let fields = [
            r.schema.to_string(),
            csv_cell(&r.app_version),
            r.match_hash.clone(),
            r.date.clone(),
            csv_cell(r.mode.as_deref().unwrap_or("")),
            csv_cell(r.map.as_deref().unwrap_or("")),
            r.tournament.to_string(),
            result_str(r.result).to_string(),
            r.rounds.to_string(),
            opt_num(r.duration_s),
            csv_cell(r.rank_tier.as_deref().unwrap_or("")),
            csv_cell(r.build.as_deref().unwrap_or("")),
            csv_cell(&r.weapons.join(";")),
            r.elims.to_string(),
            r.deaths.to_string(),
            r.assists.to_string(),
            r.revives.to_string(),
            opt_num(r.combat),
            opt_num(r.support),
            opt_num(r.objective),
            opt_num(r.feeling),
        ];
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::company::{Company, Foe};
    use crate::ranked::Ranked;
    use crate::session::Stats;

    fn summary(id: &str, map: &str, result: EndKind, private: bool, ended: bool, feeling: Option<u8>, rs: Option<i32>) -> SessionSummary {
        let mut weapons = BTreeMap::new();
        weapons.insert("AKM".into(), 3);
        SessionSummary {
            id: id.into(),
            started_ms: 1_760_000_000_000,
            ended_ms: ended.then_some(1_760_000_600_000),
            mode: Some("Ranked".into()),
            map: Some(map.into()),
            tournament: true,
            private,
            result: Some(result),
            matches: 2,
            totals: Stats { elims: 10, deaths: 5, assists: 4, revives: 2, combat: Some(5000), support: Some(1200), objective: Some(800), ..Default::default() },
            footage_deleted: false,
            footage_bytes: 0,
            kept: false,
            ranked: rs.map(|v| Ranked { rs_after: Some(v), ..Default::default() }),
            moments: vec![],
            company: Company {
                build: Some('M'),
                mates: vec!["SecretMate#1234".into()],
                foes: vec![Foe { name: "SecretFoe#9999".into(), elims: 2, deaths: 1 }],
                weapons,
            },
            troubles: vec![],
            video: None,
            feeling,
        }
    }

    #[test]
    fn excludes_private_and_live_and_strips_identities() {
        assert!(from_summary(&summary("s1", "Seoul", EndKind::Victory, true, true, Some(5), None), "0.26.0").is_none());
        assert!(from_summary(&summary("s2", "Seoul", EndKind::Victory, false, false, Some(5), None), "0.26.0").is_none());
        let row = from_summary(&summary("secret_id_1", "Seoul", EndKind::Victory, false, true, Some(4), Some(32_500)), "0.26.0").unwrap();
        let json = serde_json::to_string(&row).unwrap();
        assert!(!json.contains("SecretMate") && !json.contains("SecretFoe") && !json.contains("secret_id_1") && !json.contains("32500"), "{json}");
        assert_eq!(row.rank_tier.as_deref(), Some("Platinum"));
        assert_eq!(row.build.as_deref(), Some("Medium"));
        assert_eq!(row.duration_s, Some(600));
        assert_eq!(row.feeling, Some(4));
    }

    #[test]
    fn summarizes_buckets_and_writes_csv() {
        let a = from_summary(&summary("a", "Seoul", EndKind::Victory, false, true, Some(5), Some(22_000)), "0.26.0").unwrap();
        let b = from_summary(&summary("b", "Seoul", EndKind::Out, false, true, Some(3), Some(22_500)), "0.26.0").unwrap();
        let c = from_summary(&summary("c", "Monaco, Rain", EndKind::Victory, false, true, None, None), "0.26.0").unwrap();
        let r = summarize(&[a.clone(), b.clone(), c.clone()]);
        assert_eq!((r.total_matches, r.total_wins, r.total_decided, r.rated_matches), (3, 2, 3, 2));
        assert_eq!((r.total_elims, r.total_deaths, r.total_assists, r.total_revives), (30, 15, 12, 6));
        assert_eq!(r.avg_feeling, Some(4.0));
        assert_eq!(r.feeling_counts, [0, 0, 1, 0, 1]);
        assert_eq!((r.maps[0].key.as_str(), r.maps[0].matches, r.maps[0].decided, r.maps[0].wins), ("Seoul", 2, 2, 1));
        assert_eq!((r.modes[0].key.as_str(), r.modes[0].matches, r.modes[0].decided), ("Ranked", 3, 3));
        assert_eq!((r.weapons[0].key.as_str(), r.weapons[0].matches), ("AKM", 3));
        assert_eq!((r.ranks[0].key.as_str(), r.ranks[0].matches), ("Gold", 2));

        let csv = to_csv(&[a, b, c]);
        assert!(csv.starts_with("schema,app_version,match_hash,"));
        assert!(csv.contains("\"Monaco, Rain\""), "{csv}");
    }
}
