-- VSHUB Clips — Community Analytics v2 Schema (Cloudflare D1 / SQLite)
-- Zero-PII telemetry only: no player names, Embark IDs, club tags, file paths, or IPs.

CREATE TABLE IF NOT EXISTS submissions (
  submission_hash   TEXT PRIMARY KEY,
  source_id         TEXT NOT NULL DEFAULT 'vshub_clips',
  schema_version    INTEGER NOT NULL DEFAULT 2,
  app_version       TEXT NOT NULL,
  logic_version     INTEGER NOT NULL DEFAULT 0,
  played_hour       TEXT NOT NULL,
  received_at       TEXT NOT NULL,
  updated_at        TEXT NOT NULL,
  mode              TEXT,
  tournament        INTEGER NOT NULL DEFAULT 0,
  rounds_played     INTEGER NOT NULL CHECK (rounds_played BETWEEN 1 AND 5),
  duration_s        INTEGER CHECK (duration_s IS NULL OR duration_s BETWEEN 0 AND 7200),
  result            TEXT CHECK (result IS NULL OR result IN ('victory', 'out', 'defeat', 'advance', 'generic')),
  placement         INTEGER,
  rank_tier         TEXT,
  rs_bucket         INTEGER,
  team_seed         INTEGER,
  skill_spread      TEXT,
  rs_base           INTEGER,
  rs_perf_bonus     INTEGER,
  lobby_rs_median   INTEGER,
  lobby_rs_min      INTEGER,
  lobby_rs_max      INTEGER,
  lobby_console_pct REAL,
  cohort_hash       TEXT,
  party_size        INTEGER,
  player_exp_bucket TEXT,
  primary_build     TEXT,
  primary_weapon    TEXT,
  weapon_share_30d  REAL,
  build_share_30d   REAL,
  swapped_weapon    INTEGER,
  swapped_build     INTEGER,
  feeling           INTEGER CHECK (feeling IS NULL OR feeling BETWEEN 1 AND 5),
  feeling_tags      TEXT NOT NULL DEFAULT '[]',
  feeling_source    TEXT,
  feeling_delay_s   INTEGER,
  reactions_laugh   INTEGER NOT NULL DEFAULT 0,
  reactions_shout   INTEGER NOT NULL DEFAULT 0,
  calibrated        INTEGER NOT NULL DEFAULT 0,
  scoreboard_reads  INTEGER NOT NULL DEFAULT 0,
  settled           INTEGER NOT NULL DEFAULT 0,
  from_video        INTEGER NOT NULL DEFAULT 0,
  lobby_fingerprint TEXT
);

CREATE INDEX IF NOT EXISTS idx_sub_played_hour ON submissions (played_hour DESC);
CREATE INDEX IF NOT EXISTS idx_sub_mode_rank   ON submissions (mode, rank_tier);
CREATE INDEX IF NOT EXISTS idx_sub_cohort      ON submissions (cohort_hash);
CREATE INDEX IF NOT EXISTS idx_sub_lobby_fp    ON submissions (lobby_fingerprint);

CREATE TABLE IF NOT EXISTS submission_rounds (
  id                INTEGER PRIMARY KEY AUTOINCREMENT,
  submission_hash   TEXT NOT NULL REFERENCES submissions(submission_hash) ON DELETE CASCADE,
  round_index       INTEGER NOT NULL,
  round_stage       TEXT NOT NULL,
  map               TEXT,
  map_variant       TEXT,
  weather           TEXT,
  world_events      TEXT NOT NULL DEFAULT '[]',
  duration_s        INTEGER,
  result            TEXT,
  team_count        INTEGER,
  two_sides         INTEGER NOT NULL DEFAULT 0,
  cashouts_started  INTEGER NOT NULL DEFAULT 0,
  cashouts_stolen   INTEGER NOT NULL DEFAULT 0,
  cashouts_defended INTEGER NOT NULL DEFAULT 0,
  doubled_cashouts  INTEGER NOT NULL DEFAULT 0,
  elims             INTEGER NOT NULL DEFAULT 0,
  deaths            INTEGER NOT NULL DEFAULT 0,
  assists           INTEGER NOT NULL DEFAULT 0,
  revives           INTEGER NOT NULL DEFAULT 0,
  combat            INTEGER,
  support           INTEGER,
  objective         INTEGER,
  cost_wiped        INTEGER NOT NULL DEFAULT 0,
  cost_lost_fight   INTEGER NOT NULL DEFAULT 0,
  cost_late_death   INTEGER NOT NULL DEFAULT 0,
  cost_same_player  INTEGER NOT NULL DEFAULT 0,
  cost_died_again   INTEGER NOT NULL DEFAULT 0,
  UNIQUE (submission_hash, round_index)
);

CREATE INDEX IF NOT EXISTS idx_rounds_sub ON submission_rounds (submission_hash);
CREATE INDEX IF NOT EXISTS idx_rounds_map ON submission_rounds (map, round_stage);

CREATE TABLE IF NOT EXISTS round_teams (
  id              INTEGER PRIMARY KEY AUTOINCREMENT,
  round_id        INTEGER NOT NULL REFERENCES submission_rounds(id) ON DELETE CASCADE,
  team_slot       INTEGER NOT NULL,
  is_own_team     INTEGER NOT NULL DEFAULT 0,
  comp            TEXT,
  team_cash       INTEGER,
  team_kills      INTEGER NOT NULL DEFAULT 0,
  team_deaths     INTEGER NOT NULL DEFAULT 0,
  wipes_suffered  INTEGER NOT NULL DEFAULT 0,
  wipes_dealt     INTEGER NOT NULL DEFAULT 0,
  had_leaver      INTEGER NOT NULL DEFAULT 0,
  had_backfill    INTEGER NOT NULL DEFAULT 0,
  round_placement INTEGER,
  UNIQUE (round_id, team_slot)
);

CREATE INDEX IF NOT EXISTS idx_rteams_round ON round_teams (round_id, team_slot);

CREATE TABLE IF NOT EXISTS round_players (
  id              INTEGER PRIMARY KEY AUTOINCREMENT,
  round_id        INTEGER NOT NULL REFERENCES submission_rounds(id) ON DELETE CASCADE,
  team_slot       INTEGER NOT NULL,
  player_slot     INTEGER NOT NULL,
  is_submitter    INTEGER NOT NULL DEFAULT 0,
  confirmed_board INTEGER NOT NULL DEFAULT 0,
  build           TEXT,
  console         INTEGER,
  rs_bucket       INTEGER,
  rank_tier       TEXT,
  equipped_weapon TEXT,
  primary_weapon  TEXT,
  weapons_used    TEXT NOT NULL DEFAULT '[]',
  specialization  TEXT,
  gadgets         TEXT NOT NULL DEFAULT '[]',
  elims           INTEGER,
  deaths          INTEGER,
  assists         INTEGER,
  revives         INTEGER,
  combat          INTEGER,
  support         INTEGER,
  objective       INTEGER,
  left_early      INTEGER NOT NULL DEFAULT 0,
  UNIQUE (round_id, player_slot)
);

CREATE INDEX IF NOT EXISTS idx_rplayers_round  ON round_players (round_id, team_slot);
CREATE INDEX IF NOT EXISTS idx_rplayers_weapon ON round_players (primary_weapon, build, rank_tier);

CREATE TABLE IF NOT EXISTS round_weapon_interactions (
  id                    INTEGER PRIMARY KEY AUTOINCREMENT,
  round_id              INTEGER NOT NULL REFERENCES submission_rounds(id) ON DELETE CASCADE,
  weapon_id             TEXT NOT NULL,
  killer_build          TEXT,
  victim_build          TEXT,
  killer_is_sub         INTEGER NOT NULL DEFAULT 0,
  victim_is_sub         INTEGER NOT NULL DEFAULT 0,
  kills                 INTEGER NOT NULL DEFAULT 0,
  headshot_kills        INTEGER NOT NULL DEFAULT 0,
  quick_revived         INTEGER NOT NULL DEFAULT 0,
  traded                INTEGER NOT NULL DEFAULT 0,
  wipe_finishes         INTEGER NOT NULL DEFAULT 0,
  multi_attacker_deaths INTEGER NOT NULL DEFAULT 0,
  avg_damage_taken      INTEGER
);

CREATE INDEX IF NOT EXISTS idx_rwi_round   ON round_weapon_interactions (round_id);
CREATE INDEX IF NOT EXISTS idx_rwi_matchup ON round_weapon_interactions (weapon_id, killer_build, victim_build);

CREATE TABLE IF NOT EXISTS leaderboard_cutoffs (
  id                INTEGER PRIMARY KEY AUTOINCREMENT,
  season            INTEGER NOT NULL,
  platform_scope    TEXT NOT NULL DEFAULT 'crossplay',
  captured_at       TEXT NOT NULL,
  entry_count       INTEGER NOT NULL,
  ruby_cutoff_rs    INTEGER,
  diamond_cutoff_rs INTEGER
);

CREATE INDEX IF NOT EXISTS idx_lb_captured ON leaderboard_cutoffs (captured_at DESC);

CREATE TABLE IF NOT EXISTS patches (
  version       TEXT PRIMARY KEY,
  season        INTEGER NOT NULL,
  title         TEXT NOT NULL,
  released_at   TEXT NOT NULL,
  ended_at      TEXT,
  url           TEXT,
  is_hotfix     INTEGER NOT NULL DEFAULT 0,
  is_major      INTEGER NOT NULL DEFAULT 0,
  change_count  INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_patches_season   ON patches (season DESC, released_at DESC);
CREATE INDEX IF NOT EXISTS idx_patches_released ON patches (released_at DESC);

CREATE TABLE IF NOT EXISTS patch_changes (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  patch_version TEXT NOT NULL REFERENCES patches(version) ON DELETE CASCADE,
  entity_type   TEXT NOT NULL,
  entity_name   TEXT NOT NULL,
  build         TEXT,
  change_kind   TEXT NOT NULL,
  summary       TEXT NOT NULL,
  dev_note      TEXT
);

CREATE INDEX IF NOT EXISTS idx_pch_version ON patch_changes (patch_version);
CREATE INDEX IF NOT EXISTS idx_pch_entity  ON patch_changes (entity_name, entity_type);
