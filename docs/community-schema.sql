-- VSHUB Clips — Community Analytics v2 Database Schema (PostgreSQL / Supabase)
--
-- Designed to solve the six statistical blind spots highlighted in community
-- balance analysis (selection/survivorship bias, blind tier aggregation,
-- metric validity/confounding, conditional effectiveness & opportunity cost,
-- community sentiment / social carrying capacity, and statistical transparency)
-- while matching leaderboard trackers (thefinals.gg / the-finals-leaderboard.com)
-- and supporting external/historical datasets.
--
-- PRIVACY BOUNDARY:
--   * Domain 2 (`submissions` + child tables) is STRICTLY zero-PII.
--     No Embark IDs, player names, club tags, chat text, file paths, or IPs.
--   * Domain 3 (`leaderboard_*`) stores ONLY Embark's public global leaderboard
--     JSON and is NEVER joined by name to Domain 2 — only by
--     (season, date, rs_bucket) for exact Ruby #500 cutoffs and tier weighting.

-- ============================================================================
-- Helper: Wilson 95% score confidence interval (z = 1.959964)
-- ============================================================================
create or replace function wilson_ci(wins bigint, n bigint)
returns table(lo double precision, hi double precision)
language sql immutable parallel safe as $$
  with p as (
    select
      1.959963984540054::double precision as z,
      case when n > 0 then wins::double precision / n::double precision else 0.0 end as phat,
      n::double precision as nf
  )
  select
    case when n <= 0 then null::double precision
         else greatest(0.0, (phat + z*z/(2*nf) - z * sqrt((phat*(1-phat) + z*z/(4*nf)) / nf)) / (1 + z*z/nf))
    end as lo,
    case when n <= 0 then null::double precision
         else least(1.0, (phat + z*z/(2*nf) + z * sqrt((phat*(1-phat) + z*z/(4*nf)) / nf)) / (1 + z*z/nf))
    end as hi
  from p;
$$;

-- ============================================================================
-- DOMAIN 1 — Reference Dimensions & Provenance
-- ============================================================================
create table if not exists data_sources (
  source_id        text primary key,
  display_name     text not null,
  kind             text not null check (kind in ('telemetry', 'leaderboard', 'external_matches', 'external_rollup')),
  attribution_url  text,
  license          text,
  capabilities     text[] not null default '{}',
  active           boolean not null default true,
  created_at       timestamptz not null default now()
);

create table if not exists game_patches (
  patch_id         text primary key,          -- e.g. '12.7.0'
  season           smallint not null,
  starts_at        timestamptz not null,
  ends_at          timestamptz,               -- null = current live patch
  patch_type       text check (patch_type in ('season', 'balance', 'hotfix')),
  notes_url        text
);

create table if not exists dim_weapons (
  weapon_id        text primary key,
  build            char(1) not null check (build in ('L', 'M', 'H')),
  range_profile    text not null check (range_profile in ('melee', 'close', 'mid', 'long')),
  damage_profile   text not null check (damage_profile in ('burst', 'sustained', 'aoe_dot', 'precision', 'projectile')),
  is_specialized   boolean not null default false,
  aliases          text[] not null default '{}'
);

create table if not exists dim_maps (
  map_id           text primary key,
  indoor_ratio     text check (indoor_ratio in ('indoor_heavy', 'mixed', 'open_vertical')),
  aliases          text[] not null default '{}'
);

create table if not exists dim_modes (
  mode_id          text primary key,
  is_ranked        boolean not null default false,
  is_tournament    boolean not null default false,
  team_count       smallint,
  team_size        smallint
);

-- ============================================================================
-- DOMAIN 2 — Zero-PII Telemetry (Schema v2)
-- ============================================================================
create table if not exists submissions (
  submission_hash   text primary key,         -- sha256("vshub-v2:" || local_id || ":" || started_ms)
  source_id         text not null default 'vshub_clips' references data_sources(source_id),
  schema_version    smallint not null default 2,
  app_version       text not null,
  logic_version     smallint not null,
  patch_id          text references game_patches(patch_id),

  -- Coarse timestamp (truncated to UTC hour: exact for patches, non-identifying)
  played_hour       timestamptz not null,
  received_at       timestamptz not null default now(),
  updated_at        timestamptz not null default now(),

  -- Match / tournament summary
  mode_id           text references dim_modes(mode_id),
  tournament        boolean not null default false,
  rounds_played     smallint not null check (rounds_played between 1 and 5),
  duration_s        integer check (duration_s between 0 and 7200),
  result            text check (result in ('victory', 'out', 'defeat')),
  placement         smallint check (placement between 1 and 8),

  -- Skill & matchmaking context (fixes blind aggregation + dynamic Ruby tier)
  rank_tier         text check (rank_tier in ('Bronze', 'Silver', 'Gold', 'Platinum', 'Diamond', 'Ruby')),
  rs_bucket         integer,                  -- submitter RS rounded to nearest 500
  team_seed         smallint check (team_seed between 1 and 8),
  skill_spread      text,
  rs_base           smallint,
  rs_perf_bonus     smallint,
  lobby_rs_median   integer,                  -- median across visible lobby RS (rounded 500)
  lobby_rs_min      integer,
  lobby_rs_max      integer,
  lobby_console_pct real check (lobby_console_pct between 0.0 and 1.0),

  -- Anti-selection-bias / specialist context (computed locally, zero identity)
  cohort_hash       text,                     -- optional user-resettable random UUID
  party_size        smallint check (party_size between 1 and 6),
  player_exp_bucket text check (player_exp_bucket in ('<20', '20-99', '100-299', '300+')),
  primary_build     char(1) check (primary_build in ('L', 'M', 'H')),
  primary_weapon    text references dim_weapons(weapon_id),
  weapon_share_30d  real check (weapon_share_30d between 0.0 and 1.0),
  build_share_30d   real check (build_share_30d between 0.0 and 1.0),
  swapped_weapon    boolean,
  swapped_build     boolean,

  -- Sentiment & Social Carrying Capacity (from post-match popup or match report)
  feeling           smallint check (feeling between 1 and 5),
  feeling_tags      text[] not null default '{}',
  feeling_source    text check (feeling_source in ('popup', 'report')),
  feeling_delay_s   integer check (feeling_delay_s >= 0),
  reactions_laugh   smallint not null default 0,
  reactions_shout   smallint not null default 0,

  -- OCR & source quality flags
  calibrated        boolean not null default false,
  scoreboard_reads  smallint not null default 0,
  settled           boolean not null default false,
  from_video        boolean not null default false,

  -- Coarse cross-client dedup hint (UTC 5m bucket + mode + R1 map + sorted team cash)
  lobby_fingerprint text
);

create index if not exists idx_sub_patch_mode_tier on submissions (patch_id, mode_id, rank_tier);
create index if not exists idx_sub_played_hour     on submissions (played_hour desc);
create index if not exists idx_sub_cohort          on submissions (cohort_hash) where cohort_hash is not null;
create index if not exists idx_sub_lobby_fp        on submissions (lobby_fingerprint) where lobby_fingerprint is not null;

create table if not exists submission_rounds (
  id                bigint generated always as identity primary key,
  submission_hash   text not null references submissions(submission_hash) on delete cascade,
  round_index       smallint not null check (round_index between 1 and 5),
  round_stage       text not null check (round_stage in ('single', 'knockout', 'final')),
  map_id            text references dim_maps(map_id),
  map_variant       text,
  weather           text,
  world_events      text[] not null default '{}',
  duration_s        integer check (duration_s between 0 and 3600),
  result            text check (result in ('victory', 'out', 'defeat')),
  team_count        smallint check (team_count between 2 and 4),
  two_sides         boolean not null default false,

  -- Objective flow (from center-screen cashout banner OCR)
  cashouts_started  smallint not null default 0,
  cashouts_stolen   smallint not null default 0,
  cashouts_defended smallint not null default 0,
  doubled_cashouts  smallint not null default 0,

  -- Submitter round totals & fight-cost signals (from costs.rs)
  elims             smallint not null default 0,
  deaths            smallint not null default 0,
  assists           smallint not null default 0,
  revives           smallint not null default 0,
  combat            integer,
  support           integer,
  objective         integer,
  cost_wiped        smallint not null default 0,
  cost_lost_fight   smallint not null default 0,
  cost_late_death   smallint not null default 0,
  cost_same_player  smallint not null default 0,
  cost_died_again   smallint not null default 0,

  unique (submission_hash, round_index)
);

create index if not exists idx_rounds_map_stage on submission_rounds (map_id, round_stage);
create index if not exists idx_rounds_variant   on submission_rounds (map_variant) where map_variant is not null;

create table if not exists round_teams (
  id                bigint generated always as identity primary key,
  round_id          bigint not null references submission_rounds(id) on delete cascade,
  team_slot         smallint not null check (team_slot between 0 and 3), -- 0 = submitter's team
  is_own_team       boolean not null,
  comp              text,                     -- canonical sorted builds e.g. 'LMH', 'MMH', 'HHH'
  team_cash         integer,
  team_kills        smallint not null default 0,
  team_deaths       smallint not null default 0,
  wipes_suffered    smallint not null default 0,
  wipes_dealt       smallint not null default 0,
  had_leaver        boolean not null default false,
  had_backfill      boolean not null default false,
  round_placement   smallint check (round_placement between 1 and 4),

  unique (round_id, team_slot)
);

create index if not exists idx_rteams_comp on round_teams (comp);

create table if not exists round_players (
  id                bigint generated always as identity primary key,
  round_id          bigint not null references submission_rounds(id) on delete cascade,
  team_slot         smallint not null check (team_slot between 0 and 3),
  player_slot       smallint not null check (player_slot between 0 and 15),
  is_submitter      boolean not null default false,
  confirmed_board   boolean not null default false,

  build             char(1) check (build in ('L', 'M', 'H')),
  console           boolean,
  rs_bucket         integer,
  rank_tier         text check (rank_tier in ('Bronze', 'Silver', 'Gold', 'Platinum', 'Diamond', 'Ruby')),
  equipped_weapon   text references dim_weapons(weapon_id), -- from bottom-right HUD OCR (fixes 0-elim bias)
  primary_weapon    text references dim_weapons(weapon_id), -- inferred from equipped or killfeed kills
  weapons_used      text[] not null default '{}',

  -- Ready for Phase 3B loadout-tax OCR (nullable today)
  specialization    text,
  gadgets           text[] not null default '{}',

  elims             smallint,
  deaths            smallint,
  assists           smallint,
  revives           smallint,
  combat            integer,
  support           integer,
  objective         integer,
  left_early        boolean not null default false,

  unique (round_id, player_slot)
);

create index if not exists idx_rplayers_weapon_tier on round_players (primary_weapon, build, rank_tier);

create table if not exists round_weapon_interactions (
  id                    bigint generated always as identity primary key,
  round_id              bigint not null references submission_rounds(id) on delete cascade,
  weapon_id             text not null references dim_weapons(weapon_id),
  killer_build          char(1) check (killer_build in ('L', 'M', 'H')),
  victim_build          char(1) check (victim_build in ('L', 'M', 'H')),
  killer_is_sub         boolean not null default false,
  victim_is_sub         boolean not null default false,
  kills                 smallint not null default 0,
  headshot_kills        smallint not null default 0,
  quick_revived         smallint not null default 0, -- victim revived within 10 s
  traded                smallint not null default 0, -- killer died within 3 s
  wipe_finishes         smallint not null default 0,
  multi_attacker_deaths smallint not null default 0, -- from death recap card OCR
  avg_damage_taken      integer                      -- from death recap card OCR
);

create index if not exists idx_rwi_matchup on round_weapon_interactions (weapon_id, killer_build, victim_build);

-- ============================================================================
-- DOMAIN 3 — Public Embark Leaderboards (parity + Ruby cutoffs + weighting)
-- ============================================================================
create table if not exists leaderboard_snapshots (
  snapshot_id       bigint generated always as identity primary key,
  source_id         text not null default 'embark_leaderboard' references data_sources(source_id),
  season            smallint not null,
  board             text not null,            -- 'ranked' | 'world_tour' | 'sponsor' | 'quick_play'
  platform_scope    text not null default 'crossplay',
  captured_at       timestamptz not null,
  entry_count       integer not null,
  ruby_cutoff_rs    integer,                  -- rank #500 RS at snapshot time
  diamond_cutoff_rs integer,
  unique (season, board, platform_scope, captured_at)
);

create table if not exists leaderboard_entries (
  snapshot_id       bigint not null references leaderboard_snapshots(snapshot_id) on delete cascade,
  rank              integer not null,
  embark_name       text not null,            -- public leaderboard entry (e.g. 'Name#1234')
  club_tag          text,
  platform          text,                     -- 'steam' | 'psn' | 'xbox'
  league_number     smallint,
  league_name       text,
  rank_score        integer not null,
  primary key (snapshot_id, rank)
);

create index if not exists idx_lb_name on leaderboard_entries (embark_name);
create index if not exists idx_lb_club on leaderboard_entries (club_tag) where club_tag is not null;

create table if not exists leaderboard_daily_stats (
  day               date not null,
  season            smallint not null,
  board             text not null,
  league_name       text not null,
  player_count      integer not null,
  min_rs            integer,
  median_rs         integer,
  max_rs            integer,
  steam_pct         real,
  psn_pct           real,
  xbox_pct          real,
  primary key (day, season, board, league_name)
);

-- ============================================================================
-- DOMAIN 4 — External & Historical Pre-Aggregated Datasets
-- ============================================================================
create table if not exists external_rollups (
  id                bigint generated always as identity primary key,
  source_id         text not null references data_sources(source_id),
  patch_id          text references game_patches(patch_id),
  mode_id           text references dim_modes(mode_id),
  rank_tier         text,                     -- null = 'All tiers combined'
  dimension         text not null check (dimension in ('weapon', 'build', 'map', 'mode', 'comp')),
  dim_key           text not null,
  sample_n          integer,                  -- nullable when source omits it
  win_rate          real,
  pick_rate         real,
  kd_ratio          real,
  elims_per_round   real,
  damage_per_round  real,
  ordinal_rank      smallint,
  collected_from    date,
  collected_to      date,
  notes             text
);

-- ============================================================================
-- Analytical Materialized Views (refresh every 10-15 min)
-- ============================================================================

-- 1) Weapon performance by patch, mode, and rank tier (full-lobby, deduped, Wilson CI)
create materialized view if not exists mv_weapon_by_tier as
with dedup_rounds as (
  select distinct on (coalesce(s.lobby_fingerprint, s.submission_hash), r.round_index)
    r.id as round_id, s.patch_id, s.mode_id, s.rank_tier, s.calibrated
  from submissions s
  join submission_rounds r on r.submission_hash = s.submission_hash
  where not s.from_video
  order by coalesce(s.lobby_fingerprint, s.submission_hash), r.round_index, s.calibrated desc, s.received_at asc
),
tier_base as (
  select dr.patch_id, dr.mode_id, dr.rank_tier,
         count(distinct dr.round_id) as rounds_n,
         avg(case when rt.round_placement = 1 then 1.0 when rt.round_placement is not null then 0.0 end) as base_wr
  from dedup_rounds dr
  join round_teams rt on rt.round_id = dr.round_id
  group by dr.patch_id, dr.mode_id, dr.rank_tier
),
player_rows as (
  select dr.patch_id, dr.mode_id, dr.rank_tier,
         coalesce(rp.primary_weapon, rp.equipped_weapon) as weapon_id,
         rt.round_placement,
         rp.elims, rp.deaths, rp.combat, rp.support, rp.objective
  from dedup_rounds dr
  join round_players rp on rp.round_id = dr.round_id
  join round_teams rt on rt.round_id = rp.round_id and rt.team_slot = rp.team_slot
  where coalesce(rp.primary_weapon, rp.equipped_weapon) is not null
)
select
  pr.patch_id, pr.mode_id, pr.rank_tier, pr.weapon_id,
  count(*) as appearances,
  count(*) filter (where pr.round_placement is not null) as decided,
  count(*) filter (where pr.round_placement = 1) as wins,
  (select lo from wilson_ci(count(*) filter (where pr.round_placement = 1), count(*) filter (where pr.round_placement is not null))) as wr_lo,
  (select hi from wilson_ci(count(*) filter (where pr.round_placement = 1), count(*) filter (where pr.round_placement is not null))) as wr_hi,
  round((count(*)::numeric / greatest(1, max(tb.rounds_n)))::numeric, 4) as pick_rate_per_round,
  round((sum(coalesce(pr.elims, 0))::numeric / greatest(1, sum(coalesce(pr.deaths, 0))))::numeric, 3) as kd,
  round((sum(coalesce(pr.combat, 0))::numeric / greatest(1, sum(coalesce(pr.elims, 0))))::numeric, 1) as combat_per_elim,
  round((sum(coalesce(pr.objective, 0))::numeric / greatest(1, sum(coalesce(pr.combat, 0) + coalesce(pr.support, 0) + coalesce(pr.objective, 0))))::numeric, 4) as objective_share,
  round((sum(coalesce(pr.support, 0))::numeric / greatest(1, sum(coalesce(pr.combat, 0) + coalesce(pr.support, 0) + coalesce(pr.objective, 0))))::numeric, 4) as support_share
from player_rows pr
left join tier_base tb on tb.patch_id is not distinct from pr.patch_id and tb.mode_id is not distinct from pr.mode_id and tb.rank_tier is not distinct from pr.rank_tier
group by pr.patch_id, pr.mode_id, pr.rank_tier, pr.weapon_id;

-- 2) Specialist vs. Flex decomposition (solves selection & survivorship bias)
create materialized view if not exists mv_weapon_specialist_vs_flex as
select
  s.patch_id, s.rank_tier, s.primary_weapon as weapon_id,
  case
    when s.weapon_share_30d >= 0.60 then 'specialist'
    when s.weapon_share_30d >= 0.20 then 'regular'
    else 'flex'
  end as familiarity_bucket,
  count(*) as matches,
  count(*) filter (where s.result in ('victory', 'out', 'defeat')) as decided,
  count(*) filter (where s.result = 'victory') as wins,
  (select lo from wilson_ci(count(*) filter (where s.result = 'victory'), count(*) filter (where s.result in ('victory', 'out', 'defeat')))) as wr_lo,
  (select hi from wilson_ci(count(*) filter (where s.result = 'victory'), count(*) filter (where s.result in ('victory', 'out', 'defeat')))) as wr_hi,
  count(distinct s.cohort_hash) filter (where s.cohort_hash is not null) as distinct_cohorts
from submissions s
where not s.from_video and s.primary_weapon is not null and s.weapon_share_30d is not null
group by 1, 2, 3, 4;

-- 3) Teammate opportunity cost (when a team runs Weapon X, how do teammates fare?)
create materialized view if not exists mv_weapon_opportunity_cost as
with sub_weapon as (
  select r.id as round_id, s.patch_id, s.mode_id, s.rank_tier,
         coalesce(rp.primary_weapon, rp.equipped_weapon) as weapon_id,
         rp.team_slot, rp.player_slot
  from submissions s
  join submission_rounds r on r.submission_hash = s.submission_hash
  join round_players rp on rp.round_id = r.id
  where not s.from_video and coalesce(rp.primary_weapon, rp.equipped_weapon) is not null
)
select
  sw.patch_id, sw.mode_id, sw.rank_tier, sw.weapon_id,
  count(*) as teammate_rounds,
  avg(mate.deaths) as avg_mate_deaths,
  avg(mate.combat) as avg_mate_combat,
  avg(rt.wipes_suffered) as avg_team_wipes,
  avg(r.cost_lost_fight) filter (where sw.team_slot = 0) as avg_lost_fights
from sub_weapon sw
join submission_rounds r on r.id = sw.round_id
join round_teams rt on rt.round_id = sw.round_id and rt.team_slot = sw.team_slot
join round_players mate on mate.round_id = sw.round_id and mate.team_slot = sw.team_slot and mate.player_slot <> sw.player_slot
group by 1, 2, 3, 4;

-- 4) Conditional effectiveness matrix (map x variant x round stage)
create materialized view if not exists mv_weapon_conditional_map as
select
  s.patch_id, s.rank_tier, r.map_id, r.map_variant, r.round_stage,
  coalesce(rp.primary_weapon, rp.equipped_weapon) as weapon_id,
  count(*) as appearances,
  count(*) filter (where rt.round_placement is not null) as decided,
  count(*) filter (where rt.round_placement = 1) as wins,
  (select lo from wilson_ci(count(*) filter (where rt.round_placement = 1), count(*) filter (where rt.round_placement is not null))) as wr_lo,
  (select hi from wilson_ci(count(*) filter (where rt.round_placement = 1), count(*) filter (where rt.round_placement is not null))) as wr_hi
from submissions s
join submission_rounds r on r.submission_hash = s.submission_hash
join round_players rp on rp.round_id = r.id
join round_teams rt on rt.round_id = r.id and rt.team_slot = rp.team_slot
where not s.from_video and coalesce(rp.primary_weapon, rp.equipped_weapon) is not null
group by 1, 2, 3, 4, 5, 6;

-- 5) Weapon x Build matchup matrix (headshots, stick rate, trade rate, burst/multi-attacker)
create materialized view if not exists mv_weapon_matchups as
select
  s.patch_id, s.rank_tier, rwi.weapon_id, rwi.killer_build, rwi.victim_build,
  sum(rwi.kills) as kills,
  sum(rwi.headshot_kills) as headshot_kills,
  sum(rwi.quick_revived) as quick_revived,
  sum(rwi.traded) as traded,
  sum(rwi.wipe_finishes) as wipe_finishes,
  sum(rwi.multi_attacker_deaths) as multi_attacker_deaths
from submissions s
join submission_rounds r on r.submission_hash = s.submission_hash
join round_weapon_interactions rwi on rwi.round_id = r.id
where not s.from_video
group by 1, 2, 3, 4, 5;

-- 6) Social Carrying Capacity (perceived frustration controlling for win/loss!)
create materialized view if not exists mv_social_carrying_capacity as
select
  s.patch_id, s.rank_tier, rwi.weapon_id,
  (s.result = 'victory') as won,
  s.feeling_source,
  count(distinct s.submission_hash) as rated_matches,
  avg(s.feeling) as avg_feeling,
  count(distinct s.submission_hash) filter (where 'frustrating_weapon' = any(s.feeling_tags)) as frustrated_reports
from submissions s
join submission_rounds r on r.submission_hash = s.submission_hash
join round_weapon_interactions rwi on rwi.round_id = r.id and rwi.victim_is_sub = true
where not s.from_video and s.feeling is not null
group by 1, 2, 3, 4, 5;

-- ============================================================================
-- Seed Reference Rows
-- ============================================================================
insert into data_sources (source_id, display_name, kind, attribution_url, license, capabilities) values
  ('vshub_clips', 'VSHUB Clips (Opt-in Telemetry)', 'telemetry', 'https://vshub.io', 'CC0-1.0',
   array['rounds','lobby','matchups','costs','feeling','headshots','cashouts','death_recaps']),
  ('embark_leaderboard', 'Embark Public Leaderboard', 'leaderboard', 'https://www.thefinals-leaderboard.com', 'Public API',
   array['ranked_cutoffs','clubs','platforms']),
  ('embark_dev_notes', 'Embark Balance Dev Notes', 'external_rollup', 'https://www.reachthefinals.com/patchnotes', 'Public Reference',
   array['ordinal_rankings','patch_context'])
on conflict (source_id) do nothing;

insert into dim_modes (mode_id, is_ranked, is_tournament, team_count, team_size) values
  ('Ranked Cashout', true, true, 4, 3),
  ('World Tour', false, true, 4, 3),
  ('Cashout', false, false, 4, 3),
  ('Quick Cash', false, false, 3, 3),
  ('Power Shift', false, false, 2, 5),
  ('Team Deathmatch', false, false, 2, 5),
  ('Point Break', false, false, 2, 8),
  ('Terminal Attack', false, false, 2, 5)
on conflict (mode_id) do nothing;

insert into dim_maps (map_id, indoor_ratio) values
  ('Monaco', 'indoor_heavy'),
  ('Seoul', 'mixed'),
  ('Skyway Stadium', 'mixed'),
  ('Las Vegas', 'indoor_heavy'),
  ('SYS$HORIZON', 'mixed'),
  ('Kyoto', 'open_vertical'),
  ('Fortune Stadium', 'mixed'),
  ('Bernal', 'mixed'),
  ('Nozomi/Citadel', 'mixed')
on conflict (map_id) do nothing;

insert into dim_weapons (weapon_id, build, range_profile, damage_profile, is_specialized) values
  ('AKM', 'M', 'mid', 'sustained', false),
  ('FCAR', 'M', 'mid', 'sustained', false),
  ('FAMAS', 'M', 'mid', 'burst', false),
  ('Model 1887', 'M', 'close', 'burst', true),
  ('Pike-556', 'M', 'long', 'precision', false),
  ('R.357', 'M', 'mid', 'precision', true),
  ('CL-40', 'M', 'mid', 'projectile', true),
  ('Riot Shield', 'M', 'melee', 'burst', true),
  ('Dual Blades', 'M', 'melee', 'sustained', true),
  ('Cerberus 12GA', 'M', 'close', 'burst', true),
  ('XP-54', 'L', 'close', 'sustained', false),
  ('M11', 'L', 'close', 'sustained', false),
  ('V9S', 'L', 'close', 'precision', false),
  ('LH1', 'L', 'long', 'precision', false),
  ('SR-84', 'L', 'long', 'precision', true),
  ('SH1900', 'L', 'close', 'burst', true),
  ('M26 Matter', 'L', 'close', 'burst', true),
  ('Sword', 'L', 'melee', 'burst', true),
  ('Dagger', 'L', 'melee', 'burst', true),
  ('Throwing Knives', 'L', 'mid', 'projectile', true),
  ('Recurve Bow', 'L', 'long', 'projectile', true),
  ('93R', 'L', 'close', 'burst', false),
  ('ARN-220', 'L', 'mid', 'sustained', false),
  ('SA1216', 'H', 'close', 'burst', false),
  ('Lewis Gun', 'H', 'mid', 'sustained', false),
  ('M60', 'H', 'mid', 'sustained', false),
  ('ShAK-50', 'H', 'mid', 'burst', false),
  ('Flamethrower', 'H', 'close', 'aoe_dot', true),
  ('Sledgehammer', 'H', 'melee', 'burst', true),
  ('Spear', 'H', 'melee', 'sustained', true),
  ('KS-23', 'H', 'mid', 'projectile', true),
  ('MGL32', 'H', 'mid', 'projectile', true),
  ('.50 Akimbo', 'H', 'mid', 'precision', false)
on conflict (weapon_id) do nothing;
