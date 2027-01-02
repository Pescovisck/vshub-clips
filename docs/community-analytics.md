# VSHUB Clips — Community Analytics v2 Specification

This document defines the API contract, zero-PII privacy boundary, analytical methodology, and multi-source ingestion plan paired with [community-schema.sql](community-schema.sql).

## 1. Design Goals (Beyond Flat Dev Notes & Existing Trackers)

Traditional stats sites and flat balance rankings collapse all tiers, players, maps, and playstyles into single numbers. Schema v2 captures the missing context so every public chart reports:

1. **Selection & Survivorship Bias** — `weapon_share_30d`, `build_share_30d`, `player_exp_bucket`, and an optional user-resettable `cohort_hash` separate **dedicated mains (`>= 60%`)** from **flex players (`< 20%`)** and allow within-player deltas.
2. **Skill-Tier Scaling (Bronze → Ruby)** — `lobby_rs_median/min/max`, `skill_spread`, `team_seed`, and dynamic daily **Ruby #500 RS cutoffs** from Embark's public leaderboard prevent lower-tier volume from masking high-rank performance.
3. **Metric Validity & Confounding** — Full-lobby player rows (all 9–12 players, not just uploaders), `combat_per_elim`, `objective_share`, `support_share`, `headshot_kills`, `quick_revived` stick rate, and `traded` rate expose AoE/chip vs. burst vs. fight avoidance.
4. **Conditional Effectiveness & Opportunity Cost** — `submission_rounds` tracks `map_id`, `map_variant`, `weather`, `round_stage` (`knockout` vs. `final`), `cashouts_*`, and `costs.rs` counts alongside teammates' stats (`round_teams` + `round_players`).
5. **Social Carrying Capacity** — Post-match Tauri corner popup (`WS_EX_NOACTIVATE`, zero injection) captures `feeling` (1–5), `feeling_tags`, `feeling_source` (`popup` | `report`), and `feeling_delay_s` immediately after each match, stratified separately for wins vs. losses.
6. **Statistical Transparency** — Every rollup includes `sample_n`, **Wilson 95% confidence interval (`[wr_lo, wr_hi]`)**, `patch_id`, and `calibrated` quality flags.

## 2. API Endpoints (`VSHUB_SHARE_URL`)

### `POST {VSHUB_SHARE_URL}/matches`
Ingests up to **25** `SubmissionV2` records per request (idempotent upsert on `submission_hash`).

- **Headers:** `Content-Type: application/json`, `User-Agent: VSHUB-Clips/<version>`
- **Validation:**
  - `schema_version === 2`
  - `rounds_played` in `1..5`, `duration_s` in `0..7200`
  - `feeling` (if present) in `1..5`, `feeling_delay_s >= 0`
  - Reject any payload containing `#\d{4}` or local file-path patterns in text fields
- **Response (`200 OK`):** `{ "accepted": 12, "updated": 2, "rejected": 0 }`

### `PATCH {VSHUB_SHARE_URL}/matches/{submission_hash}/feeling`
Lightweight immediate update fired when a player rates a match in the post-match popup or Match Report.

```json
{
  "feeling": 4,
  "feeling_tags": ["great_fights"],
  "feeling_source": "popup",
  "feeling_delay_s": 11
}
```

### `GET {VSHUB_SHARE_URL}/community?patch=&mode=&tier=`
Serves CDN-cached JSON (5–15 min TTL) built from the 6 materialized views, matching `CommunityRollupV2` in `app/src/community.rs`, plus `sources` attribution entries and open-data snapshot links.

## 3. Example `SubmissionV2` Payload (Zero-PII)

```json
{
  "schema_version": 2,
  "source_id": "vshub_clips",
  "app_version": "0.27.0",
  "logic_version": 28,
  "submission_hash": "a1b2c3d4e5f60718a1b2c3d4e5f60718",
  "played_hour": "2026-12-30T11:00:00Z",
  "mode": "Ranked Cashout",
  "tournament": true,
  "rounds_played": 3,
  "duration_s": 1640,
  "result": "victory",
  "placement": 1,
  "rank_tier": "Diamond",
  "rs_bucket": 42500,
  "team_seed": 3,
  "skill_spread": "Fair",
  "rs_base": 500,
  "rs_perf_bonus": 140,
  "lobby_rs_median": 42000,
  "lobby_rs_min": 38500,
  "lobby_rs_max": 46000,
  "lobby_console_pct": 0.25,
  "cohort_hash": "c3f8a1...",
  "party_size": 2,
  "player_exp_bucket": "100-299",
  "primary_build": "H",
  "primary_weapon": "Flamethrower",
  "weapon_share_30d": 0.72,
  "build_share_30d": 0.85,
  "swapped_weapon": false,
  "swapped_build": false,
  "feeling": 4,
  "feeling_tags": ["great_fights"],
  "feeling_source": "popup",
  "feeling_delay_s": 9,
  "reactions_laugh": 1,
  "reactions_shout": 0,
  "calibrated": true,
  "scoreboard_reads": 6,
  "settled": true,
  "from_video": false,
  "lobby_fingerprint": "2026-12-30T11:15|Ranked Cashout|Monaco|42000,28000,19000",
  "rounds": [
    {
      "round_index": 1,
      "round_stage": "knockout",
      "map": "Monaco",
      "map_variant": "Standard Issue",
      "weather": "Fog",
      "world_events": ["Low Gravity"],
      "duration_s": 540,
      "result": "victory",
      "team_count": 4,
      "two_sides": false,
      "cashouts_started": 2,
      "cashouts_stolen": 1,
      "cashouts_defended": 2,
      "doubled_cashouts": 0,
      "elims": 7,
      "deaths": 3,
      "assists": 4,
      "revives": 2,
      "combat": 4620,
      "support": 1240,
      "objective": 2200,
      "cost_wiped": 1,
      "cost_lost_fight": 1,
      "cost_late_death": 0,
      "cost_same_player": 0,
      "cost_died_again": 0,
      "teams": [],
      "players": [],
      "weapon_interactions": []
    }
  ]
}
```

## 4. Privacy & Multi-Source Guardrails

- **Zero PII in telemetry:** Player names, Embark `#1234` discriminators, club tags, chat text, file paths, and client IPs are never stored in Domain 2 tables.
- **Rotatable `cohort_hash`:** Optional random UUID generated on-device (never derived from Embark ID). Users can reset it anytime from **Community → Sharing & data**.
- **k-anonymity floor:** Public stratified views should hide buckets below `n >= 20` matches or `< 5` distinct cohorts (in local preview, `< FEW` bars render paler).
- **Cross-client dedup:** Lobby-wide views deduplicate on `(lobby_fingerprint, round_index)` so squadmates uploading the same match don't double-count the 12 lobby players.
- **Embark Leaderboard Sync:** Daily/hourly backend cron fetches Embark's public JSON snapshots (`ranked`, `world_tour`, `sponsor`) into `leaderboard_snapshots` / `leaderboard_entries` / `leaderboard_daily_stats`, supplying exact `ruby_cutoff_rs` (rank #500) and league population weights.
- **External / Historical Datasets:** Pre-aggregated datasets (such as Embark patch-note rankings) go into `external_rollups` with explicit `source_id`, `attribution_url`, `license`, and nullable `sample_n`.
