// VSHUB Clips — Community Analytics v2 Ingestion & Rollup Worker
// Hosted on Cloudflare Workers + D1 at https://clips.vshub.io
// Zero-PII boundary: rejects Embark tags (#1234) and local file paths.

const MIN_CONTRIBUTORS = 25;
const MIN_MATCHES = 500;
const MAX_BATCH = 25;
const MAX_BODY_BYTES = 512 * 1024;
const COHORT_CAP_SHARE = 0.05;
const RANK_ORDER = ["Bronze", "Silver", "Gold", "Platinum", "Diamond", "Ruby"];
const BUILD_NAME = { L: "Light", M: "Medium", H: "Heavy" };
const TAG_RE = /#\d{4}\b/;
const PATH_SUBS = ["C:\\", "D:\\", "E:\\", "/Users/", "/home/"];
const HEX_RE = /^[a-f0-9]{16,64}$/i;

const CORS = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Methods": "GET, POST, PATCH, OPTIONS",
  "Access-Control-Allow-Headers": "Content-Type, User-Agent",
};

function json(data, status = 200, extraHeaders = {}) {
  return new Response(JSON.stringify(data), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      ...CORS,
      ...extraHeaders,
    },
  });
}

function logEvent(obj) {
  console.log(JSON.stringify(obj));
}

function wilsonCi(wins, n) {
  if (!n || n <= 0) return null;
  const z = 1.959963984540054;
  const p = Math.max(0, Math.min(1, wins / n));
  const z2 = z * z;
  const denom = 1 + z2 / n;
  const center = (p + z2 / (2 * n)) / denom;
  const margin = (z * Math.sqrt((p * (1 - p) + z2 / (4 * n)) / n)) / denom;
  return [Math.max(0, center - margin), Math.min(1, center + margin)];
}

function hasPii(val) {
  if (typeof val === "string") {
    if (TAG_RE.test(val)) return true;
    for (const p of PATH_SUBS) {
      if (val.includes(p)) return true;
    }
    return false;
  }
  if (Array.isArray(val)) return val.some(hasPii);
  if (val && typeof val === "object") {
    for (const v of Object.values(val)) {
      if (hasPii(v)) return true;
    }
  }
  return false;
}

function normBuild(b) {
  if (typeof b !== "string") return null;
  const c = b.trim().toUpperCase();
  return c === "L" || c === "M" || c === "H" ? c : null;
}

function cleanStr(v, maxLen = 80) {
  if (typeof v !== "string") return null;
  const s = v.trim();
  return s ? s.slice(0, maxLen) : null;
}

function cleanInt(v, min = null, max = null) {
  if (v == null || !Number.isFinite(Number(v))) return null;
  let n = Math.trunc(Number(v));
  if (min != null && n < min) n = min;
  if (max != null && n > max) n = max;
  return n;
}

function cleanTags(arr) {
  if (!Array.isArray(arr)) return [];
  return arr
    .filter((t) => typeof t === "string")
    .map((t) => t.trim().slice(0, 48))
    .filter((t) => t.length > 0 && !hasPii(t))
    .slice(0, 6);
}

function validateSubmission(s) {
  if (!s || typeof s !== "object") return "Invalid record";
  if (s.schema_version !== 2) return "Unsupported schema_version";
  if (typeof s.submission_hash !== "string" || !HEX_RE.test(s.submission_hash)) return "Invalid submission_hash";
  if (typeof s.played_hour !== "string" || Number.isNaN(Date.parse(s.played_hour))) return "Invalid played_hour";
  const rounds = Number(s.rounds_played);
  if (!Number.isInteger(rounds) || rounds < 1 || rounds > 5) return "Invalid rounds_played";
  if (s.duration_s != null && (Number(s.duration_s) < 0 || Number(s.duration_s) > 7200)) return "Invalid duration_s";
  if (s.feeling != null && (!Number.isInteger(Number(s.feeling)) || Number(s.feeling) < 1 || Number(s.feeling) > 5)) {
    return "Invalid feeling";
  }
  if (s.feeling_delay_s != null && Number(s.feeling_delay_s) < 0) return "Invalid feeling_delay_s";
  if (hasPii(s)) return "PII pattern rejected";
  return null;
}

async function getBaseline(db) {
  const row = await db
    .prepare(
      "SELECT COUNT(*) AS matches, COUNT(DISTINCT COALESCE(cohort_hash, submission_hash)) AS contributors FROM submissions WHERE from_video = 0"
    )
    .first();
  const cutoff = await db
    .prepare("SELECT ruby_cutoff_rs FROM leaderboard_cutoffs ORDER BY captured_at DESC LIMIT 1")
    .first();
  const matches = Number(row?.matches || 0);
  const contributors = Number(row?.contributors || 0);
  return {
    baseline: {
      ready: contributors >= MIN_CONTRIBUTORS && matches >= MIN_MATCHES,
      min_contributors: MIN_CONTRIBUTORS,
      min_matches: MIN_MATCHES,
      contributors,
      matches,
    },
    ruby_cutoff_rs: cutoff?.ruby_cutoff_rs ?? null,
  };
}

async function handleHealth(env) {
  const { baseline, ruby_cutoff_rs } = await getBaseline(env.DB);
  return json({
    ok: true,
    service: "vshub-clips-community",
    schema_version: 2,
    baseline,
    ruby_cutoff_rs,
  });
}

async function handlePostMatches(request, env) {
  const raw = await request.text();
  if (raw.length > MAX_BODY_BYTES) {
    return json({ error: "Payload too large" }, 413);
  }
  let body;
  try {
    body = JSON.parse(raw);
  } catch {
    return json({ error: "Invalid JSON" }, 400);
  }
  const items = Array.isArray(body) ? body : [body];
  if (items.length === 0 || items.length > MAX_BATCH) {
    return json({ error: `Batch must contain 1..${MAX_BATCH} records` }, 400);
  }

  for (const s of items) {
    const err = validateSubmission(s);
    if (err) {
      logEvent({ level: "warn", route: "POST /matches", rejected: err });
      return json({ error: err }, 400);
    }
  }

  const dedupMap = new Map();
  for (const s of items) {
    dedupMap.set(s.submission_hash, s);
  }
  const uniqueItems = [...dedupMap.values()];

  const nowIso = new Date().toISOString();
  const hashes = uniqueItems.map((s) => s.submission_hash);
  const placeholders = hashes.map((_, i) => `?${i + 1}`).join(", ");

  // Step A: query existing hashes, upsert submissions, and clear old rounds in one batch.
  const subStmts = [
    env.DB.prepare(`SELECT submission_hash FROM submissions WHERE submission_hash IN (${placeholders})`).bind(...hashes),
  ];

  for (const s of uniqueItems) {
    const tagsJson = JSON.stringify(cleanTags(s.feeling_tags));
    subStmts.push(
      env.DB.prepare(
        `INSERT INTO submissions (
          submission_hash, source_id, schema_version, app_version, logic_version,
          played_hour, received_at, updated_at, mode, tournament, rounds_played,
          duration_s, result, placement, rank_tier, rs_bucket, team_seed,
          skill_spread, rs_base, rs_perf_bonus, lobby_rs_median, lobby_rs_min,
          lobby_rs_max, lobby_console_pct, cohort_hash, party_size,
          player_exp_bucket, primary_build, primary_weapon, weapon_share_30d,
          build_share_30d, swapped_weapon, swapped_build, feeling, feeling_tags,
          feeling_source, feeling_delay_s, reactions_laugh, reactions_shout,
          calibrated, scoreboard_reads, settled, from_video, lobby_fingerprint
        ) VALUES (
          ?1, ?2, ?3, ?4, ?5,
          ?6, ?7, ?8, ?9, ?10, ?11,
          ?12, ?13, ?14, ?15, ?16, ?17,
          ?18, ?19, ?20, ?21, ?22,
          ?23, ?24, ?25, ?26,
          ?27, ?28, ?29, ?30,
          ?31, ?32, ?33, ?34, ?35,
          ?36, ?37, ?38, ?39,
          ?40, ?41, ?42, ?43, ?44
        )
        ON CONFLICT(submission_hash) DO UPDATE SET
          updated_at = excluded.updated_at,
          app_version = excluded.app_version,
          result = COALESCE(excluded.result, submissions.result),
          feeling = COALESCE(excluded.feeling, submissions.feeling),
          feeling_tags = CASE WHEN excluded.feeling_tags != '[]' THEN excluded.feeling_tags ELSE submissions.feeling_tags END,
          feeling_source = COALESCE(excluded.feeling_source, submissions.feeling_source),
          feeling_delay_s = COALESCE(excluded.feeling_delay_s, submissions.feeling_delay_s),
          calibrated = MAX(submissions.calibrated, excluded.calibrated),
          settled = MAX(submissions.settled, excluded.settled)`
      ).bind(
        s.submission_hash,
        cleanStr(s.source_id, 40) || "vshub_clips",
        2,
        cleanStr(s.app_version, 24) || "unknown",
        cleanInt(s.logic_version, 0, 999) || 0,
        s.played_hour,
        nowIso,
        nowIso,
        cleanStr(s.mode, 48),
        s.tournament ? 1 : 0,
        cleanInt(s.rounds_played, 1, 5),
        cleanInt(s.duration_s, 0, 7200),
        cleanStr(s.result, 24),
        cleanInt(s.placement, 1, 8),
        cleanStr(s.rank_tier, 24),
        cleanInt(s.rs_bucket, 0, 300000),
        cleanInt(s.team_seed, 1, 8),
        cleanStr(s.skill_spread, 32),
        cleanInt(s.rs_base, -5000, 5000),
        cleanInt(s.rs_perf_bonus, -5000, 5000),
        cleanInt(s.lobby_rs_median, 0, 300000),
        cleanInt(s.lobby_rs_min, 0, 300000),
        cleanInt(s.lobby_rs_max, 0, 300000),
        s.lobby_console_pct != null ? Math.max(0, Math.min(1, Number(s.lobby_console_pct))) : null,
        cleanStr(s.cohort_hash, 64),
        cleanInt(s.party_size, 1, 6),
        cleanStr(s.player_exp_bucket, 16),
        normBuild(s.primary_build),
        cleanStr(s.primary_weapon, 48),
        s.weapon_share_30d != null ? Math.max(0, Math.min(1, Number(s.weapon_share_30d))) : null,
        s.build_share_30d != null ? Math.max(0, Math.min(1, Number(s.build_share_30d))) : null,
        s.swapped_weapon == null ? null : s.swapped_weapon ? 1 : 0,
        s.swapped_build == null ? null : s.swapped_build ? 1 : 0,
        cleanInt(s.feeling, 1, 5),
        tagsJson,
        cleanStr(s.feeling_source, 16),
        cleanInt(s.feeling_delay_s, 0, 86400 * 365),
        cleanInt(s.reactions_laugh, 0, 500) || 0,
        cleanInt(s.reactions_shout, 0, 500) || 0,
        s.calibrated ? 1 : 0,
        cleanInt(s.scoreboard_reads, 0, 500) || 0,
        s.settled ? 1 : 0,
        s.from_video ? 1 : 0,
        cleanStr(s.lobby_fingerprint, 160)
      ),
      env.DB.prepare("DELETE FROM submission_rounds WHERE submission_hash = ?1").bind(s.submission_hash)
    );
  }

  const subResults = await env.DB.batch(subStmts);
  const existingSet = new Set((subResults[0]?.results || []).map((r) => r.submission_hash));
  let accepted = 0;
  let updated = 0;
  for (const h of hashes) {
    if (existingSet.has(h)) updated++;
    else accepted++;
  }

  // Step B: insert all rounds across all submissions in one batch.
  const roundStmts = [];
  const roundMeta = [];
  for (const s of uniqueItems) {
    const rounds = Array.isArray(s.rounds) ? s.rounds.slice(0, 5) : [];
    for (const rd of rounds) {
      roundMeta.push(rd);
      roundStmts.push(
        env.DB.prepare(
          `INSERT INTO submission_rounds (
            submission_hash, round_index, round_stage, map, map_variant, weather,
            world_events, duration_s, result, team_count, two_sides,
            cashouts_started, cashouts_stolen, cashouts_defended, doubled_cashouts,
            elims, deaths, assists, revives, combat, support, objective,
            cost_wiped, cost_lost_fight, cost_late_death, cost_same_player, cost_died_again
          ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6,
            ?7, ?8, ?9, ?10, ?11,
            ?12, ?13, ?14, ?15,
            ?16, ?17, ?18, ?19, ?20, ?21, ?22,
            ?23, ?24, ?25, ?26, ?27
          )`
        ).bind(
          s.submission_hash,
          cleanInt(rd.round_index, 1, 5) || 1,
          cleanStr(rd.round_stage, 16) || "single",
          cleanStr(rd.map, 48),
          cleanStr(rd.map_variant, 48),
          cleanStr(rd.weather, 48),
          JSON.stringify(cleanTags(rd.world_events)),
          cleanInt(rd.duration_s, 0, 3600),
          cleanStr(rd.result, 24),
          cleanInt(rd.team_count, 2, 4),
          rd.two_sides ? 1 : 0,
          cleanInt(rd.cashouts_started, 0, 50) || 0,
          cleanInt(rd.cashouts_stolen, 0, 50) || 0,
          cleanInt(rd.cashouts_defended, 0, 50) || 0,
          cleanInt(rd.doubled_cashouts, 0, 50) || 0,
          cleanInt(rd.elims, 0, 500) || 0,
          cleanInt(rd.deaths, 0, 500) || 0,
          cleanInt(rd.assists, 0, 500) || 0,
          cleanInt(rd.revives, 0, 500) || 0,
          cleanInt(rd.combat, 0, 200000),
          cleanInt(rd.support, 0, 200000),
          cleanInt(rd.objective, 0, 200000),
          cleanInt(rd.cost_wiped, 0, 100) || 0,
          cleanInt(rd.cost_lost_fight, 0, 100) || 0,
          cleanInt(rd.cost_late_death, 0, 100) || 0,
          cleanInt(rd.cost_same_player, 0, 100) || 0,
          cleanInt(rd.cost_died_again, 0, 100) || 0
        )
      );
    }
  }

  const childStmts = [];
  if (roundStmts.length > 0) {
    const roundResults = await env.DB.batch(roundStmts);
    for (let i = 0; i < roundResults.length; i++) {
      const roundId = roundResults[i]?.meta?.last_row_id;
      if (!roundId) continue;
      const rd = roundMeta[i];

      for (const t of (Array.isArray(rd.teams) ? rd.teams : []).slice(0, 4)) {
        childStmts.push(
          env.DB.prepare(
            `INSERT INTO round_teams (
              round_id, team_slot, is_own_team, comp, team_cash, team_kills,
              team_deaths, wipes_suffered, wipes_dealt, had_leaver, had_backfill, round_placement
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)`
          ).bind(
            roundId,
            cleanInt(t.team_slot, 0, 3) || 0,
            t.is_own_team ? 1 : 0,
            cleanStr(t.comp, 8),
            cleanInt(t.team_cash, 0, 500000),
            cleanInt(t.team_kills, 0, 500) || 0,
            cleanInt(t.team_deaths, 0, 500) || 0,
            cleanInt(t.wipes_suffered, 0, 50) || 0,
            cleanInt(t.wipes_dealt, 0, 50) || 0,
            t.had_leaver ? 1 : 0,
            t.had_backfill ? 1 : 0,
            cleanInt(t.round_placement, 1, 4)
          )
        );
      }
      for (const p of (Array.isArray(rd.players) ? rd.players : []).slice(0, 16)) {
        childStmts.push(
          env.DB.prepare(
            `INSERT INTO round_players (
              round_id, team_slot, player_slot, is_submitter, confirmed_board,
              build, console, rs_bucket, rank_tier, equipped_weapon, primary_weapon,
              weapons_used, specialization, gadgets, elims, deaths, assists, revives,
              combat, support, objective, left_early
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)`
          ).bind(
            roundId,
            cleanInt(p.team_slot, 0, 3) || 0,
            cleanInt(p.player_slot, 0, 15) || 0,
            p.is_submitter ? 1 : 0,
            p.confirmed_board ? 1 : 0,
            normBuild(p.build),
            p.console == null ? null : p.console ? 1 : 0,
            cleanInt(p.rs_bucket, 0, 300000),
            cleanStr(p.rank_tier, 24),
            cleanStr(p.equipped_weapon, 48),
            cleanStr(p.primary_weapon, 48),
            JSON.stringify(cleanTags(p.weapons_used)),
            cleanStr(p.specialization, 48),
            JSON.stringify(cleanTags(p.gadgets)),
            cleanInt(p.elims, 0, 500),
            cleanInt(p.deaths, 0, 500),
            cleanInt(p.assists, 0, 500),
            cleanInt(p.revives, 0, 500),
            cleanInt(p.combat, 0, 200000),
            cleanInt(p.support, 0, 200000),
            cleanInt(p.objective, 0, 200000),
            p.left_early ? 1 : 0
          )
        );
      }
      for (const wi of (Array.isArray(rd.weapon_interactions) ? rd.weapon_interactions : []).slice(0, 64)) {
        const wid = cleanStr(wi.weapon_id, 48);
        if (!wid) continue;
        childStmts.push(
          env.DB.prepare(
            `INSERT INTO round_weapon_interactions (
              round_id, weapon_id, killer_build, victim_build, killer_is_sub, victim_is_sub,
              kills, headshot_kills, quick_revived, traded, wipe_finishes, multi_attacker_deaths, avg_damage_taken
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)`
          ).bind(
            roundId,
            wid,
            normBuild(wi.killer_build),
            normBuild(wi.victim_build),
            wi.killer_is_sub ? 1 : 0,
            wi.victim_is_sub ? 1 : 0,
            cleanInt(wi.kills, 0, 500) || 0,
            cleanInt(wi.headshot_kills, 0, 500) || 0,
            cleanInt(wi.quick_revived, 0, 500) || 0,
            cleanInt(wi.traded, 0, 500) || 0,
            cleanInt(wi.wipe_finishes, 0, 500) || 0,
            cleanInt(wi.multi_attacker_deaths, 0, 500) || 0,
            cleanInt(wi.avg_damage_taken, 0, 5000)
          )
        );
      }
    }
  }

  // Step C: execute child inserts in chunks of 200 statements.
  const CHILD_BATCH = 200;
  for (let i = 0; i < childStmts.length; i += CHILD_BATCH) {
    await env.DB.batch(childStmts.slice(i, i + CHILD_BATCH));
  }

  logEvent({ level: "info", route: "POST /matches", accepted, updated, rounds: roundStmts.length, child_rows: childStmts.length });
  return json({ accepted, updated, rejected: 0 });
}

async function handlePatchFeeling(hash, request, env) {
  if (!HEX_RE.test(hash)) {
    return json({ error: "Invalid submission_hash" }, 400);
  }
  let body;
  try {
    body = await request.json();
  } catch {
    return json({ error: "Invalid JSON" }, 400);
  }
  if (hasPii(body)) {
    return json({ error: "PII pattern rejected" }, 400);
  }
  const feeling = body.feeling == null ? null : cleanInt(body.feeling, 1, 5);
  if (body.feeling != null && (feeling == null || Number(body.feeling) !== feeling)) {
    return json({ error: "feeling must be 1..5 or null" }, 400);
  }
  const tags = JSON.stringify(cleanTags(body.feeling_tags));
  const source = body.feeling_source === "popup" || body.feeling_source === "report" ? body.feeling_source : null;
  const delay = cleanInt(body.feeling_delay_s, 0, 86400 * 365);

  const res = await env.DB.prepare(
    `UPDATE submissions
       SET feeling = ?1, feeling_tags = ?2, feeling_source = ?3, feeling_delay_s = ?4, updated_at = ?5
     WHERE submission_hash = ?6`
  )
    .bind(feeling, tags, source, delay, new Date().toISOString(), hash)
    .run();

  return json({ ok: true, updated: Number(res.meta?.changes || 0) });
}

function addBucket(map, key, win, decided, elims, deaths, combat, support, objective, feeling, weight = 1) {
  if (!key) return;
  let b = map.get(key);
  if (!b) {
    b = {
      key,
      matches: 0,
      decided: 0,
      wins: 0,
      wr_lo: null,
      wr_hi: null,
      elims: 0,
      deaths: 0,
      combat: 0,
      support: 0,
      objective: 0,
      feeling_sum: 0,
      feeling_n: 0,
    };
    map.set(key, b);
  }
  b.matches += weight;
  if (decided) b.decided += weight;
  if (win) b.wins += weight;
  b.elims += (elims || 0) * weight;
  b.deaths += (deaths || 0) * weight;
  b.combat += (combat || 0) * weight;
  b.support += (support || 0) * weight;
  b.objective += (objective || 0) * weight;
  if (feeling >= 1 && feeling <= 5) {
    b.feeling_sum += feeling * weight;
    b.feeling_n += weight;
  }
}

function finalizeBuckets(map) {
  return [...map.values()]
    .map((b) => {
      const m = Math.round(b.matches);
      const d = Math.round(b.decided);
      const w = Math.round(b.wins);
      const ci = wilsonCi(w, d);
      return {
        key: b.key,
        matches: m,
        decided: d,
        wins: w,
        wr_lo: ci ? ci[0] : null,
        wr_hi: ci ? ci[1] : null,
        elims: Math.round(b.elims),
        deaths: Math.round(b.deaths),
        combat: Math.round(b.combat),
        support: Math.round(b.support),
        objective: Math.round(b.objective),
        feeling_sum: Math.round(b.feeling_sum),
        feeling_n: Math.round(b.feeling_n),
      };
    })
    .sort((a, b) => b.matches - a.matches || a.key.localeCompare(b.key));
}

const SPEC_ITEMS = new Set([
  "Charge 'N' Slam", "Cloaking Device", "Dematerializer", "Evasive Dash",
  "Goo Gun", "Grappling Hook", "Guardian Turret", "Healing Beam",
  "Mesh Shield", "Recon Senses", "Shockwave", "Winch Claw",
]);
const GADGET_ITEMS = new Set([
  "Anti-Gravity Cube", "APS Turret", "Barricade", "Breach Charge", "Breach Drill",
  "C4", "Data Reshaper", "Defibrillator", "Dome Shield", "Explosive Mine",
  "Flashbang", "Frag Grenade", "Gas Grenade", "Gas Mine", "Gateway",
  "Glitch Grenade", "Glitch Trap", "Goo Grenade", "Gravity Vortex", "H+ Infuser",
  "Hover Pad", "Jump Pad", "Lockbolt", "Mimic Device", "Mine", "Nullifier",
  "Proximity Sensor", "Pyro Grenade", "Pyro Mine", "RPG-7", "Smoke Grenade",
  "Sonar Grenade", "Stun Gun", "Thermal Bore", "Thermal Vision", "Tracking Dart",
  "Translocator", "Vanishing Bomb", "Zipline",
]);

function normCompForTeam(comp, isFiveVFive) {
  if (!comp) return null;
  const clean = String(comp).toUpperCase().replace(/[^LMH]/g, "");
  if (isFiveVFive) {
    return clean.length >= 4 && clean.length <= 5 ? clean.split("").sort().join("") : null;
  }
  return clean.length === 3 ? clean.split("").sort().join("") : null;
}

async function handleGetPatches(url, env) {
  const season = cleanInt(url.searchParams.get("season"), 1, 30);
  const version = cleanStr(url.searchParams.get("version"), 24);
  const entity = cleanStr(url.searchParams.get("entity"), 48);
  const type = cleanStr(url.searchParams.get("type"), 24);
  const kind = cleanStr(url.searchParams.get("kind"), 24);

  const pWhere = [];
  const pParams = [];
  if (season) {
    pParams.push(season);
    pWhere.push(`season = ?${pParams.length}`);
  }
  if (version) {
    pParams.push(version);
    pWhere.push(`version = ?${pParams.length}`);
  }
  const pSql = `SELECT version, season, title, released_at, ended_at, url, is_hotfix, is_major, change_count FROM patches ${pWhere.length ? "WHERE " + pWhere.join(" AND ") : ""} ORDER BY released_at DESC`;
  const pRes = await env.DB.prepare(pSql).bind(...pParams).all();
  const patches = (pRes.results || []).map((p) => ({
    ...p,
    is_hotfix: !!p.is_hotfix,
    is_major: !!p.is_major,
  }));

  const cWhere = [];
  const cParams = [];
  if (season) {
    cParams.push(season);
    cWhere.push(`p.season = ?${cParams.length}`);
  }
  if (version) {
    cParams.push(version);
    cWhere.push(`c.patch_version = ?${cParams.length}`);
  }
  if (entity) {
    cParams.push(`%${entity}%`);
    cWhere.push(`c.entity_name LIKE ?${cParams.length}`);
  }
  if (type) {
    cParams.push(type);
    cWhere.push(`c.entity_type = ?${cParams.length}`);
  }
  if (kind) {
    cParams.push(kind);
    cWhere.push(`c.change_kind = ?${cParams.length}`);
  }
  const cSql = `SELECT c.patch_version, p.season, p.released_at, c.entity_type, c.entity_name, c.build, c.change_kind, c.summary, c.dev_note
    FROM patch_changes c
    JOIN patches p ON p.version = c.patch_version
    ${cWhere.length ? "WHERE " + cWhere.join(" AND ") : ""}
    ORDER BY p.released_at DESC, c.id ASC LIMIT 1200`;
  const cRes = await env.DB.prepare(cSql).bind(...cParams).all();
  const changes = cRes.results || [];
  const seasons = [...new Set(patches.map((p) => p.season))].sort((a, b) => b - a);
  return json({ generated_at: new Date().toISOString(), seasons, patches, changes }, 200, {
    "Cache-Control": "public, max-age=600",
  });
}

async function handleGetCommunity(url, env) {
  const { baseline, ruby_cutoff_rs } = await getBaseline(env.DB);
  const days = cleanInt(url.searchParams.get("days"), 0, 3650) || 0;
  const seasonFilter = cleanInt(url.searchParams.get("season"), 1, 30);
  const patchFilter = cleanStr(url.searchParams.get("patch"), 24);
  const mode = cleanStr(url.searchParams.get("mode"), 48);
  const build = normBuild(url.searchParams.get("build"));
  const rank = cleanStr(url.searchParams.get("rank"), 24);
  const scope = url.searchParams.get("scope") === "self" ? "self" : "lobbies";

  let allPatches = [];
  try {
    const patchRes = await env.DB.prepare(
      "SELECT version, season, title, released_at, ended_at, url, is_hotfix, is_major, change_count FROM patches ORDER BY released_at DESC"
    ).all();
    allPatches = (patchRes.results || []).map((p) => ({
      ...p,
      is_hotfix: !!p.is_hotfix,
      is_major: !!p.is_major,
    }));
  } catch {
    allPatches = [];
  }
  const available_seasons = [...new Set(allPatches.map((p) => p.season))].sort((a, b) => b - a);
  const available_patches = allPatches;

  const where = ["from_video = 0"];
  const params = [];
  if (patchFilter) {
    const pInfo = allPatches.find((p) => p.version === patchFilter);
    if (pInfo) {
      params.push(pInfo.released_at.slice(0, 13) + ":00:00Z");
      where.push(`played_hour >= ?${params.length}`);
      if (pInfo.ended_at) {
        params.push(pInfo.ended_at.slice(0, 13) + ":00:00Z");
        where.push(`played_hour < ?${params.length}`);
      }
    }
  } else if (seasonFilter) {
    const sp = allPatches.filter((p) => p.season === seasonFilter);
    if (sp.length) {
      const oldest = sp[sp.length - 1];
      const newest = sp[0];
      params.push(oldest.released_at.slice(0, 13) + ":00:00Z");
      where.push(`played_hour >= ?${params.length}`);
      if (newest.ended_at) {
        params.push(newest.ended_at.slice(0, 13) + ":00:00Z");
        where.push(`played_hour < ?${params.length}`);
      }
    }
  } else if (days > 0) {
    const cut = new Date(Date.now() - days * 86400_000).toISOString();
    params.push(cut);
    where.push(`played_hour >= ?${params.length}`);
  }
  if (mode) {
    params.push(mode);
    where.push(`mode = ?${params.length}`);
  }
  if (build) {
    params.push(build);
    where.push(`primary_build = ?${params.length}`);
  }
  if (rank) {
    params.push(rank);
    where.push(`rank_tier = ?${params.length}`);
  }

  const allMetaRows = await env.DB.prepare(
    "SELECT DISTINCT mode, rank_tier FROM submissions WHERE from_video = 0"
  ).all();
  const modeSet = new Set();
  const rankSet = new Set();
  for (const r of allMetaRows.results || []) {
    if (r.mode) modeSet.add(r.mode);
    if (r.rank_tier) rankSet.add(r.rank_tier);
  }
  const available_modes = [...modeSet].sort();
  const available_ranks = RANK_ORDER.filter((rk) => rankSet.has(rk));

  const subRes = await env.DB.prepare(
    `SELECT * FROM submissions WHERE ${where.join(" AND ")} ORDER BY played_hour DESC LIMIT 2000`
  )
    .bind(...params)
    .all();
  const subs = subRes.results || [];

  // Per-cohort weight cap so a single heavy contributor cannot dominate rollups.
  const cohortCounts = new Map();
  for (const s of subs) {
    const c = s.cohort_hash || s.submission_hash;
    cohortCounts.set(c, (cohortCounts.get(c) || 0) + 1);
  }
  const maxPerCohort = subs.length >= MIN_MATCHES ? Math.max(1, Math.floor(subs.length * COHORT_CAP_SHARE)) : Infinity;
  const weightOf = (s) => {
    const c = s.cohort_hash || s.submission_hash;
    const cnt = cohortCounts.get(c) || 1;
    return cnt > maxPerCohort ? maxPerCohort / cnt : 1;
  };

  const maps = new Map();
  const modes = new Map();
  const builds = new Map();
  const weapons = new Map();
  const ranks = new Map();
  const specMap = new Map();
  const oppMap = new Map();
  const matchMap = new Map();
  const frustMap = new Map();
  const weaponBuilds = new Map();
  const deathsToWeapon = new Map();
  const feeling_counts = [0, 0, 0, 0, 0];
  const compMap = new Map();
  const compVsMap = new Map();
  const synMap = new Map();
  const anchorTotals = new Map();
  const prePatchW = new Map();
  const postPatchW = new Map();

  // Pick the active patch with changes for before/after impact chips.
  const activePatch =
    (patchFilter && allPatches.find((p) => p.version === patchFilter)) ||
    allPatches.find((p) => p.change_count > 0 && p.season === 12) ||
    allPatches.find((p) => p.change_count > 0) ||
    null;
  const activePatchMs = activePatch ? Date.parse(activePatch.released_at) : null;
  let activeChanges = [];
  if (activePatch) {
    try {
      const acRes = await env.DB.prepare(
        "SELECT entity_type, entity_name, build, change_kind, summary FROM patch_changes WHERE patch_version = ?1"
      )
        .bind(activePatch.version)
        .all();
      activeChanges = acRes.results || [];
    } catch {
      activeChanges = [];
    }
  }

  let total_wins = 0;
  let total_decided = 0;
  let total_elims = 0;
  let total_deaths = 0;
  let total_assists = 0;
  let total_revives = 0;
  let fSum = 0;
  let fN = 0;

  // Fetch child rows in bulk for matched submissions.
  const hashes = subs.map((s) => s.submission_hash);
  const roundsBySub = new Map();
  const teamsByRound = new Map();
  const playersByRound = new Map();
  const wiByRound = new Map();

  for (let i = 0; i < hashes.length; i += 80) {
    const chunk = hashes.slice(i, i + 80);
    const ph = chunk.map((_, idx) => `?${idx + 1}`).join(",");
    const rRes = await env.DB.prepare(`SELECT * FROM submission_rounds WHERE submission_hash IN (${ph})`)
      .bind(...chunk)
      .all();
    const rIds = [];
    for (const r of rRes.results || []) {
      rIds.push(r.id);
      if (!roundsBySub.has(r.submission_hash)) roundsBySub.set(r.submission_hash, []);
      roundsBySub.get(r.submission_hash).push(r);
    }
    for (let j = 0; j < rIds.length; j += 80) {
      const rChunk = rIds.slice(j, j + 80);
      const rph = rChunk.map((_, idx) => `?${idx + 1}`).join(",");
      const [tRes, pRes, wiRes] = await Promise.all([
        env.DB.prepare(`SELECT * FROM round_teams WHERE round_id IN (${rph})`).bind(...rChunk).all(),
        env.DB.prepare(`SELECT * FROM round_players WHERE round_id IN (${rph})`).bind(...rChunk).all(),
        env.DB.prepare(`SELECT * FROM round_weapon_interactions WHERE round_id IN (${rph})`).bind(...rChunk).all(),
      ]);
      for (const t of tRes.results || []) {
        if (!teamsByRound.has(t.round_id)) teamsByRound.set(t.round_id, []);
        teamsByRound.get(t.round_id).push(t);
      }
      for (const p of pRes.results || []) {
        if (!playersByRound.has(p.round_id)) playersByRound.set(p.round_id, []);
        playersByRound.get(p.round_id).push(p);
      }
      for (const wi of wiRes.results || []) {
        if (!wiByRound.has(wi.round_id)) wiByRound.set(wi.round_id, []);
        wiByRound.get(wi.round_id).push(wi);
      }
    }
  }

  for (const s of subs) {
    const wt = weightOf(s);
    const decided = s.result === "victory" || s.result === "out" || s.result === "defeat";
    const win = s.result === "victory";
    const rds = roundsBySub.get(s.submission_hash) || [];
    let el = 0, de = 0, as = 0, rv = 0, co = 0, su = 0, ob = 0;
    for (const rd of rds) {
      el += rd.elims || 0;
      de += rd.deaths || 0;
      as += rd.assists || 0;
      rv += rd.revives || 0;
      co += rd.combat || 0;
      su += rd.support || 0;
      ob += rd.objective || 0;
    }
    if (decided) total_decided++;
    if (win) total_wins++;
    total_elims += el;
    total_deaths += de;
    total_assists += as;
    total_revives += rv;
    if (s.feeling >= 1 && s.feeling <= 5) {
      fSum += s.feeling;
      fN++;
      feeling_counts[s.feeling - 1]++;
    }
    addBucket(maps, rds[0]?.map, win, decided, el, de, co, su, ob, s.feeling, wt);
    addBucket(modes, s.mode, win, decided, el, de, co, su, ob, s.feeling, wt);
    addBucket(ranks, s.rank_tier, win, decided, el, de, co, su, ob, s.feeling, wt);

    const tags = (() => {
      try {
        return JSON.parse(s.feeling_tags || "[]");
      } catch {
        return [];
      }
    })();

    if (scope === "self") {
      addBucket(builds, BUILD_NAME[s.primary_build], win, decided, el, de, co, su, ob, s.feeling, wt);
      if (s.primary_weapon) {
        addBucket(weapons, s.primary_weapon, win, decided, el, de, co, su, ob, s.feeling, wt);
        if (s.primary_build) {
          if (!weaponBuilds.has(s.primary_weapon)) weaponBuilds.set(s.primary_weapon, new Map());
          const bm = weaponBuilds.get(s.primary_weapon);
          bm.set(s.primary_build, (bm.get(s.primary_build) || 0) + 1);
        }
      }
    } else {
      let sawLobby = false;
      for (const rd of rds) {
        const ts = teamsByRound.get(rd.id) || [];
        const ps = playersByRound.get(rd.id) || [];
        const tPlace = new Map(ts.map((t) => [t.team_slot, t.round_placement]));
        const others = ps.filter((p) => !p.is_submitter);
        if (others.length === 0) continue;
        sawLobby = true;
        for (const p of others) {
          const pl = tPlace.get(p.team_slot);
          const pDec = pl != null;
          const pWin = pl === 1;
          addBucket(builds, BUILD_NAME[p.build], pWin, pDec, p.elims, p.deaths, p.combat, p.support, p.objective, null, wt);
          const pw = p.primary_weapon || p.equipped_weapon;
          if (pw) {
            addBucket(weapons, pw, pWin, pDec, p.elims, p.deaths, p.combat, p.support, p.objective, null, wt);
            if (p.build) {
              if (!weaponBuilds.has(pw)) weaponBuilds.set(pw, new Map());
              const bm = weaponBuilds.get(pw);
              bm.set(p.build, (bm.get(p.build) || 0) + 1);
            }
          }
        }
      }
      if (!sawLobby) {
        addBucket(builds, BUILD_NAME[s.primary_build], win, decided, el, de, co, su, ob, s.feeling, wt);
        if (s.primary_weapon) addBucket(weapons, s.primary_weapon, win, decided, el, de, co, su, ob, s.feeling, wt);
      }
    }

    // Track team compositions, comp matchups, loadout synergies & patch impacts.
    const subMs = Date.parse(s.played_hour);
    const isPostPatch = activePatchMs != null && Number.isFinite(subMs) && subMs >= activePatchMs;
    for (const rd of rds) {
      const ts = teamsByRound.get(rd.id) || [];
      const ps = playersByRound.get(rd.id) || [];
      const isFiveVFive = !!rd.two_sides || (ts.length === 2 && ps.length >= 8);
      const tPlace = new Map(ts.map((t) => [t.team_slot, t.round_placement]));
      const cleanComps = [];
      for (const t of ts) {
        const cc = normCompForTeam(t.comp, isFiveVFive);
        if (!cc) continue;
        const size = cc.length;
        const ck = `${size}|${cc}`;
        let ce = compMap.get(ck);
        if (!ce) {
          ce = { comp: cc, team_size: size, rounds: 0, decided: 0, wins: 0, cash_sum: 0, cash_n: 0, wipes_sum: 0 };
          compMap.set(ck, ce);
        }
        ce.rounds++;
        if (t.round_placement != null) {
          ce.decided++;
          if (t.round_placement === 1) ce.wins++;
        }
        if (t.team_cash != null) {
          ce.cash_sum += t.team_cash;
          ce.cash_n++;
        }
        ce.wipes_sum += t.wipes_suffered || 0;
        cleanComps.push({ comp: cc, size, slot: t.team_slot, placement: t.round_placement });
      }
      // Comp vs Comp matchups (team A vs team B when both placements known).
      for (let i = 0; i < cleanComps.length; i++) {
        for (let j = 0; j < cleanComps.length; j++) {
          if (i === j) continue;
          const a = cleanComps[i];
          const b = cleanComps[j];
          if (a.size !== b.size || a.comp === b.comp || a.placement == null || b.placement == null) continue;
          const mk = `${a.size}|${a.comp}|${b.comp}`;
          let me = compVsMap.get(mk);
          if (!me) {
            me = { team_size: a.size, comp: a.comp, vs_comp: b.comp, matches: 0, wins: 0 };
            compVsMap.set(mk, me);
          }
          me.matches++;
          if (a.placement < b.placement) me.wins++;
        }
      }

      // Utility & teammate weapon pairings per player in the lobby.
      const teamPlayers = new Map();
      for (const p of ps) {
        if (!teamPlayers.has(p.team_slot)) teamPlayers.set(p.team_slot, []);
        teamPlayers.get(p.team_slot).push(p);
      }
      const addSyn = (anchor, buildCh, kind, partner, pWin, pDec) => {
        if (!anchor || !partner || anchor === partner) return;
        const sk = `${anchor}|${kind}|${partner}`;
        let se = synMap.get(sk);
        if (!se) {
          se = { anchor, build: buildCh || null, partner_kind: kind, partner, matches: 0, decided: 0, wins: 0 };
          synMap.set(sk, se);
        }
        se.matches++;
        if (pDec) {
          se.decided++;
          if (pWin) se.wins++;
        }
      };

      for (const p of ps) {
        const pl = tPlace.get(p.team_slot);
        const pDec = pl != null;
        const pWin = pl === 1;
        let used = [];
        try {
          used = JSON.parse(p.weapons_used || "[]");
        } catch {
          used = [];
        }
        const realWeapons = [];
        const specs = new Set(p.specialization ? [p.specialization] : []);
        const gadgets = new Set();
        try {
          for (const g of JSON.parse(p.gadgets || "[]")) if (g) gadgets.add(g);
        } catch {}
        for (const u of used) {
          if (SPEC_ITEMS.has(u)) specs.add(u);
          else if (GADGET_ITEMS.has(u)) gadgets.add(u);
          else realWeapons.push(u);
        }
        const anchor =
          (p.equipped_weapon && !SPEC_ITEMS.has(p.equipped_weapon) && !GADGET_ITEMS.has(p.equipped_weapon) ? p.equipped_weapon : null) ||
          (p.primary_weapon && !SPEC_ITEMS.has(p.primary_weapon) && !GADGET_ITEMS.has(p.primary_weapon) ? p.primary_weapon : null) ||
          realWeapons[0] ||
          null;
        if (!anchor) continue;
        let at = anchorTotals.get(anchor) || [0, 0, 0];
        at[0]++;
        if (pDec) {
          at[1]++;
          if (pWin) at[2]++;
        }
        anchorTotals.set(anchor, at);

        const targetPatchMap = isPostPatch ? postPatchW : prePatchW;
        let pwEnt = targetPatchMap.get(anchor) || [0, 0, 0];
        pwEnt[0]++;
        if (pDec) {
          pwEnt[1]++;
          if (pWin) pwEnt[2]++;
        }
        targetPatchMap.set(anchor, pwEnt);

        for (const sp of specs) addSyn(anchor, p.build, "specialization", sp, pWin, pDec);
        for (const g of gadgets) addSyn(anchor, p.build, "gadget", g, pWin, pDec);
        const mates = teamPlayers.get(p.team_slot) || [];
        for (const mt of mates) {
          if (mt.player_slot === p.player_slot) continue;
          const mw = mt.primary_weapon || mt.equipped_weapon;
          if (mw && !SPEC_ITEMS.has(mw) && !GADGET_ITEMS.has(mw)) {
            addSyn(anchor, p.build, "teammate_weapon", mw, pWin, pDec);
          }
        }
      }
    }

    if (s.primary_weapon && s.weapon_share_30d != null && decided) {
      let se = specMap.get(s.primary_weapon) || [0, 0, 0, 0];
      if (s.weapon_share_30d >= 0.6) {
        se[0]++;
        if (win) se[1]++;
      } else if (s.weapon_share_30d < 0.2) {
        se[2]++;
        if (win) se[3]++;
      }
      specMap.set(s.primary_weapon, se);
    }

    for (const rd of rds) {
      const ts = teamsByRound.get(rd.id) || [];
      const ps = playersByRound.get(rd.id) || [];
      const wis = wiByRound.get(rd.id) || [];
      if (s.primary_weapon) {
        const wipes = ts.find((t) => t.is_own_team)?.wipes_suffered || 0;
        for (const mt of ps.filter((p) => p.team_slot === 0 && !p.is_submitter)) {
          const oe = oppMap.get(s.primary_weapon) || [0, 0, 0, 0];
          oe[0]++;
          oe[1] += mt.deaths || 0;
          oe[2] += wipes;
          oe[3] += rd.cost_lost_fight || 0;
          oppMap.set(s.primary_weapon, oe);
        }
      }
      const killedSubBy = new Set();
      for (const wi of wis) {
        const mk = `${wi.weapon_id}|${wi.killer_build || ""}|${wi.victim_build || ""}`;
        let me = matchMap.get(mk);
        if (!me) {
          me = {
            weapon_id: wi.weapon_id,
            killer_build: wi.killer_build || null,
            victim_build: wi.victim_build || null,
            kills: 0,
            headshot_kills: 0,
            quick_revived: 0,
            traded: 0,
            wipe_finishes: 0,
            multi_attacker_deaths: 0,
          };
          matchMap.set(mk, me);
        }
        me.kills += wi.kills || 0;
        me.headshot_kills += wi.headshot_kills || 0;
        me.quick_revived += wi.quick_revived || 0;
        me.traded += wi.traded || 0;
        me.wipe_finishes += wi.wipe_finishes || 0;
        me.multi_attacker_deaths += wi.multi_attacker_deaths || 0;
        if (wi.killer_build) {
          if (!weaponBuilds.has(wi.weapon_id)) weaponBuilds.set(wi.weapon_id, new Map());
          const bm = weaponBuilds.get(wi.weapon_id);
          bm.set(wi.killer_build, (bm.get(wi.killer_build) || 0) + Math.max(1, wi.kills || 1));
        }
        if (wi.victim_is_sub) {
          deathsToWeapon.set(wi.weapon_id, (deathsToWeapon.get(wi.weapon_id) || 0) + (wi.kills || 0));
          killedSubBy.add(wi.weapon_id);
        }
      }
      if (s.feeling >= 1 && s.feeling <= 5) {
        const frustrated = tags.includes("frustrating_weapon");
        for (const wid of killedSubBy) {
          const fe = frustMap.get(wid) || [0, 0, 0, 0, 0];
          if (win) {
            fe[0]++;
            fe[1] += s.feeling;
          } else {
            fe[2]++;
            fe[3] += s.feeling;
          }
          if (frustrated) fe[4]++;
          frustMap.set(wid, fe);
        }
      }
    }
  }

  const weaponBuckets = finalizeBuckets(weapons);
  const totalDen = Math.max(1, scope === "self" ? subs.length : weaponBuckets.reduce((n, b) => Math.max(n, b.matches), 1));
  const bestBuild = (wid) => {
    const bm = weaponBuilds.get(wid);
    if (!bm) return null;
    let best = null, max = -1;
    for (const [b, cnt] of bm) {
      if (cnt > max) {
        max = cnt;
        best = b;
      }
    }
    return best;
  };

  const weapon_meta = weaponBuckets.map((b) => {
    const epm = b.elims / Math.max(1, b.matches);
    const fe = frustMap.get(b.key);
    const dt = deathsToWeapon.get(b.key) || 0;
    if (fe && fe[0] + fe[2] > 0) {
      const rated = fe[0] + fe[2];
      const af = (fe[1] + fe[3]) / rated;
      const feelUnfair = Math.max(0, Math.min(1, (5 - af) / 4));
      const tagRate = Math.max(0, Math.min(1, fe[4] / rated));
      const kp = Math.max(0, Math.min(1, epm / 12));
      return {
        weapon_id: b.key,
        build: bestBuild(b.key),
        matches: b.matches,
        decided: b.decided,
        wins: b.wins,
        wr_lo: b.wr_lo,
        wr_hi: b.wr_hi,
        pick_share: Math.max(0, Math.min(1, b.matches / totalDen)),
        elims_per_match: epm,
        deaths_to_weapon: dt,
        frustrated_reports: fe[4],
        avg_enemy_feeling: af,
        unfairness_score: Math.max(0, Math.min(100, (0.55 * feelUnfair + 0.25 * tagRate + 0.2 * kp) * 100)),
        unfairness_has_feel: true,
      };
    }
    const kdRatio = b.elims / Math.max(1, b.deaths);
    const kp = Math.max(0, Math.min(1, epm / 12));
    return {
      weapon_id: b.key,
      build: bestBuild(b.key),
      matches: b.matches,
      decided: b.decided,
      wins: b.wins,
      wr_lo: b.wr_lo,
      wr_hi: b.wr_hi,
      pick_share: Math.max(0, Math.min(1, b.matches / totalDen)),
      elims_per_match: epm,
      deaths_to_weapon: dt,
      frustrated_reports: 0,
      avg_enemy_feeling: null,
      unfairness_score: Math.max(0, Math.min(100, (Math.min(1, kdRatio / 2.5) * 0.45 + kp * 0.55) * 100)),
      unfairness_has_feel: false,
    };
  });

  const seenMeta = new Set(weapon_meta.map((w) => w.weapon_id));
  for (const [wid, fe] of frustMap) {
    if (seenMeta.has(wid)) continue;
    const rated = fe[0] + fe[2];
    if (!rated) continue;
    const dt = deathsToWeapon.get(wid) || 0;
    const m = Math.max(rated, dt);
    const af = (fe[1] + fe[3]) / rated;
    const ci = wilsonCi(fe[2], rated);
    const feelUnfair = Math.max(0, Math.min(1, (5 - af) / 4));
    const tagRate = Math.max(0, Math.min(1, fe[4] / rated));
    const kp = Math.max(0, Math.min(1, dt / Math.max(1, m) / 6));
    weapon_meta.push({
      weapon_id: wid,
      build: bestBuild(wid),
      matches: m,
      decided: rated,
      wins: fe[2],
      wr_lo: ci ? ci[0] : null,
      wr_hi: ci ? ci[1] : null,
      pick_share: Math.max(0, Math.min(1, m / Math.max(1, subs.length))),
      elims_per_match: dt / Math.max(1, m),
      deaths_to_weapon: dt,
      frustrated_reports: fe[4],
      avg_enemy_feeling: af,
      unfairness_score: Math.max(0, Math.min(100, (0.55 * feelUnfair + 0.25 * tagRate + 0.2 * kp) * 100)),
      unfairness_has_feel: true,
    });
  }
  weapon_meta.sort((a, b) => b.matches - a.matches || a.weapon_id.localeCompare(b.weapon_id));

  return json(
    {
      schema_version: 2,
      updated_at: new Date().toISOString(),
      total_matches: subs.length,
      total_wins,
      total_decided,
      total_elims,
      total_deaths,
      total_assists,
      total_revives,
      rated_matches: fN,
      avg_feeling: fN ? fSum / fN : null,
      feeling_counts,
      maps: finalizeBuckets(maps),
      modes: finalizeBuckets(modes),
      builds: finalizeBuckets(builds),
      weapons: weaponBuckets,
      ranks: finalizeBuckets(ranks),
      specialist_vs_flex: [...specMap.entries()].map(([weapon_id, [sm, sw, fm, fw]]) => {
        const sci = wilsonCi(sw, sm);
        const fci = wilsonCi(fw, fm);
        return {
          weapon_id,
          specialist_matches: sm,
          specialist_wins: sw,
          specialist_wr_lo: sci ? sci[0] : null,
          specialist_wr_hi: sci ? sci[1] : null,
          flex_matches: fm,
          flex_wins: fw,
          flex_wr_lo: fci ? fci[0] : null,
          flex_wr_hi: fci ? fci[1] : null,
        };
      }),
      opportunity_cost: [...oppMap.entries()]
        .map(([weapon_id, [n, md, w, lf]]) => ({
          weapon_id,
          teammate_rounds: n,
          avg_mate_deaths: n ? md / n : 0,
          avg_team_wipes: n ? w / n : 0,
          avg_lost_fights: n ? lf / n : 0,
        }))
        .sort((a, b) => b.teammate_rounds - a.teammate_rounds),
      matchups: [...matchMap.values()].sort((a, b) => b.kills - a.kills).slice(0, 50),
      social_carrying_capacity: [...frustMap.entries()]
        .map(([weapon_id, [wn, ws, ln, ls, fr]]) => ({
          weapon_id,
          win_rated: wn,
          win_avg_feeling: wn ? ws / wn : null,
          loss_rated: ln,
          loss_avg_feeling: ln ? ls / ln : null,
          frustrated_reports: fr,
        }))
        .sort((a, b) => b.win_rated + b.loss_rated - (a.win_rated + a.loss_rated)),
      weapon_meta,
      sources: [
        {
          source_id: "vshub_clips",
          display_name: "VSHUB Clips (Opt-in Community Telemetry)",
          matches: subs.length,
          attribution_url: "https://clips.vshub.io",
          license: "CC0-1.0",
        },
      ],
      baseline,
      ruby_cutoff_rs,
      available_modes,
      available_ranks,
      available_seasons,
      available_patches,
      team_comps: [...compMap.values()]
        .map((c) => {
          const ci = wilsonCi(c.wins, c.decided);
          return {
            comp: c.comp,
            team_size: c.team_size,
            rounds: c.rounds,
            decided: c.decided,
            wins: c.wins,
            wr_lo: ci ? ci[0] : null,
            wr_hi: ci ? ci[1] : null,
            avg_cash: c.cash_n ? c.cash_sum / c.cash_n : null,
            avg_wipes: c.rounds ? c.wipes_sum / c.rounds : 0,
          };
        })
        .sort((a, b) => b.rounds - a.rounds || a.comp.localeCompare(b.comp))
        .slice(0, 40),
      comp_matchups: [...compVsMap.values()]
        .map((m) => ({ ...m, wr: m.matches ? m.wins / m.matches : 0 }))
        .sort((a, b) => b.matches - a.matches)
        .slice(0, 60),
      loadout_synergies: [...synMap.values()]
        .map((sy) => {
          const at = anchorTotals.get(sy.anchor) || [0, 0, 0];
          const baseWr = at[1] ? at[2] / at[1] : null;
          const pairWr = sy.decided ? sy.wins / sy.decided : null;
          const ci = wilsonCi(sy.wins, sy.decided);
          return {
            anchor: sy.anchor,
            build: sy.build,
            partner_kind: sy.partner_kind,
            partner: sy.partner,
            matches: sy.matches,
            decided: sy.decided,
            wins: sy.wins,
            wr_lo: ci ? ci[0] : null,
            wr_hi: ci ? ci[1] : null,
            wr_lift: baseWr != null && pairWr != null ? pairWr - baseWr : null,
          };
        })
        .sort((a, b) => b.matches - a.matches || (b.wr_lift || -1) - (a.wr_lift || -1))
        .slice(0, 120),
      patch_impacts: activePatch
        ? activeChanges
            .filter((c) => ["weapon", "specialization", "gadget"].includes(c.entity_type))
            .map((c) => {
              const pre = prePatchW.get(c.entity_name) || [0, 0, 0];
              const post = postPatchW.get(c.entity_name) || [0, 0, 0];
              return {
                patch_version: activePatch.version,
                entity_type: c.entity_type,
                entity_name: c.entity_name,
                change_kind: c.change_kind,
                pre_matches: pre[0],
                pre_wr: pre[1] ? pre[2] / pre[1] : null,
                post_matches: post[0],
                post_wr: post[1] ? post[2] / post[1] : null,
              };
            })
        : [],
    },
    200,
    { "Cache-Control": "public, max-age=300" }
  );
}

async function refreshLeaderboardCutoff(env) {
  for (let season = 12; season >= 5; season--) {
    try {
      const resp = await fetch(`https://api.the-finals-leaderboard.com/v1/leaderboard/s${season}/crossplay`, {
        headers: { "User-Agent": "VSHUB-Clips-Community/2" },
      });
      if (!resp.ok) continue;
      const data = await resp.json();
      const rows = Array.isArray(data?.data) ? data.data : [];
      if (rows.length < 100) continue;
      const ruby = rows.find((r) => r.rank === 500)?.rankScore ?? null;
      const diamond = rows.find((r) => (r.league || "").toLowerCase().includes("diamond"))?.rankScore ?? null;
      await env.DB.prepare(
        `INSERT INTO leaderboard_cutoffs (season, platform_scope, captured_at, entry_count, ruby_cutoff_rs, diamond_cutoff_rs)
         VALUES (?1, 'crossplay', ?2, ?3, ?4, ?5)`
      )
        .bind(season, new Date().toISOString(), rows.length, ruby, diamond)
        .run();
      logEvent({ level: "info", job: "leaderboard_cutoff", season, entries: rows.length, ruby });
      return;
    } catch (e) {
      logEvent({ level: "warn", job: "leaderboard_cutoff", season, error: String(e) });
    }
  }
}

async function refreshLatestPatches(env) {
  try {
    const resp = await fetch("https://www.reachthefinals.com/patchnotes?format=json", {
      headers: { "User-Agent": "VSHUB-Clips-Community/2", Accept: "application/json" },
    });
    if (!resp.ok) return;
    const data = await resp.json();
    const items = Array.isArray(data?.items) ? data.items : [];
    let added = 0;
    for (const item of items) {
      const title = String(item?.title || "").trim();
      if (!/(UPDATE|HOTFIX|PATCH)/i.test(title)) continue;
      const vm = title.match(/\b(\d{1,2}\.\d{1,2}(?:\.\d{1,2})?)\b/);
      if (!vm) continue;
      const parts = vm[1].split(".");
      const version = parts.length === 2 ? `${parts[0]}.${parts[1]}.0` : parts.join(".");
      const existing = await env.DB.prepare("SELECT 1 FROM patches WHERE version = ?1").bind(version).first();
      if (existing) continue;
      const season = parseInt(parts[0], 10);
      if (!Number.isInteger(season) || season < 1) continue;
      const releasedAt = new Date(Number(item.publishOn || Date.now())).toISOString();
      const url = item.fullUrl ? `https://www.reachthefinals.com${item.fullUrl}` : null;
      const isHotfix = /hotfix/i.test(title) ? 1 : 0;
      const isMajor = /^\d+\.0\.0$/.test(version) ? 1 : 0;
      // Update previous newest patch's ended_at.
      await env.DB.batch([
        env.DB.prepare("UPDATE patches SET ended_at = ?1 WHERE ended_at IS NULL AND released_at < ?1").bind(releasedAt),
        env.DB.prepare(
          `INSERT OR IGNORE INTO patches (version, season, title, released_at, ended_at, url, is_hotfix, is_major, change_count)
           VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, 0)`
        ).bind(version, season, title, releasedAt, url, isHotfix, isMajor),
      ]);
      added++;
    }
    if (added > 0) logEvent({ level: "info", job: "refresh_patches", added });
  } catch (e) {
    logEvent({ level: "warn", job: "refresh_patches", error: String(e) });
  }
}

export default {
  async fetch(request, env, ctx) {
    if (request.method === "OPTIONS") {
      return new Response(null, { status: 204, headers: CORS });
    }
    const url = new URL(request.url);
    const path = url.pathname.replace(/\/+$/, "") || "/";
    try {
      if ((request.method === "GET" || request.method === "HEAD") && path === "/") {
        return Response.redirect("https://vshub.io/clips", 302);
      }
      if (request.method === "GET" && path === "/health") {
        return await handleHealth(env);
      }
      if (request.method === "POST" && path === "/matches") {
        return await handlePostMatches(request, env);
      }
      const m = path.match(/^\/matches\/([a-f0-9]{16,64})\/feeling$/i);
      if (request.method === "PATCH" && m) {
        return await handlePatchFeeling(m[1], request, env);
      }
      if (request.method === "GET" && path === "/community") {
        return await handleGetCommunity(url, env);
      }
      if (request.method === "GET" && path === "/patches") {
        return await handleGetPatches(url, env);
      }
      return json({ error: "Not found" }, 404);
    } catch (e) {
      logEvent({ level: "error", path, error: e instanceof Error ? e.message : String(e) });
      return json({ error: "Internal error" }, 500);
    }
  },

  async scheduled(controller, env, ctx) {
    ctx.waitUntil(Promise.all([refreshLeaderboardCutoff(env), refreshLatestPatches(env)]));
  },
};
