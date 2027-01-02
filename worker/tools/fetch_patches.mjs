#!/usr/bin/env node
// Fetches official THE FINALS patch notes from reachthefinals.com/patchnotes?format=json
// across Seasons 1-12, parses weapon/specialization/gadget/build/map/mode changes
// (skipping bugfixes/crashes/store/cosmetics), and emits:
//   - app/assets/patches.json   (bundled for offline/local desktop analytics)
//   - worker/patches_seed.sql   (idempotent Cloudflare D1 seed)
import fs from "node:fs";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "../..");
const CATALOG = JSON.parse(fs.readFileSync(path.join(ROOT, "app/assets/loadout_catalog.json"), "utf8"));
const OUT_JSON = path.join(ROOT, "app/assets/patches.json");
const OUT_SQL = path.join(ROOT, "worker/patches_seed.sql");

const BASE = "https://www.reachthefinals.com";
const UA = "VSHUB-Clips/0.27.0 (+https://vshub.io/clips)";

const KNOWN_MAPS = [
  "Monaco", "Seoul", "Skyway Stadium", "Las Vegas", "Las Vegas Stadium", "SYS$HORIZON",
  "Kyoto", "Fortune Stadium", "Bernal", "Nozomi Citadel", "Fangwai City",
  "Starlight Hollow", "Galaxy Estates", "P.E.A.C.E. Center",
];

const KNOWN_MODES = [
  "Cashout", "Ranked", "Ranked Cashout", "Quick Cash", "World Tour",
  "Bank It", "Power Shift", "Terminal Attack", "Team Deathmatch", "TDM",
  "Point Break", "Solo Showdown", "Head 2 Head",
];

const BUILD_NAMES = [
  ["Light", "L"],
  ["Medium", "M"],
  ["Heavy", "H"],
];

const entityLookup = new Map();
function normKey(s) {
  return String(s || "")
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/['’"`]/g, "")
    .replace(/[^a-z0-9+$.]+/g, " ")
    .trim();
}

for (const item of CATALOG) {
  entityLookup.set(normKey(item.name), { name: item.name, type: item.kind, build: item.build });
  for (const a of item.aliases || []) {
    if (!entityLookup.has(normKey(a))) {
      entityLookup.set(normKey(a), { name: item.name, type: item.kind, build: item.build });
    }
  }
}
for (const [b, code] of BUILD_NAMES) {
  entityLookup.set(normKey(b), { name: b, type: "build", build: code });
}
for (const m of KNOWN_MAPS) {
  entityLookup.set(normKey(m), { name: m, type: "map", build: null });
}
for (const m of KNOWN_MODES) {
  entityLookup.set(normKey(m), { name: m, type: "mode", build: null });
}

function decodeHtml(s) {
  return String(s || "")
    .replace(/&nbsp;/gi, " ")
    .replace(/&amp;/gi, "&")
    .replace(/&lt;/gi, "<")
    .replace(/&gt;/gi, ">")
    .replace(/&quot;/gi, '"')
    .replace(/&#39;|&apos;|&#x27;/gi, "'")
    .replace(/&#8217;|&#x2019;/gi, "'")
    .replace(/&#8211;|&ndash;/gi, "–")
    .replace(/&#8212;|&mdash;/gi, "—")
    .replace(/&#(\d+);/g, (_, n) => String.fromCharCode(Number(n)))
    .replace(/\u00a0/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

function stripTags(html) {
  return decodeHtml(String(html || "").replace(/<[^>]+>/g, " "));
}

function extractVersion(title, urlSlug) {
  const t = String(title || "");
  const m1 = t.match(/\b(\d{1,2}\.\d{1,2}(?:\.\d{1,2})?)\b/);
  if (m1) return m1[1];
  const m2 = String(urlSlug || "").match(/\/patchnotes\/(\d{1,2})-(\d{1,2})(?:-?(\d))?$/i);
  if (m2) {
    return m2[3] ? `${m2[1]}.${m2[2]}.${m2[3]}` : `${m2[1]}.${m2[2]}.0`;
  }
  const m3 = String(urlSlug || "").match(/\/patchnotes\/(\d{1,2})-(\d)(\d)$/i);
  if (m3) return `${m3[1]}.${m3[2]}.${m3[3]}`;
  return null;
}

function isRealPatch(item) {
  const title = decodeHtml(item.title || "");
  const up = title.toUpperCase();
  if (/(MEET THE TALENT|LETTER FROM|ESPORTS|STORE UPDATE|COSMETIC|BUNDLE|TWITCH DROPS|CREATOR|TOURNAMENT RECAP|MAJOR|DEV BLOG)/i.test(up) && !/(UPDATE|HOTFIX|PATCH)/i.test(up)) {
    return false;
  }
  const v = extractVersion(title, item.fullUrl);
  if (!v) return false;
  return /(UPDATE|HOTFIX|PATCH|SEASON|BALANCE|NOTES|\b\d+\.\d+)/i.test(up);
}

function normalizeVersion(v) {
  const parts = String(v).split(".").map((n) => parseInt(n, 10));
  if (parts.length === 2) return `${parts[0]}.${parts[1]}.0`;
  return parts.join(".");
}

function classifySection(text) {
  const u = normKey(text);
  if (/^(weapons?|weapon balance)$/.test(u)) return "weapon";
  if (/^(specializations?|specs?|abilities)$/.test(u)) return "specialization";
  if (/^(gadgets?|utilities?|utility)$/.test(u)) return "gadget";
  if (/^(builds?|archetypes?|contestant builds?|classes?)$/.test(u)) return "build";
  if (/^(maps?|arenas?)$/.test(u)) return "map";
  if (/^(game ?modes?|modes?)$/.test(u)) return "mode";
  if (/^(arena carriables?|carriables?)$/.test(u)) return "skip";
  return null;
}

function isSkipSection(text) {
  const u = normKey(text);
  return /^(bug ?fix|bugfix|fixes|stability|crash|crashes|audio|animation|ui|ux|hud|store|shop|cosmetics|dlc|skins|battle ?pass|sponsors?|contracts?|performance|localization|controller|settings|twitch|drops|events?|ltm|social|club|private match|matchmaking|anticheat|anti cheat|known issues|qol|quality of life|content and bug fixes|misc|general|security|graphics|rendering|vfx|sfx|sound|input|controls|menus?|text|career|leaderboards?)/.test(u);
}

function isBalanceHeader(text) {
  const u = normKey(text);
  return /\b(balance changes?|balance update|gameplay balance|weapon balance|game update balance|new weapon|new gadget|new specialization|new map|new mode)\b/.test(u);
}

function classifyChangeKind(bullets, devNote, isNewSection) {
  const all = bullets.join(" ").toLowerCase();
  if (isNewSection || /\b(added to the arena|new weapon|new gadget|new specialization|now available|introduced|debuts)\b/.test(all)) {
    return "added";
  }
  if (/\brework(ed)?\b|\boverhaul(ed)?\b|\bredesign(ed)?\b|\badded a charge-up\b|\bremoved from\b/.test(all + " " + (devNote || "").toLowerCase())) {
    return "rework";
  }

  let buff = 0;
  let nerf = 0;
  for (const b of bullets) {
    const s = b.toLowerCase();
    const inc = /\b(increased?|buff(ed)?|raised?|boost(ed)?|improved?|faster|quicker|expanded?|widened?|extended?|larger|stronger|more)\b/.test(s);
    const dec = /\b(decreased?|reduced?|nerf(ed)?|lowered?|shortened?|slower|smaller|weaker|less|removed?)\b/.test(s);
    const goodWhenLower = /\b(cooldown|reload|recoil|spread|bloom|dispersion|delay|charge[- ]?up|time to zoom|ads time|equip time|switch time|draw time|wind[- ]?up|spin[- ]?up|recovery|respawn|cost|decay|falloff|self[- ]?damage|heat|fuse|arm(ing)? time|startup|recovery)\b/.test(s);
    const badWhenHigher = /\b(cooldown|reload|recoil|spread|bloom|dispersion|delay|time to zoom|ads time|equip time|switch time|draw time|wind[- ]?up|spin[- ]?up|respawn|decay|self[- ]?damage|fuse|arm(ing)? time|heat)\b/.test(s);

    if (inc && !dec) {
      if (badWhenHigher) nerf += 1;
      else buff += 1;
    } else if (dec && !inc) {
      if (goodWhenLower) buff += 1;
      else nerf += 1;
    } else if (inc && dec) {
      buff += 0.5;
      nerf += 0.5;
    }
  }
  if (buff > nerf && buff >= 1) return "buff";
  if (nerf > buff && nerf >= 1) return "nerf";
  if (buff > 0 && nerf > 0) return "rework";
  return "adjust";
}

function matchEntity(line, currentType) {
  const cleaned = line
    .replace(/\s*\([^)]{0,30}\)\s*$/g, "")
    .replace(/[:–—-]+$/g, "")
    .trim();
  if (!cleaned || cleaned.length > 42) return null;
  const k = normKey(cleaned);
  if (entityLookup.has(k)) {
    return entityLookup.get(k);
  }
  // Check exact starts-with for "Cashout/Ranked" style headings.
  if (currentType === "mode" && cleaned.includes("/")) {
    const first = normKey(cleaned.split("/")[0]);
    if (entityLookup.has(first)) return entityLookup.get(first);
  }
  // Exact match for sub-items in known section when title is short & capitalized.
  if (currentType && ["weapon", "specialization", "gadget"].includes(currentType)) {
    for (const [alias, meta] of entityLookup.entries()) {
      if (meta.type === currentType && k === alias) return meta;
    }
  }
  return null;
}

function parsePatchBody(html) {
  const clean = String(html || "")
    .replace(/<script[^>]*>[\s\S]*?<\/script>/gi, "")
    .replace(/<style[^>]*>[\s\S]*?<\/style>/gi, "");

  const tokens = [];
  const re = /<(h[1-5]|p|li)[^>]*>([\s\S]*?)<\/\1>/gi;
  let m;
  while ((m = re.exec(clean)) !== null) {
    const tag = m[1].toLowerCase();
    const rawInner = m[2];
    const text = stripTags(rawInner);
    if (!text) continue;
    const isBoldOnly = /^<(strong|b)[^>]*>[\s\S]*?<\/\1>$/i.test(rawInner.trim());
    tokens.push({ tag, text, isBoldOnly });
  }

  const changes = [];
  let inRelevant = false;
  let isNewSection = false;
  let sectionType = null;
  let curEntity = null;
  let curBullets = [];
  let curDevNote = null;

  const flush = () => {
    if (curEntity && curBullets.length > 0) {
      const summary = curBullets.slice(0, 4).join(" • ").slice(0, 320);
      const kind = classifyChangeKind(curBullets, curDevNote, isNewSection);
      changes.push({
        entity_type: curEntity.type,
        entity_name: curEntity.name,
        build: curEntity.build || null,
        change_kind: kind,
        summary,
        dev_note: curDevNote ? curDevNote.slice(0, 220) : null,
      });
    }
    curEntity = null;
    curBullets = [];
    curDevNote = null;
  };

  for (const tok of tokens) {
    const { tag, text, isBoldOnly } = tok;
    const isHeading = tag.startsWith("h") || (tag === "p" && isBoldOnly && text.length < 64);

    if (tag === "p" && /^dev\s*note\s*:/i.test(text)) {
      curDevNote = text.replace(/^dev\s*note\s*:\s*/i, "").trim();
      continue;
    }

    // Early S1/S2 patch notes place section headers & entity names inside nested <li> tags.
    if (tag === "li" && inRelevant && text.length <= 42) {
      const liSec = classifySection(text);
      if (liSec) {
        flush();
        if (liSec === "skip") {
          sectionType = null;
        } else {
          sectionType = liSec;
          isNewSection = false;
        }
        continue;
      }
      if (isSkipSection(text)) {
        flush();
        sectionType = null;
        inRelevant = false;
        continue;
      }
      const liEnt = sectionType ? matchEntity(text, sectionType) : null;
      if (liEnt) {
        flush();
        curEntity = liEnt;
        continue;
      }
    }

    if (isHeading) {
      const sec = classifySection(text);
      if (sec) {
        flush();
        if (sec === "skip") {
          sectionType = null;
          inRelevant = false;
        } else {
          sectionType = sec;
          inRelevant = true;
          isNewSection = false;
        }
        continue;
      }

      if (isBalanceHeader(text)) {
        flush();
        inRelevant = true;
        isNewSection = false;
        sectionType = null;
        continue;
      }

      if (/\b(new content|new additions|new features|season \d+ launch)\b/i.test(text)) {
        flush();
        inRelevant = true;
        isNewSection = true;
        sectionType = null;
        continue;
      }

      if (isSkipSection(text)) {
        flush();
        // Only exit relevant if it's a major heading or capitalized section header.
        if (tag === "h1" || tag === "h2" || tag === "h3" || text === text.toUpperCase() || text.includes("|")) {
          inRelevant = false;
          sectionType = null;
          isNewSection = false;
        }
        continue;
      }

      if (inRelevant && sectionType) {
        const ent = matchEntity(text, sectionType);
        if (ent) {
          flush();
          curEntity = ent;
          continue;
        }
      }

      // Check inline bold entity names like "AKM" inside <p><strong>AKM</strong></p> or plain <h4>AKM</h4>
      if (inRelevant && (tag === "h4" || tag === "h5" || isBoldOnly)) {
        const ent = matchEntity(text, sectionType);
        if (ent) {
          flush();
          curEntity = ent;
          continue;
        }
      }
      continue;
    }

    if (tag === "p" && inRelevant && sectionType && text.length <= 36) {
      const ent = matchEntity(text, sectionType);
      if (ent) {
        flush();
        curEntity = ent;
        continue;
      }
    }

    if (tag === "li" && inRelevant && curEntity) {
      // Skip obvious cosmetic/bugfix bullets inside entity blocks.
      if (/^(fixed|resolved|addressed) (a|an|the)? ?(bug|issue|crash|visual|animation|sound|audio|typo)/i.test(text)) {
        continue;
      }
      if (/^(adjusted|improved|updated) (skin|charm|reload animation|inspect|audio|sound|texture|icon|sfx|vfx)\b/i.test(text)) {
        continue;
      }
      curBullets.push(text.slice(0, 200));
    }
  }
  flush();

  // Deduplicate same entity within a single patch by merging summaries.
  const merged = new Map();
  for (const c of changes) {
    const key = `${c.entity_type}|${c.entity_name}`;
    if (!merged.has(key)) {
      merged.set(key, c);
    } else {
      const prev = merged.get(key);
      if (!prev.summary.includes(c.summary)) {
        prev.summary = `${prev.summary} • ${c.summary}`.slice(0, 320);
      }
      if (!prev.dev_note && c.dev_note) prev.dev_note = c.dev_note;
      if (prev.change_kind !== c.change_kind && c.change_kind === "added") prev.change_kind = "added";
    }
  }
  return [...merged.values()];
}

function sqlStr(v) {
  if (v == null) return "NULL";
  return `'${String(v).replace(/'/g, "''")}'`;
}

async function fetchJson(url) {
  const resp = await fetch(url, { headers: { "User-Agent": UA, Accept: "application/json" } });
  if (!resp.ok) throw new Error(`HTTP ${resp.status} for ${url}`);
  return resp.json();
}

async function main() {
  let url = `${BASE}/patchnotes?format=json`;
  const rawItems = [];
  const seenUrls = new Set();
  let page = 0;

  while (url && page < 40) {
    page++;
    if (seenUrls.has(url)) break;
    seenUrls.add(url);
    process.stdout.write(`Fetching page ${page}: ${url}\n`);
    const data = await fetchJson(url);
    const items = Array.isArray(data?.items) ? data.items : [];
    if (!items.length) break;
    rawItems.push(...items);

    const oldestMs = Math.min(...items.map((x) => Number(x.publishOn || Date.now())));
    const oldestYear = new Date(oldestMs).getUTCFullYear();
    if (oldestMs < Date.parse("2023-12-01T00:00:00Z") || oldestYear < 2023) break;

    const next = data?.pagination?.nextPageUrl;
    if (!next) break;
    url = next.startsWith("http") ? next : `${BASE}${next}`;
    if (!url.includes("format=json")) url += (url.includes("?") ? "&" : "?") + "format=json";
  }

  const patchMap = new Map();
  for (const item of rawItems) {
    if (!isRealPatch(item)) continue;
    const rawVer = extractVersion(item.title, item.fullUrl);
    if (!rawVer) continue;
    const version = normalizeVersion(rawVer);
    const season = parseInt(version.split(".")[0], 10);
    if (!Number.isInteger(season) || season < 1 || season > 20) continue;
    const bodyText = stripTags(item.body || "").slice(0, 80);
    const bodyDate = bodyText.match(/\b(202[3-9])[.\-\/](\d{2})[.\-\/](\d{2})\b/);
    const releasedAt = bodyDate
      ? `${bodyDate[1]}-${bodyDate[2]}-${bodyDate[3]}T12:00:00.000Z`
      : new Date(Number(item.publishOn || 0)).toISOString();
    if (releasedAt < "2023-12-01T00:00:00.000Z") continue;

    const fullUrl = item.fullUrl ? (item.fullUrl.startsWith("http") ? item.fullUrl : `${BASE}${item.fullUrl}`) : null;
    const title = decodeHtml(item.title || `Update ${version}`);
    const isHotfix = /hotfix/i.test(title);
    const isMajor = /^\d+\.0\.0$/.test(version);
    const parsedChanges = parsePatchBody(item.body || "");

    const existing = patchMap.get(version);
    if (existing && existing.changes.length >= parsedChanges.length) continue;

    patchMap.set(version, {
      version,
      season,
      title,
      released_at: releasedAt,
      url: fullUrl,
      is_hotfix: isHotfix,
      is_major: isMajor,
      changes: parsedChanges,
    });
  }

  const patches = [...patchMap.values()].sort((a, b) => Date.parse(b.released_at) - Date.parse(a.released_at));
  for (let i = 0; i < patches.length; i++) {
    patches[i].ended_at = i === 0 ? null : patches[i - 1].released_at;
  }

  // Keep patches that either have balance/content changes OR are major/season/numbered updates.
  const allChanges = [];
  const cleanPatches = patches.map((p) => {
    for (const c of p.changes) {
      allChanges.push({
        patch_version: p.version,
        season: p.season,
        released_at: p.released_at,
        ...c,
      });
    }
    return {
      version: p.version,
      season: p.season,
      title: p.title,
      released_at: p.released_at,
      ended_at: p.ended_at,
      url: p.url,
      is_hotfix: p.is_hotfix,
      is_major: p.is_major,
      change_count: p.changes.length,
    };
  });

  const seasons = [...new Set(cleanPatches.map((p) => p.season))].sort((a, b) => b - a);
  const archive = {
    generated_at: new Date().toISOString(),
    seasons,
    patches: cleanPatches,
    changes: allChanges,
  };
  fs.writeFileSync(OUT_JSON, JSON.stringify(archive, null, 2), "utf8");

  const sql = [];
  sql.push("-- Generated by worker/tools/fetch_patches.mjs — THE FINALS S1-S12 Patch Archive");
  for (const p of cleanPatches) {
    sql.push(
      `INSERT OR REPLACE INTO patches (version, season, title, released_at, ended_at, url, is_hotfix, is_major, change_count) VALUES (${sqlStr(p.version)}, ${p.season}, ${sqlStr(p.title)}, ${sqlStr(p.released_at)}, ${sqlStr(p.ended_at)}, ${sqlStr(p.url)}, ${p.is_hotfix ? 1 : 0}, ${p.is_major ? 1 : 0}, ${p.change_count});`
    );
  }
  const versions = cleanPatches.map((p) => sqlStr(p.version));
  for (let i = 0; i < versions.length; i += 40) {
    sql.push(`DELETE FROM patch_changes WHERE patch_version IN (${versions.slice(i, i + 40).join(", ")});`);
  }
  for (const c of allChanges) {
    sql.push(
      `INSERT INTO patch_changes (patch_version, entity_type, entity_name, build, change_kind, summary, dev_note) VALUES (${sqlStr(c.patch_version)}, ${sqlStr(c.entity_type)}, ${sqlStr(c.entity_name)}, ${sqlStr(c.build)}, ${sqlStr(c.change_kind)}, ${sqlStr(c.summary)}, ${sqlStr(c.dev_note)});`
    );
  }
  fs.writeFileSync(OUT_SQL, sql.join("\n") + "\n", "utf8");

  const bySeason = {};
  for (const p of cleanPatches) {
    bySeason[p.season] = (bySeason[p.season] || { patches: 0, changes: 0 });
    bySeason[p.season].patches++;
    bySeason[p.season].changes += p.change_count;
  }
  const byType = {};
  const byKind = {};
  for (const c of allChanges) {
    byType[c.entity_type] = (byType[c.entity_type] || 0) + 1;
    byKind[c.change_kind] = (byKind[c.change_kind] || 0) + 1;
  }

  console.log(`\nDONE: ${cleanPatches.length} patches, ${allChanges.length} changes across seasons ${seasons.join(", ")}`);
  console.log("By season:", JSON.stringify(bySeason));
  console.log("By type:", JSON.stringify(byType));
  console.log("By kind:", JSON.stringify(byKind));
  console.log(`JSON: ${OUT_JSON} (${fs.statSync(OUT_JSON).size} bytes)`);
  console.log(`SQL:  ${OUT_SQL} (${fs.statSync(OUT_SQL).size} bytes)`);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
