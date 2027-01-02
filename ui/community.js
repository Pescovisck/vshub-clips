"use strict";
// Visual-first Community meta dashboard: persistent filters, 2-axis Weapon Meta
// Quadrant scatter plot (Unfairness vs. Win rate / Pick rate vs. Win rate),
// class distribution bars, feel histogram, specialist-vs-flex dumbbell chart,
// opportunity-cost diverging bars, 3x3 build matchup heatmap, map art rows,
// rank badges, and opt-in open data controls (#22, #23).

const COMM_CUTS = [
  ["", "Overview", "chart-column"],
  ["weapons", "Weapons", "crosshair"],
  ["comps", "Comps", "users"],
  ["maps", "Maps & modes", "map"],
  ["patches", "Patches", "file-text"],
];

const COMM_DATA_CUT = ["data", "Data", "download"];

const COMM_ARENA_TABS = [
  ["maps", "Maps", "map"],
  ["modes", "Modes", "gamepad-2"],
  ["rank", "Rank", "medal"],
];

const COMM_FEEL_LABELS = [
  [1, "Rough"],
  [2, "Tough"],
  [3, "Okay"],
  [4, "Good"],
  [5, "Great"],
];

const COMM_PERIODS = [
  [7, "7 days"],
  [30, "30 days"],
  [0, "All"],
];

const BUILD_COLOR = {
  L: "#FFE600",
  M: "#22FF98",
  H: "#FF5722",
  Light: "#FFE600",
  Medium: "#22FF98",
  Heavy: "#FF5722",
};

const BUILD_NAME = { L: "Light", M: "Medium", H: "Heavy" };
const FEEL_COLOR = { 1: "#FF5722", 2: "#FF8A3D", 3: "#FFE600", 4: "#7BFFB2", 5: "#22FF98" };
const RANK_ICON = {
  Bronze: "img/ranks/League_Bronze_1.png",
  Silver: "img/ranks/League_Silver_1.png",
  Gold: "img/ranks/League_Gold_1.png",
  Platinum: "img/ranks/League_Platinum_1.png",
  Diamond: "img/ranks/League_Diamond_1.png",
  Ruby: "img/ranks/League_Ruby.png",
};

const commPick = {
  days: 0,
  timeMode: "recent",
  season: 0,
  patch: "",
  mode: "",
  build: "",
  rank: "",
  scope: "lobbies",
  arenaTab: "maps",
  axis: "unfair",
  axisSet: false,
  highlightWeapon: "",
  synAnchor: "",
  synBuild: "",
  patchSeason: 0,
  patchBuild: "",
  patchType: "",
  patchKind: "",
  patchQuery: "",
};

let commPatchesCache = null;
let commKeepPatchSearch = null;

const commPatchBadge = (kind) => {
  if (!kind) return "";
  const map = { buff: ["BUFF", "buff"], nerf: ["NERF", "nerf"], added: ["NEW", "added"], rework: ["REWORK", "rework"], adjust: ["TWEAK", "adjust"] };
  const [lbl, cls] = map[kind] || [kind.toUpperCase(), "adjust"];
  return `<span class="comm-pbadge comm-tag-${cls}">${esc(tr(lbl))}</span>`;
};

const commCompBadges = (comp) =>
  String(comp || "")
    .split("")
    .map((c) => `<i class="comm-cchip" style="background:${BUILD_COLOR[c] || "#7C8BFF"}">${esc(c)}</i>`)
    .join("");

const commCuts = (on) =>
  `<nav class="cuts comm-cuts" aria-label="${esc(tr("Community"))}">${COMM_CUTS.map(
    ([k, l, i]) =>
      `<a href="#/community${k ? "/" + k : ""}" class="${k === on ? "active" : ""}" ${k === on ? 'aria-current="page"' : ""}>${ico(i)}${esc(tr(l))}</a>`
  ).join("")}<a href="#/community/${COMM_DATA_CUT[0]}" class="comm-cut-data${on === COMM_DATA_CUT[0] ? " active" : ""}" ${on === COMM_DATA_CUT[0] ? 'aria-current="page"' : ""}>${ico(COMM_DATA_CUT[2])}${esc(tr(COMM_DATA_CUT[1]))}</a></nav>`;

const commPct = (v) => `${Math.round(v * 100)}%`;
const commKd = (e, d) => (e / Math.max(d, 1)).toFixed(2);
const commFeel = (sum, n) => (n ? `${(sum / n).toFixed(1)}` : "–");
const commLabelOf = (cut, key) =>
  cut === "maps" ? mapLook(key)?.title || key : cut === "builds" || cut === "rank" || cut === "modes" ? tr(key) : key;
const commBuildCol = (b) => BUILD_COLOR[b] || "#7C8BFF";
const commDecidedOf = (row) => (row.decided != null ? row.decided : row.matches);

const COMM_META = {
  maps: { col: "Map", none: "Community maps", best: (n) => tr("Highest win rate on {name}", { name: n }) },
  modes: { col: "Mode", none: "Community modes", best: (n) => tr("Highest win rate in {name}", { name: n }) },
  builds: { col: "Build", none: "Community builds", best: (n) => tr("Highest win rate as {name}", { name: n }) },
  weapons: { col: "Weapon", none: "Community weapons", best: (n) => tr("Most played weapon: {name}", { name: n }) },
  rank: { col: "Rank", none: "Community rank tiers", best: (n) => tr("Highest win rate in {name}", { name: n }) },
};

const commSortRows = (rows) =>
  [...rows].sort(
    (a, b) =>
      (commDecidedOf(b) >= FEW) - (commDecidedOf(a) >= FEW) ||
      (commDecidedOf(b) ? b.wins / commDecidedOf(b) : -1) - (commDecidedOf(a) ? a.wins / commDecidedOf(a) : -1) ||
      b.matches - a.matches
  );

function commBaselineBanner(data, settings) {
  if (data.live && data.live_ready) return "";
  const b = data.live_baseline || { ready: false, min_contributors: 25, min_matches: 500, contributors: 0, matches: 0 };
  const cPct = Math.min(100, Math.round((b.contributors / Math.max(1, b.min_contributors)) * 100));
  const mPct = Math.min(100, Math.round((b.matches / Math.max(1, b.min_matches)) * 100));
  const ruby = data.rollup?.ruby_cutoff_rs != null ? `<span class="comm-pill">${esc(tr("Ruby cutoff"))}: ${fmt(data.rollup.ruby_cutoff_rs)} RS</span>` : "";
  const scopeNote = data.active_scope === "self"
    ? tr("Showing your own matches until the community baseline unlocks.")
    : tr("Showing your lobbies (unbiased) until the community baseline unlocks.");
  return `<section class="panel comm-base">
    <div class="comm-base-top">
      <div>
        <b>${esc(tr("Collecting community baseline"))}</b>
        <small>${esc(scopeNote)}</small>
      </div>
      <div class="comm-base-acts">
        ${ruby}
        <label class="comm-base-opt">
          <span>${esc(tr("Contribute my matches"))}</span>
          <span class="switch"><input type="checkbox" class="comm-opt-sync" ${settings?.share_data ? "checked" : ""} aria-label="${esc(tr("Contribute my matches"))}" /></span>
        </label>
      </div>
    </div>
    <div class="comm-base-bars">
      <div class="comm-bmeter">
        <div><span>${esc(tr("Contributors"))}</span><b>${fmt(b.contributors)} / ${fmt(b.min_contributors)}</b></div>
        <span class="comm-mtrack"><i style="width:${cPct}%"></i></span>
      </div>
      <div class="comm-bmeter">
        <div><span>${esc(tr("Public matches"))}</span><b>${fmt(b.matches)} / ${fmt(b.min_matches)}</b></div>
        <span class="comm-mtrack"><i style="width:${mPct}%"></i></span>
      </div>
    </div>
  </section>`;
}

function commBuildSeg(id, active) {
  return `<div class="seg small comm-build-seg" id="${id}" role="radiogroup" aria-label="${esc(tr("Build"))}">${[
    ["", tr("All"), ""],
    ["L", "L", "#FFE600"],
    ["M", "M", "#22FF98"],
    ["H", "H", "#FF5722"],
  ]
    .map(
      ([k, lbl, col]) =>
        `<button type="button" role="radio" data-b="${k}" aria-checked="${k === active}" class="${k === active ? "active" : ""}">${col ? `<i class="comm-dot" style="background:${col}"></i>` : ""}${esc(lbl)}</button>`
    )
    .join("")}</div>`;
}

function commSidebarHtml(cut, data, archive = null) {
  if (cut === "patches") {
    const seasons = archive?.seasons || [];
    const activeCount =
      (commPick.patchSeason ? 1 : 0) +
      (commPick.patchBuild ? 1 : 0) +
      (commPick.patchType ? 1 : 0) +
      (commPick.patchKind ? 1 : 0) +
      (commPick.patchQuery.trim() ? 1 : 0);
    return `<aside class="panel comm-side" aria-label="${esc(tr("Filters"))}">
      <div class="comm-side-head">
        <div><h2>${esc(tr("Filters"))}</h2>${activeCount ? `<span class="comm-pill">${activeCount}</span>` : ""}</div>
        ${activeCount ? `<button type="button" class="btn small ghost" id="cp-reset">${ico("x")}${esc(tr("Reset"))}</button>` : ""}
      </div>
      <div class="comm-side-fields">
        <div class="comm-field">
          <label class="comm-flbl" for="cp-q">${esc(tr("Search"))}</label>
          <input type="search" id="cp-q" class="comm-search" value="${esc(commPick.patchQuery)}" placeholder="${esc(tr("Search item (e.g. LH1, Dome Shield)…"))}" />
        </div>
        <div class="comm-field">
          <label class="comm-flbl" for="cp-season">${esc(tr("Season"))}</label>
          <select id="cp-season" aria-label="${esc(tr("Season"))}"><option value="0">${esc(tr("Every season"))}</option>${seasons
            .map((sn) => `<option value="${sn}" ${sn === commPick.patchSeason ? "selected" : ""}>${esc(tr("Season {n}", { n: sn }))}</option>`)
            .join("")}</select>
        </div>
        <div class="comm-field">
          <span class="comm-flbl">${esc(tr("Build"))}</span>
          ${commBuildSeg("cp-build", commPick.patchBuild)}
        </div>
        <div class="comm-field">
          <label class="comm-flbl" for="cp-type">${esc(tr("Category"))}</label>
          <select id="cp-type" aria-label="${esc(tr("Category"))}">${[
            ["", "All categories"],
            ["weapon", "Weapons"],
            ["specialization", "Specializations"],
            ["gadget", "Gadgets"],
            ["build", "Builds"],
            ["map", "Maps"],
            ["mode", "Modes"],
          ]
            .map(([k, l]) => `<option value="${k}" ${k === commPick.patchType ? "selected" : ""}>${esc(tr(l))}</option>`)
            .join("")}</select>
        </div>
        <div class="comm-field">
          <label class="comm-flbl" for="cp-kind">${esc(tr("Change type"))}</label>
          <select id="cp-kind" aria-label="${esc(tr("Change type"))}">${[
            ["", "All changes"],
            ["added", "Added"],
            ["buff", "Buff"],
            ["nerf", "Nerf"],
            ["rework", "Rework"],
            ["adjust", "Tweak"],
          ]
            .map(([k, l]) => `<option value="${k}" ${k === commPick.patchKind ? "selected" : ""}>${esc(tr(l))}</option>`)
            .join("")}</select>
        </div>
      </div>
    </aside>`;
  }

  const modes = data.available_modes || [];
  const ranks = data.available_ranks || [];
  const seasons = data.available_seasons || [];
  const allPatches = data.available_patches || [];
  const tMode =
    commPick.timeMode === "patch" && allPatches.length
      ? "patch"
      : commPick.timeMode === "season" && seasons.length
        ? "season"
        : "recent";
  const scopes = [];
  if (data.live_ready) scopes.push(["community", tr("Live community")]);
  scopes.push(["lobbies", tr("My lobbies")], ["self", tr("My matches")]);
  const curScope = data.active_scope || commPick.scope;

  const tModes = [["recent", tr("Recent")]];
  if (seasons.length) tModes.push(["season", tr("Season")]);
  if (allPatches.length) tModes.push(["patch", tr("Patch")]);

  const shownPatches = commPick.season ? allPatches.filter((p) => p.season === commPick.season) : allPatches.slice(0, 35);
  let timeCtl = "";
  if (tMode === "recent") {
    timeCtl = `<div class="seg small" id="cm-days" role="radiogroup" aria-label="${esc(tr("Period"))}">${COMM_PERIODS.map(
      ([d, l]) => `<button type="button" role="radio" data-d="${d}" aria-checked="${d === commPick.days}" class="${d === commPick.days ? "active" : ""}">${esc(tr(l))}</button>`
    ).join("")}</div>`;
  } else if (tMode === "season") {
    timeCtl = `<select id="cm-season" aria-label="${esc(tr("Season"))}"><option value="0">${esc(tr("Every season"))}</option>${seasons
      .map((sn) => `<option value="${sn}" ${sn === commPick.season ? "selected" : ""}>${esc(tr("Season {n}", { n: sn }))}</option>`)
      .join("")}</select>`;
  } else {
    timeCtl = `<select id="cm-season" aria-label="${esc(tr("Season"))}"><option value="0">${esc(tr("Every season"))}</option>${seasons
      .map((sn) => `<option value="${sn}" ${sn === commPick.season ? "selected" : ""}>${esc(tr("Season {n}", { n: sn }))}</option>`)
      .join("")}</select>
      <select id="cm-patch" aria-label="${esc(tr("Patch"))}"><option value="">${esc(tr("Every patch"))}</option>${shownPatches
        .map((p) => `<option value="${esc(p.version)}" ${p.version === commPick.patch ? "selected" : ""}>v${esc(p.version)} · ${esc(String(p.released_at || "").slice(0, 10))}</option>`)
        .join("")}</select>`;
  }

  const activeCount =
    (commPick.days ? 1 : 0) +
    (commPick.season && !commPick.patch ? 1 : 0) +
    (commPick.patch ? 1 : 0) +
    (commPick.mode ? 1 : 0) +
    (commPick.build ? 1 : 0) +
    (commPick.rank ? 1 : 0);

  return `<aside class="panel comm-side" aria-label="${esc(tr("Filters"))}">
    <div class="comm-side-head">
      <div><h2>${esc(tr("Filters"))}</h2>${activeCount ? `<span class="comm-pill">${activeCount}</span>` : ""}</div>
      ${activeCount ? `<button type="button" class="btn small ghost" id="cm-reset">${ico("x")}${esc(tr("Reset"))}</button>` : ""}
    </div>
    <div class="comm-side-fields">
      <div class="comm-field">
        <span class="comm-flbl">${esc(tr("Scope"))}</span>
        <div class="seg small" id="cm-scope" role="radiogroup" aria-label="${esc(tr("Data scope"))}">${scopes
          .map(
            ([k, lbl]) =>
              `<button type="button" role="radio" data-s="${k}" aria-checked="${k === curScope}" class="${k === curScope ? "active" : ""}">${esc(lbl)}</button>`
          )
          .join("")}</div>
      </div>
      <div class="comm-field">
        <span class="comm-flbl">${esc(tr("Timeframe"))}</span>
        <div class="seg small" id="cm-tmode" role="radiogroup" aria-label="${esc(tr("Timeframe"))}">${tModes
          .map(
            ([k, lbl]) =>
              `<button type="button" role="radio" data-tm="${k}" aria-checked="${k === tMode}" class="${k === tMode ? "active" : ""}">${esc(lbl)}</button>`
          )
          .join("")}</div>
        <div class="comm-subctl">${timeCtl}</div>
      </div>
      <div class="comm-field">
        <span class="comm-flbl">${esc(tr("Build"))}</span>
        ${commBuildSeg("cm-build", commPick.build)}
      </div>
      <div class="comm-field">
        <label class="comm-flbl" for="cm-mode">${esc(tr("Mode"))}</label>
        <select id="cm-mode" aria-label="${esc(tr("Mode"))}"><option value="">${esc(tr("Every mode"))}</option>${modes
          .map((m) => `<option value="${esc(m)}" ${m === commPick.mode ? "selected" : ""}>${esc(tr(m))}</option>`)
          .join("")}</select>
      </div>
      <div class="comm-field">
        <label class="comm-flbl" for="cm-rank">${esc(tr("Rank"))}</label>
        <select id="cm-rank" aria-label="${esc(tr("Rank"))}"><option value="">${esc(tr("Every rank"))}</option>${ranks
          .map((rk) => `<option value="${esc(rk)}" ${rk === commPick.rank ? "selected" : ""}>${esc(tr(rk))}</option>`)
          .join("")}</select>
      </div>
    </div>
  </aside>`;
}

function wireCommFilters(cut, data) {
  const seasons = data?.available_seasons || [];
  const allPatches = data?.available_patches || [];
  $$("#cm-scope button").forEach((b) => {
    b.onclick = () => {
      commPick.scope = b.dataset.s;
      renderCommunity(cut);
    };
  });
  $$("#cm-tmode button").forEach((b) => {
    b.onclick = () => {
      const tm = b.dataset.tm;
      if (tm === "recent") {
        commPick.timeMode = "recent";
        commPick.season = 0;
        commPick.patch = "";
      } else if (tm === "season") {
        commPick.timeMode = "season";
        commPick.days = 0;
        commPick.patch = "";
        if (!commPick.season && seasons.length) commPick.season = seasons[0];
      } else if (tm === "patch") {
        commPick.timeMode = "patch";
        commPick.days = 0;
        if (!commPick.patch && allPatches.length) {
          const first = (commPick.season ? allPatches.filter((p) => p.season === commPick.season) : allPatches)[0] || allPatches[0];
          if (first) {
            commPick.patch = first.version;
            commPick.season = first.season;
          }
        }
      }
      renderCommunity(cut);
    };
  });
  $$("#cm-days button").forEach((b) => {
    b.onclick = () => {
      commPick.timeMode = "recent";
      commPick.days = Number(b.dataset.d);
      commPick.season = 0;
      commPick.patch = "";
      renderCommunity(cut);
    };
  });
  if ($("#cm-season")) {
    $("#cm-season").onchange = (e) => {
      commPick.season = Number(e.target.value) || 0;
      commPick.patch = "";
      commPick.days = 0;
      if (commPick.timeMode === "recent") commPick.timeMode = "season";
      renderCommunity(cut);
    };
  }
  if ($("#cm-patch")) {
    $("#cm-patch").onchange = (e) => {
      commPick.patch = e.target.value;
      commPick.days = 0;
      commPick.timeMode = "patch";
      if (commPick.patch) commPick.season = Number(commPick.patch.split(".")[0]) || 0;
      renderCommunity(cut);
    };
  }
  $$("#cm-build button").forEach((b) => {
    b.onclick = () => {
      commPick.build = b.dataset.b;
      renderCommunity(cut);
    };
  });
  if ($("#cm-mode")) {
    $("#cm-mode").onchange = (e) => {
      commPick.mode = e.target.value;
      renderCommunity(cut);
    };
  }
  if ($("#cm-rank")) {
    $("#cm-rank").onchange = (e) => {
      commPick.rank = e.target.value;
      renderCommunity(cut);
    };
  }
  if ($("#cm-reset")) {
    $("#cm-reset").onclick = () => {
      commPick.days = 0;
      commPick.timeMode = "recent";
      commPick.season = 0;
      commPick.patch = "";
      commPick.mode = "";
      commPick.build = "";
      commPick.rank = "";
      renderCommunity(cut);
    };
  }
}

function commMetaLegend() {
  return `<div class="comm-legend">
    <span><i class="comm-dot" style="background:${BUILD_COLOR.L}"></i>${esc(tr("Light"))}</span>
    <span><i class="comm-dot" style="background:${BUILD_COLOR.M}"></i>${esc(tr("Medium"))}</span>
    <span><i class="comm-dot" style="background:${BUILD_COLOR.H}"></i>${esc(tr("Heavy"))}</span>
  </div>`;
}

function commMetaPanel(data, axisDefault = "unfair") {
  const mode = commPick.axisSet ? commPick.axis : axisDefault;
  const pts = data.rollup.weapon_meta || [];
  const hasFeel = pts.some((p) => p.unfairness_has_feel);
  const badge =
    mode === "unfair"
      ? `<span class="comm-pill">${esc(tr(hasFeel ? "Feel + killfeed" : "Kill pressure"))}</span>`
      : "";
  return `<section class="panel comm-meta-card">
    <div class="comm-head-row comm-meta-head">
      <div class="comm-title-grp">
        <h2>${esc(tr("Weapon meta map"))}</h2>
        ${badge}
      </div>
      <div class="comm-head-acts">
        ${commMetaLegend()}
        <div class="seg small" id="cm-axis" role="radiogroup" aria-label="${esc(tr("Chart axes"))}">
          <button type="button" role="radio" data-ax="unfair" aria-checked="${mode === "unfair"}" class="${mode === "unfair" ? "active" : ""}">${esc(tr("Unfairness vs. Win rate"))}</button>
          <button type="button" role="radio" data-ax="pick" aria-checked="${mode === "pick"}" class="${mode === "pick" ? "active" : ""}">${esc(tr("Pick rate vs. Win rate"))}</button>
        </div>
      </div>
    </div>
    <div class="comm-scatter" id="cm-scatter"></div>
  </section>`;
}

function drawMetaScatter(data, axisMode) {
  const el = $("#cm-scatter");
  if (!el) return;
  const raw = (data.rollup.weapon_meta || []).filter((w) => w.matches > 0);
  if (!raw.length) {
    el.innerHTML = `<div class="empty">${esc(tr("No weapons yet."))}</div>`;
    return;
  }

  const pts = raw.map((w) => {
    const dec = w.decided || w.matches;
    const wr = dec ? w.wins / dec : 0;
    const yVal = axisMode === "pick" ? w.pick_share * 100 : w.unfairness_score;
    return { ...w, dec, wr, yVal };
  });

  const avgWr = data.rollup.total_decided ? (data.rollup.total_wins || 0) / data.rollup.total_decided : 0.5;
  const W = Math.max(540, el.clientWidth || 760);
  const H = 340;
  const L = 52;
  const R = 24;
  const T = 26;
  const B = 42;
  const iw = W - L - R;
  const ih = H - T - B;

  // Dynamic X domain around observed win rates (keeping mid at avgWr).
  const wrVals = pts.map((p) => p.wr);
  const minWr = Math.max(0, Math.min(...wrVals, avgWr - 0.15) - 0.05);
  const maxWr = Math.min(1, Math.max(...wrVals, avgWr + 0.15) + 0.05);
  const spanX = Math.max(0.2, maxWr - minWr);
  const x = (wr) => L + ((wr - minWr) / spanX) * iw;

  // Y domain.
  let yMin = 0;
  let yMax = 100;
  let yMid = 50;
  if (axisMode === "pick") {
    const mp = Math.max(...pts.map((p) => p.yVal), 10);
    yMax = Math.min(100, Math.ceil((mp * 1.18) / 5) * 5);
    const sortedY = [...pts].map((p) => p.yVal).sort((a, b) => a - b);
    yMid = sortedY[Math.floor(sortedY.length / 2)] || yMax / 2;
  }
  const y = (v) => T + (1 - (v - yMin) / Math.max(1, yMax - yMin)) * ih;
  const px = (n) => n.toFixed(1);

  const midX = Math.max(L, Math.min(W - R, x(avgWr)));
  const midY = Math.max(T, Math.min(H - B, y(yMid)));

  const qLabels =
    axisMode === "pick"
      ? [
          [L + 10, T + 16, "start", tr("Popular traps"), "warn"],
          [W - R - 10, T + 16, "end", tr("Meta staples"), "hot"],
          [L + 10, H - B - 10, "start", tr("Niche"), "dim"],
          [W - R - 10, H - B - 10, "end", tr("Hidden gems"), "good"],
        ]
      : [
          [L + 10, T + 16, "start", tr("Frustrating"), "warn"],
          [W - R - 10, T + 16, "end", tr("Overpowered"), "hot"],
          [L + 10, H - B - 10, "start", tr("Underperforming"), "dim"],
          [W - R - 10, H - B - 10, "end", tr("Sleeper strong"), "good"],
        ];

  // Gridlines.
  let grid = "";
  const xStep = spanX > 0.6 ? 0.2 : 0.1;
  for (let v = Math.ceil(minWr / xStep) * xStep; v <= maxWr + 1e-6; v += xStep) {
    grid += `<line x1="${px(x(v))}" x2="${px(x(v))}" y1="${T}" y2="${H - B}" class="g"/>`;
    grid += `<text x="${px(x(v))}" y="${H - B + 16}" class="gl" text-anchor="middle">${commPct(v)}</text>`;
  }
  const yTicks = axisMode === "pick" ? [0, yMax * 0.25, yMax * 0.5, yMax * 0.75, yMax] : [0, 25, 50, 75, 100];
  for (const v of yTicks) {
    grid += `<line x1="${L}" x2="${W - R}" y1="${px(y(v))}" y2="${px(y(v))}" class="g"/>`;
    grid += `<text x="${L - 8}" y="${px(y(v) + 4)}" class="gl" text-anchor="end">${axisMode === "pick" ? `${Math.round(v)}%` : Math.round(v)}</text>`;
  }

  // Bubble size by matches.
  const maxM = Math.max(1, ...pts.map((p) => p.matches));
  const rad = (m) => 6 + Math.sqrt(m / maxM) * 12;

  // Smart non-overlapping labels for top volume + extreme outliers.
  const rankedForLbl = [...pts]
    .sort((a, b) => b.matches - a.matches || Math.abs(b.yVal - yMid) - Math.abs(a.yVal - yMid))
    .slice(0, 12);
  const placed = [];
  const labelSvg = rankedForLbl
    .map((p) => {
      const cx = x(p.wr);
      const cy = y(p.yVal);
      const r = rad(p.matches);
      const textW = Math.max(36, p.weapon_id.length * 6.8 + 6);
      const lx = cx + r + 5 + textW > W - R ? cx - r - 5 : cx + r + 5;
      const anchor = lx < cx ? "end" : "start";
      const box = { x1: anchor === "start" ? lx : lx - textW, x2: anchor === "start" ? lx + textW : lx, y1: cy - 8, y2: cy + 6 };
      if (placed.some((b) => box.x1 < b.x2 && box.x2 > b.x1 && box.y1 < b.y2 && box.y2 > b.y1)) return "";
      placed.push(box);
      return `<text x="${px(lx)}" y="${px(cy + 4)}" text-anchor="${anchor}" class="comm-slbl">${esc(p.weapon_id)}</text>`;
    })
    .join("");

  const xAxisTitle = tr("Win rate");
  const yAxisTitle = axisMode === "pick" ? tr("Pick share (%)") : tr("Unfairness index");

  el.innerHTML = `<svg viewBox="0 0 ${W} ${H}" width="100%" height="${H}" class="comm-svg" role="group" aria-label="${esc(tr("Weapon meta map"))}">
    <rect x="${L}" y="${T}" width="${px(Math.max(0, midX - L))}" height="${px(Math.max(0, midY - T))}" class="q-warn"/>
    <rect x="${px(midX)}" y="${T}" width="${px(Math.max(0, W - R - midX))}" height="${px(Math.max(0, midY - T))}" class="q-hot"/>
    <rect x="${L}" y="${px(midY)}" width="${px(Math.max(0, midX - L))}" height="${px(Math.max(0, H - B - midY))}" class="q-dim"/>
    <rect x="${px(midX)}" y="${px(midY)}" width="${px(Math.max(0, W - R - midX))}" height="${px(Math.max(0, H - B - midY))}" class="q-good"/>
    ${grid}
    <line x1="${px(midX)}" x2="${px(midX)}" y1="${T}" y2="${H - B}" class="comm-mid"/>
    <line x1="${L}" x2="${W - R}" y1="${px(midY)}" y2="${px(midY)}" class="comm-mid"/>
    ${qLabels.map(([lx, ly, an, txt, cls]) => `<text x="${px(lx)}" y="${px(ly)}" text-anchor="${an}" class="comm-qlbl ${cls}">${esc(txt)}</text>`).join("")}
    <g class="comm-ci-layer" hidden><line class="comm-ci-ln"/><line class="comm-ci-l"/><line class="comm-ci-r"/></g>
    <line class="xh" y1="${T}" y2="${H - B}" x1="0" x2="0" visibility="hidden"/>
    <line class="yh" x1="${L}" x2="${W - R}" y1="0" y2="0" visibility="hidden"/>
    ${pts
      .map((p, i) => {
        const cx = x(p.wr);
        const cy = y(p.yVal);
        const r = rad(p.matches);
        const col = commBuildCol(p.build);
        const sel = commPick.highlightWeapon === p.weapon_id;
        return `<circle cx="${px(cx)}" cy="${px(cy)}" r="${px(r)}" fill="${col}" class="comm-pt ${p.dec < FEW ? "few" : ""} ${sel ? "sel" : ""}" data-i="${i}" tabindex="0" role="button" aria-label="${esc(`${p.weapon_id}: ${commPct(p.wr)}, ${Math.round(p.yVal)}`)}"/>`;
      })
      .join("")}
    ${labelSvg}
    <text x="${px(L + iw / 2)}" y="${H - 8}" class="comm-axis-lbl" text-anchor="middle">${esc(xAxisTitle)}</text>
    <text x="15" y="${px(T + ih / 2)}" class="comm-axis-lbl" text-anchor="middle" transform="rotate(-90 15 ${px(T + ih / 2)})">${esc(yAxisTitle)}</text>
  </svg>
  <div class="rtip" hidden></div>`;

  const svg = $("svg", el);
  const tip = $(".rtip", el);
  const xh = $(".xh", svg);
  const yh = $(".yh", svg);
  const ciGrp = $(".comm-ci-layer", svg);
  const ciLn = $(".comm-ci-ln", svg);
  const ciL = $(".comm-ci-l", svg);
  const ciR = $(".comm-ci-r", svg);
  const dots = $$(".comm-pt", svg);

  const showTip = (i) => {
    const p = pts[i];
    const cx = x(p.wr);
    const cy = y(p.yVal);
    dots.forEach((d, idx) => d.classList.toggle("on", idx === i));
    xh.setAttribute("x1", cx);
    xh.setAttribute("x2", cx);
    xh.setAttribute("visibility", "visible");
    yh.setAttribute("y1", cy);
    yh.setAttribute("y2", cy);
    yh.setAttribute("visibility", "visible");
    if (p.wr_lo != null && p.wr_hi != null) {
      const x1 = Math.max(L, x(p.wr_lo));
      const x2 = Math.min(W - R, x(p.wr_hi));
      ciLn.setAttribute("x1", x1);
      ciLn.setAttribute("x2", x2);
      ciLn.setAttribute("y1", cy);
      ciLn.setAttribute("y2", cy);
      ciL.setAttribute("x1", x1);
      ciL.setAttribute("x2", x1);
      ciL.setAttribute("y1", cy - 5);
      ciL.setAttribute("y2", cy + 5);
      ciR.setAttribute("x1", x2);
      ciR.setAttribute("x2", x2);
      ciR.setAttribute("y1", cy - 5);
      ciR.setAttribute("y2", cy + 5);
      ciGrp.removeAttribute("hidden");
    }
    const bLbl = p.build ? tr(BUILD_NAME[p.build] || p.build) : "";
    const ciTxt = p.wr_lo != null && p.wr_hi != null ? ` (${commPct(p.wr_lo)}–${commPct(p.wr_hi)})` : "";
    const feelTxt = p.avg_enemy_feeling != null ? ` · ${tr("Feel")} ${p.avg_enemy_feeling.toFixed(1)}/5` : "";
    tip.innerHTML = `<b>${esc(p.weapon_id)}</b> ${bLbl ? `<span class="comm-dot" style="background:${commBuildCol(p.build)}"></span> <span class="note">${esc(bLbl)}</span>` : ""}
      <br>${esc(tr("Win rate"))}: <b>${commPct(p.wr)}</b><span class="note">${esc(ciTxt)}</span>
      <br>${esc(tr("Unfairness index"))}: <b>${Math.round(p.unfairness_score)}</b>${esc(feelTxt)}
      <br>${esc(tr("Pick share"))}: <b>${Math.round(p.pick_share * 100)}%</b> · ${esc(tr("Elims/match"))}: <b>${p.elims_per_match.toFixed(1)}</b>
      <br><span class="note">${fmt(p.matches)} ${esc(tr(p.matches === 1 ? "match" : "matches"))}</span>`;
    tip.hidden = false;
    const bx = svg.getBoundingClientRect();
    const left = (cx / W) * bx.width;
    const top = (cy / H) * bx.height;
    tip.style.left = `${Math.max(4, left + 16 + tip.offsetWidth > bx.width ? left - tip.offsetWidth - 16 : left + 16)}px`;
    tip.style.top = `${Math.max(4, top - tip.offsetHeight - 8)}px`;
  };

  const hideTip = () => {
    tip.hidden = true;
    xh.setAttribute("visibility", "hidden");
    yh.setAttribute("visibility", "hidden");
    ciGrp.setAttribute("hidden", "");
    dots.forEach((d) => d.classList.remove("on"));
  };

  dots.forEach((d, i) => {
    d.onmouseenter = () => showTip(i);
    d.onmouseleave = hideTip;
    d.onfocus = () => showTip(i);
    d.onblur = hideTip;
    d.onclick = () => {
      const id = pts[i].weapon_id;
      commPick.highlightWeapon = commPick.highlightWeapon === id ? "" : id;
      dots.forEach((x, idx) => x.classList.toggle("sel", pts[idx].weapon_id === commPick.highlightWeapon));
      $$("[data-wrow]").forEach((row) => row.classList.toggle("hl", row.dataset.wrow === commPick.highlightWeapon));
    };
  });
}

function wireMetaPanel(data, axisDefault = "unfair") {
  const mode = commPick.axisSet ? commPick.axis : axisDefault;
  drawMetaScatter(data, mode);
  $$("#cm-axis button").forEach((b) => {
    b.onclick = () => {
      commPick.axis = b.dataset.ax;
      commPick.axisSet = true;
      $$("#cm-axis button").forEach((x) => {
        x.classList.toggle("active", x === b);
        x.setAttribute("aria-checked", String(x === b));
      });
      const head = $(".comm-meta-head .comm-pill");
      if (head) head.hidden = commPick.axis !== "unfair";
      drawMetaScatter(data, commPick.axis);
    };
  });
  let rt = null;
  const onResize = () => {
    clearTimeout(rt);
    rt = setTimeout(() => {
      if ($("#cm-scatter")) drawMetaScatter(data, commPick.axisSet ? commPick.axis : axisDefault);
    }, 150);
  };
  window.addEventListener("resize", onResize);
  nav.onLeave(() => {
    clearTimeout(rt);
    window.removeEventListener("resize", onResize);
  });
}

function commBarRow(label, winRate, avg, kdStr, feelStr, matches, few, wrLo = null, wrHi = null, opts = {}) {
  const ciTitle = wrLo != null && wrHi != null ? `95% CI: ${commPct(wrLo)}–${commPct(wrHi)}` : "";
  const ciMark =
    wrLo != null && wrHi != null
      ? `<em class="comm-ci" style="left:${wrLo * 100}%;width:${Math.max(1, (wrHi - wrLo) * 100)}%" aria-hidden="true"></em>`
      : "";
  const lead = opts.leadHtml || "";
  const barStyle = `width:${winRate == null ? 0 : Math.max(0, Math.min(100, winRate * 100))}%${opts.barColor ? `;background:${opts.barColor}` : ""}`;
  const hl = opts.weaponId && commPick.highlightWeapon === opts.weaponId ? "hl" : "";
  const wAttr = opts.weaponId ? `data-wrow="${esc(opts.weaponId)}"` : "";
  return `<div class="rec ${few ? "few" : ""} ${hl}" ${wAttr} ${ciTitle ? `title="${esc(ciTitle)}"` : ""}>
    <b class="comm-row-lbl" title="${esc(label)}">${lead}<span>${esc(label)}</span></b>
    <span class="rec-bar"><i style="${barStyle}"></i>${ciMark}${avg == null ? "" : `<u style="left:${avg * 100}%"></u>`}</span>
    <b>${winRate == null ? "–" : commPct(winRate)}</b>
    <span>${kdStr}</span>
    <span>${feelStr}</span>
    <span>${fmt(matches)}</span>
  </div>`;
}

function commClassPanel(builds) {
  const order = ["Light", "Medium", "Heavy"];
  const map = new Map((builds || []).map((b) => [b.key, b]));
  const total = Math.max(1, order.reduce((n, k) => n + (map.get(k)?.matches || 0), 0));
  const any = order.some((k) => (map.get(k)?.matches || 0) > 0);
  if (!any) {
    return `<div class="panel comm-class-panel"><h2>${esc(tr("Class meta"))}</h2><p class="empty">${esc(tr("No data in this view yet."))}</p></div>`;
  }
  const stack = `<div class="comm-stack">${order
    .map((k) => {
      const m = map.get(k)?.matches || 0;
      const pctW = (m / total) * 100;
      return pctW > 0 ? `<i style="width:${pctW.toFixed(1)}%;background:${BUILD_COLOR[k]}" title="${esc(tr(k))}: ${Math.round(pctW)}%"></i>` : "";
    })
    .join("")}</div>`;
  const rows = order
    .map((k) => {
      const b = map.get(k);
      const m = b?.matches || 0;
      const dec = b ? commDecidedOf(b) : 0;
      const wr = dec ? commPct(b.wins / dec) : "–";
      const kd = m ? commKd(b.elims, b.deaths) : "–";
      const sh = Math.round((m / total) * 100);
      return `<div class="comm-cls-row">
        <span class="comm-cls-name"><i class="comm-dot" style="background:${BUILD_COLOR[k]}"></i><b>${esc(tr(k))}</b></span>
        <span>${sh}%</span>
        <b>${wr}</b>
        <span class="sub">${kd} K/D</span>
      </div>`;
    })
    .join("");
  return `<div class="panel comm-class-panel">
    <div class="comm-head-row"><h2>${esc(tr("Class meta"))}</h2><a class="btn small ghost" href="#/community/comps">${ico("arrow-right")}</a></div>
    ${stack}
    <div class="comm-cls-list">${rows}</div>
  </div>`;
}

function commFeelHistogram(r) {
  const counts = r.feeling_counts || [0, 0, 0, 0, 0];
  const rated = r.rated_matches || 0;
  const maxC = Math.max(1, ...counts);
  return `<div class="panel comm-hist-panel">
    <div class="comm-head-row">
      <h2>${esc(tr("Match feel"))}</h2>
      <span class="sub">${esc(tr("{n} rated", { n: fmt(rated) }))}</span>
    </div>
    ${
      rated
        ? `<div class="comm-hist">${COMM_FEEL_LABELS.map(([n, lbl]) => {
            const c = counts[n - 1] || 0;
            const hPct = Math.max(4, Math.round((c / maxC) * 100));
            return `<div class="comm-hbar" title="${n} · ${esc(tr(lbl))}: ${fmt(c)} (${commPct(c / rated)})">
              <small>${c ? commPct(c / rated) : ""}</small>
              <span class="comm-htrack"><i style="height:${c ? hPct : 0}%;background:${FEEL_COLOR[n]}"></i></span>
              <b>${n}</b>
              <span class="comm-hlbl">${esc(tr(lbl))}</span>
            </div>`;
          }).join("")}</div>`
        : `<p class="empty">${esc(tr("Rate matches in their report to see how they feel."))}</p>`
    }
  </div>`;
}

function commOverviewHtml(data, settings) {
  const r = data.rollup;
  const total = r.total_matches || 0;
  const decided = r.total_decided != null ? r.total_decided : total;
  const wins = r.total_wins != null ? r.total_wins : 0;
  const elims = r.total_elims || 0;
  const deaths = r.total_deaths || 0;
  const rated = r.rated_matches || 0;
  const avg = decided ? wins / decided : null;

  const headline =
    avg != null && decided >= FEW
      ? tr("Community win rate is {pct}", { pct: commPct(avg) })
      : tr("Community overview");

  const tiles = [
    [tr("Win rate"), avg == null ? "–" : commPct(avg), decided ? tr("{w} of {d} finished", { w: fmt(wins), d: fmt(decided) }) : "–"],
    [tr("K/D"), total ? commKd(elims, deaths) : "–", `${fmt(elims)} / ${fmt(deaths)}`],
    [tr("Elims a match"), total ? (elims / total).toFixed(1) : "–", plural(total, "match", "matches")],
    [tr("Match feel"), r.avg_feeling != null ? `${r.avg_feeling.toFixed(1)} / 5` : "–", tr("{n} rated", { n: fmt(rated) })],
  ]
    .map(([lbl, val, sub]) => `<div class="stile"><span>${esc(lbl)}</span><b>${esc(val)}</b><small>${esc(sub)}</small></div>`)
    .join("");

  const strip = `<div class="comm-strip">
    <div class="comm-strip-text">
      <b>${esc(tr("Share anonymized match summaries"))}</b>
      <small>${esc(data.endpoint_ready ? tr("Uploading is live at clips.vshub.io (opt-in only).") : tr("Local preview of your anonymized public matches — uploading is not live yet (Schema v2)."))}</small>
    </div>
    <div class="comm-strip-acts">
      <button class="btn small" id="comm-preview-btn">${ico("eye")}${esc(tr("Inspect JSON"))}</button>
      <a class="btn small" href="#/community/data">${ico("download")}${esc(tr("Sharing & data"))}</a>
      <label class="switch"><input type="checkbox" class="comm-opt-sync" id="comm-opt-in" ${settings?.share_data ? "checked" : ""} aria-label="${esc(tr("Share anonymized match summaries"))}" /></label>
    </div>
  </div>`;

  const scopeBadge =
    data.live && data.live_ready
      ? tr("Live community")
      : data.active_scope === "self"
        ? tr("My matches")
        : tr("My lobbies");

  return `${commBaselineBanner(data, settings)}
    <div class="comm-title-row"><div class="comm-title-grp"><h1>${esc(headline)}</h1><span class="comm-pill">${esc(scopeBadge)} · ${esc(plural(total, "match", "matches"))}</span></div></div>
    <div class="stiles">${tiles}</div>
    ${commMetaPanel(data, "unfair")}
    <div class="comm-grid-eq">${commClassPanel(r.builds)}${commFeelHistogram(r)}</div>
    ${strip}`;
}

function commRecordPanel(cut, rows, avg, metaMap = null, limit = 30, impactMap = null) {
  const meta = COMM_META[cut];
  const sorted = commSortRows(rows).slice(0, limit);
  if (!sorted.length) {
    return `<div class="empty">${esc(tr("No data in this view yet."))}</div>`;
  }
  return `<div class="panel recs comm-recs">
    <div class="rec rec-h">
      <span>${esc(tr(meta.col))}</span>
      <span>${esc(tr("Win rate"))}</span>
      <span></span>
      <span>${esc(tr("K/D"))}</span>
      <span>${esc(tr("Feel"))}</span>
      <span>${esc(tr("Matches"))}</span>
    </div>
    ${sorted
      .map((x) => {
        const dec = commDecidedOf(x);
        const wr = dec ? x.wins / dec : null;
        let leadHtml = "";
        let barColor = "";
        let weaponId = "";
        if (cut === "maps") {
          const look = mapLook(x.key);
          leadHtml = look?.img
            ? `<span class="comm-map-thumb" style="${mapVars(look)}"></span>`
            : `<span class="comm-map-thumb plain" style="${mapVars(look)}"></span>`;
        } else if (cut === "rank" && RANK_ICON[x.key]) {
          leadHtml = `<img class="comm-rank-ico" src="${RANK_ICON[x.key]}" alt="" />`;
        } else if (cut === "weapons") {
          const wm = metaMap?.get(x.key);
          if (wm?.build) {
            barColor = commBuildCol(wm.build);
            leadHtml = `<i class="comm-dot" style="background:${barColor}"></i>`;
          }
          const pk = impactMap?.get(x.key);
          if (pk) leadHtml += commPatchBadge(pk);
          weaponId = x.key;
        } else if (cut === "builds") {
          barColor = commBuildCol(x.key);
          leadHtml = `<i class="comm-dot" style="background:${barColor}"></i>`;
        }
        return commBarRow(commLabelOf(cut, x.key), wr, avg, commKd(x.elims, x.deaths), commFeel(x.feeling_sum, x.feeling_n), x.matches, dec < FEW, x.wr_lo, x.wr_hi, { leadHtml, barColor, weaponId });
      })
      .join("")}
  </div>`;
}

function commBuildsCardsHtml(data) {
  const r = data.rollup;
  const order = ["Light", "Medium", "Heavy"];
  const map = new Map((r.builds || []).map((b) => [b.key, b]));
  const total = Math.max(1, order.reduce((n, k) => n + (map.get(k)?.matches || 0), 0));
  const cards = order
    .map((k) => {
      const b = map.get(k);
      const m = b?.matches || 0;
      const dec = b ? commDecidedOf(b) : 0;
      const wr = dec ? commPct(b.wins / dec) : "–";
      const kd = m ? commKd(b.elims, b.deaths) : "–";
      const fl = b?.feeling_n ? `${(b.feeling_sum / b.feeling_n).toFixed(1)}` : "–";
      const share = Math.round((m / total) * 100);
      return `<article class="panel comm-bcard" style="--bcol:${BUILD_COLOR[k]}">
        <div class="comm-bcard-top">
          <b>${esc(tr(k))}</b>
          <span>${share}% ${esc(tr("Pick share").toLowerCase())}</span>
        </div>
        <div class="comm-bcard-bar"><i style="width:${share}%;background:${BUILD_COLOR[k]}"></i></div>
        <div class="comm-bcard-stats">
          <div><small>${esc(tr("Win rate"))}</small><b>${wr}</b></div>
          <div><small>${esc(tr("K/D"))}</small><b>${kd}</b></div>
          <div><small>${esc(tr("Feel"))}</small><b>${fl}</b></div>
          <div><small>${esc(tr("Matches"))}</small><b>${fmt(m)}</b></div>
        </div>
      </article>`;
    })
    .join("");
  return `<div class="comm-bcards">${cards}</div>`;
}

function commCompsHtml(data) {
  const r = data.rollup;
  const comps3 = (r.team_comps || []).filter((c) => c.team_size === 3);
  const comps5 = (r.team_comps || []).filter((c) => c.team_size > 3);
  const matchups = r.comp_matchups || [];
  const allSyns = r.loadout_synergies || [];

  const renderCompTable = (list, title) => {
    if (!list.length) return `<section class="panel comm-vis-card"><h2>${esc(title)}</h2><p class="empty">${esc(tr("No team compositions yet."))}</p></section>`;
    const totalR = Math.max(1, list.reduce((n, c) => n + c.rounds, 0));
    return `<section class="panel comm-vis-card">
      <div class="comm-head-row"><h2>${esc(title)}</h2><span class="comm-pill">${esc(plural(list.length, "comp", "comps"))}</span></div>
      <div class="recs comm-recs">
        <div class="rec comm-comp-row rec-h">
          <span>${esc(tr("Composition"))}</span>
          <span>${esc(tr("Win rate"))}</span>
          <span>${esc(tr("Pick share"))}</span>
          <span>${esc(tr("Avg cash"))}</span>
          <span>${esc(tr("Wipes"))}</span>
          <span>${esc(tr("Rounds"))}</span>
        </div>
        ${list.slice(0, 12).map((c) => {
          const wr = c.decided ? c.wins / c.decided : null;
          const pct = Math.round((c.rounds / totalR) * 100);
          return `<div class="rec comm-comp-row${c.decided < FEW ? " few" : ""}">
            <span class="comm-comp-cell">${commCompBadges(c.comp)}<b>${esc(c.comp)}</b></span>
            <span class="comm-comp-wr"><span class="rec-bar"><i style="width:${wr != null ? Math.round(wr * 100) : 0}%"></i></span><b>${wr != null ? commPct(wr) : "–"}</b></span>
            <span>${pct}%</span>
            <span>${c.avg_cash != null ? `$${fmt(Math.round(c.avg_cash))}` : "–"}</span>
            <span>${c.avg_wipes.toFixed(1)}</span>
            <span>${fmt(c.rounds)}</span>
          </div>`;
        }).join("")}
      </div>
    </section>`;
  };

  const anchors = [...new Set(allSyns.map((s) => s.anchor))].sort();
  const synFiltered = allSyns.filter((s) => {
    if (commPick.synBuild && s.build !== commPick.synBuild) return false;
    if (commPick.synAnchor && s.anchor !== commPick.synAnchor) return false;
    return true;
  });

  const renderSynGroup = (kind, title) => {
    const items = synFiltered.filter((s) => s.partner_kind === kind).slice(0, 10);
    return `<div class="panel comm-vis-card">
      <div class="comm-head-row"><h3>${esc(title)}</h3><span class="sub">${fmt(items.length)}</span></div>
      ${items.length ? `<div class="comm-syn-list">${items.map((s) => {
        const wr = s.decided ? s.wins / s.decided : null;
        const lift = s.wr_lift != null ? Math.round(s.wr_lift * 100) : null;
        const liftHtml = lift != null ? `<em class="${lift > 0 ? "comm-lift-pos" : lift < 0 ? "comm-lift-neg" : ""}">${lift > 0 ? "+" : ""}${lift}%</em>` : "";
        return `<div class="comm-syn-row">
          <span class="comm-syn-pair"><i class="comm-dot" style="background:${commBuildCol(s.build)}"></i><b>${esc(s.anchor)}</b><span class="sub">+</span><span>${esc(s.partner)}</span></span>
          <span class="comm-syn-stats"><b>${wr != null ? commPct(wr) : "–"}</b>${liftHtml}<small>${fmt(s.matches)}</small></span>
        </div>`;
      }).join("")}</div>` : `<p class="empty">${esc(tr("More loadout & killfeed data needed."))}</p>`}
    </div>`;
  };

  const matchupHtml = matchups.length
    ? `<section class="panel comm-vis-card">
        <div class="comm-head-row"><h2>${esc(tr("Comp vs. Comp matchups"))}</h2><span class="sub">${esc(tr("Higher round placement win %"))}</span></div>
        <div class="comm-vs-grid">${matchups.slice(0, 12).map((m) => `
          <div class="comm-vs-card">
            <div class="comm-vs-pair">${commCompBadges(m.comp)}<span class="sub">vs</span>${commCompBadges(m.vs_comp)}</div>
            <div class="comm-vs-bar"><i style="width:${Math.round(m.wr * 100)}%;background:${m.wr >= 0.5 ? "#22FF98" : "#FF5722"}"></i></div>
            <div class="comm-vs-meta"><b>${commPct(m.wr)}</b><span>${fmt(m.wins)}/${fmt(m.matches)}</span></div>
          </div>`).join("")}
        </div>
      </section>`
    : "";

  return `<div class="comm-title-row"><div class="comm-title-grp"><h1>${esc(tr("Comps & loadouts"))}</h1><span class="comm-pill">${esc(plural(r.total_matches || 0, "match", "matches"))}</span></div></div>
    ${commBuildsCardsHtml(data)}
    ${renderCompTable(comps3, tr("3-player compositions (Cashout / Ranked)"))}
    ${comps5.length ? renderCompTable(comps5, tr("5v5 compositions (Power Shift / TDM)")) : ""}
    ${matchupHtml}
    ${commMatchupHeatmap(r.matchups)}
    <section class="panel comm-vis-card">
      <div class="comm-head-row">
        <div>
          <h2>${esc(tr("Utility & loadout synergy"))}</h2>
          <small class="sub">${esc(tr("Weapon + specialization, gadget, and teammate pairings with win-rate lift (EN / PT-BR / ES loadout OCR + killfeed)."))}</small>
        </div>
        <div class="comm-head-acts">
          <select id="cl-anchor" aria-label="${esc(tr("Weapon"))}"><option value="">${esc(tr("Every weapon"))}</option>${anchors.map((a) => `<option value="${esc(a)}" ${a === commPick.synAnchor ? "selected" : ""}>${esc(a)}</option>`).join("")}</select>
          ${commBuildSeg("cl-build", commPick.synBuild)}
        </div>
      </div>
      <div class="comm-synergy-grid">
        ${renderSynGroup("specialization", tr("With specialization"))}
        ${renderSynGroup("gadget", tr("With gadget"))}
        ${renderSynGroup("teammate_weapon", tr("With teammate weapon"))}
      </div>
    </section>`;
}

function wireLoadouts() {
  if ($("#cl-anchor")) {
    $("#cl-anchor").onchange = (e) => {
      commPick.synAnchor = e.target.value;
      renderCommunity("comps");
    };
  }
  $$("#cl-build button").forEach((b) => {
    b.onclick = () => {
      commPick.synBuild = b.dataset.b;
      renderCommunity("comps");
    };
  });
}

function commPatchesHtml(archive, data) {
  const patches = archive?.patches || [];
  const allChanges = archive?.changes || [];
  const seasons = archive?.seasons || [];
  const impactByKey = new Map((data.rollup.patch_impacts || []).map((x) => [`${x.patch_version}|${x.entity_name}`, x]));

  const changesByPatch = new Map();
  const q = commPick.patchQuery.trim().toLowerCase();
  for (const c of allChanges) {
    if (commPick.patchSeason && c.season !== commPick.patchSeason) continue;
    if (commPick.patchBuild && c.build !== commPick.patchBuild) continue;
    if (commPick.patchType && c.entity_type !== commPick.patchType) continue;
    if (commPick.patchKind && c.change_kind !== commPick.patchKind) continue;
    if (q && !`${c.entity_name} ${c.summary} ${c.dev_note || ""}`.toLowerCase().includes(q)) continue;
    if (!changesByPatch.has(c.patch_version)) changesByPatch.set(c.patch_version, []);
    changesByPatch.get(c.patch_version).push(c);
  }

  const shownPatches = patches.filter((p) => {
    if (commPick.patchSeason && p.season !== commPick.patchSeason) return false;
    const hasFilter = commPick.patchBuild || commPick.patchType || commPick.patchKind || q;
    const ch = changesByPatch.get(p.version) || [];
    return hasFilter ? ch.length > 0 : ch.length > 0 || p.is_major;
  }).slice(0, 60);

  const cards = shownPatches.length
    ? shownPatches.map((p) => {
        const ch = changesByPatch.get(p.version) || [];
        return `<article class="panel comm-patch-card">
          <div class="comm-patch-head">
            <div class="comm-patch-title">
              <span class="comm-pill">S${p.season}</span>
              <b>v${esc(p.version)}</b>
              <span class="sub">${esc(p.title)} · ${esc(String(p.released_at || "").slice(0, 10))}</span>
            </div>
            <div class="comm-patch-acts">
              <button class="btn small" data-patch-go="${esc(p.version)}">${ico("chart-column")}${esc(tr("Filter stats"))}</button>
              ${p.url ? `<a class="btn small ghost" href="${esc(p.url)}" target="_blank" rel="noopener">${ico("external-link")}${esc(tr("Official notes"))}</a>` : ""}
            </div>
          </div>
          ${ch.length ? `<div class="comm-patch-items">${ch.map((c) => {
            const imp = impactByKey.get(`${p.version}|${c.entity_name}`);
            const impHtml = imp && (imp.pre_matches > 0 || imp.post_matches > 0)
              ? `<span class="comm-imp">${esc(tr("Before"))}: ${imp.pre_wr != null ? commPct(imp.pre_wr) : "–"} (${imp.pre_matches}) → ${esc(tr("After"))}: ${imp.post_wr != null ? commPct(imp.post_wr) : "–"} (${imp.post_matches})</span>`
              : "";
            return `<div class="comm-patch-item">
              <div class="comm-patch-item-h">
                ${commPatchBadge(c.change_kind)}
                ${c.build ? `<i class="comm-dot" style="background:${commBuildCol(c.build)}"></i>` : ""}
                <b>${esc(c.entity_name)}</b>
                <span class="sub">${esc(tr(c.entity_type))}</span>
                ${impHtml}
              </div>
              <p>${esc(c.summary)}</p>
              ${c.dev_note ? `<small class="comm-devnote">${esc(tr("Dev note"))}: ${esc(c.dev_note)}</small>` : ""}
            </div>`;
          }).join("")}</div>` : `<p class="sub">${esc(tr("Season / version milestone (no weapon or gadget balance bullets parsed)."))}</p>`}
        </article>`;
      }).join("")
    : `<div class="empty">${esc(tr("No patch notes match these filters."))}</div>`;

  return `<div class="comm-title-row">
      <div class="comm-title-grp">
        <h1>${esc(tr("Patch notes history"))}</h1>
        <span class="comm-pill">${esc(tr("{p} patches · {c} changes", { p: fmt(patches.length), c: fmt(allChanges.length) }))}</span>
      </div>
    </div>
    <p class="sub comm-note">${esc(tr("Match data begins in Season 12; earlier seasons (S1–S11) are included for full balance context."))}</p>
    <div class="comm-patch-list">${cards}</div>`;
}

function wirePatches() {
  if ($("#cp-season")) $("#cp-season").onchange = (e) => { commPick.patchSeason = Number(e.target.value) || 0; renderCommunity("patches"); };
  $$("#cp-build button").forEach((b) => { b.onclick = () => { commPick.patchBuild = b.dataset.b; renderCommunity("patches"); }; });
  if ($("#cp-type")) $("#cp-type").onchange = (e) => { commPick.patchType = e.target.value; renderCommunity("patches"); };
  if ($("#cp-kind")) $("#cp-kind").onchange = (e) => { commPick.patchKind = e.target.value; renderCommunity("patches"); };
  if ($("#cp-reset")) {
    $("#cp-reset").onclick = () => {
      commPick.patchSeason = 0;
      commPick.patchBuild = "";
      commPick.patchType = "";
      commPick.patchKind = "";
      commPick.patchQuery = "";
      renderCommunity("patches");
    };
  }
  if ($("#cp-q")) {
    let t = null;
    $("#cp-q").oninput = (e) => {
      commPick.patchQuery = e.target.value;
      clearTimeout(t);
      t = setTimeout(() => {
        const el = $("#cp-q");
        commKeepPatchSearch = el && document.activeElement === el ? { start: el.selectionStart, end: el.selectionEnd } : null;
        renderCommunity("patches");
      }, 180);
    };
  }
  $$("[data-patch-go]").forEach((b) => {
    b.onclick = () => {
      commPick.timeMode = "patch";
      commPick.patch = b.dataset.patchGo;
      commPick.season = Number(commPick.patch.split(".")[0]) || 0;
      commPick.days = 0;
      location.hash = "#/community";
    };
  });
}

function commWeaponsHtml(data) {
  const r = data.rollup;
  const meta = COMM_META.weapons;
  const rows = r.weapons || [];
  const decided = r.total_decided != null ? r.total_decided : r.total_matches;
  const avg = decided ? (r.total_wins || 0) / decided : null;
  const sorted = commSortRows(rows);
  const leader = sorted[0];
  const headline = leader ? meta.best(commLabelOf("weapons", leader.key)) : tr(meta.none);
  const metaMap = new Map((r.weapon_meta || []).map((w) => [w.weapon_id, w]));
  const impactMap = new Map((r.patch_impacts || []).map((p) => [p.entity_name, p.change_kind]));
  return `<div class="comm-title-row"><div class="comm-title-grp"><h1>${esc(headline)}</h1><span class="comm-pill">${esc(plural(r.total_matches || 0, "match", "matches"))}</span></div></div>
    ${commMetaPanel(data, "pick")}
    ${commRecordPanel("weapons", rows, avg, metaMap, 30, impactMap)}
    <div class="comm-ana-grid">
      ${commDumbbellPanel(r.specialist_vs_flex)}
      ${commOpportunityPanel(r.opportunity_cost)}
    </div>`;
}

function commArenaHtml(data) {
  const r = data.rollup;
  const tab = COMM_ARENA_TABS.some(([k]) => k === commPick.arenaTab) ? commPick.arenaTab : "maps";
  const meta = COMM_META[tab];
  const rows = tab === "rank" ? r.ranks || [] : r[tab] || [];
  const decided = r.total_decided != null ? r.total_decided : r.total_matches;
  const avg = decided ? (r.total_wins || 0) / decided : null;
  const sorted = commSortRows(rows);
  const leader = sorted.find((x) => {
    const d = commDecidedOf(x);
    return d >= FEW && avg != null && x.wins / d > avg;
  });
  const headline = leader ? meta.best(commLabelOf(tab, leader.key)) : tr(meta.none);
  const subSeg = `<div class="seg small" id="cm-arena" role="radiogroup" aria-label="${esc(tr("Maps & modes"))}">${COMM_ARENA_TABS.map(
    ([k, lbl, ic]) =>
      `<button type="button" role="radio" data-a="${k}" aria-checked="${k === tab}" class="${k === tab ? "active" : ""}">${ico(ic)}${esc(tr(lbl))}</button>`
  ).join("")}</div>`;
  return `<div class="comm-title-row">
      <div class="comm-title-grp"><h1>${esc(headline)}</h1><span class="comm-pill">${esc(plural(r.total_matches || 0, "match", "matches"))}</span></div>
      ${subSeg}
    </div>
    ${commRecordPanel(tab, rows, avg)}`;
}

function wireArenaTabs() {
  $$("#cm-arena button").forEach((b) => {
    b.onclick = () => {
      commPick.arenaTab = b.dataset.a;
      renderCommunity("maps");
    };
  });
}

function commCutHtml(cut, data, archive = null) {
  if (cut === "weapons") return commWeaponsHtml(data);
  if (cut === "comps") return commCompsHtml(data);
  if (cut === "maps") return commArenaHtml(data);
  if (cut === "patches") return commPatchesHtml(archive, data);
  return commOverviewHtml(data, state.settings);
}

function commDumbbellPanel(spec) {
  const rows = (spec || []).filter((x) => x.specialist_matches > 0 || x.flex_matches > 0).slice(0, 10);
  if (!rows.length) {
    return `<div class="panel comm-vis-card"><h2>${esc(tr("Specialist vs. Flex"))}</h2><p class="empty">${esc(tr("No data in this view yet."))}</p></div>`;
  }
  const svgRows = rows
    .map((x) => {
      const sWr = x.specialist_matches ? x.specialist_wins / x.specialist_matches : null;
      const fWr = x.flex_matches ? x.flex_wins / x.flex_matches : null;
      const sPct = sWr != null ? (sWr * 100).toFixed(1) : null;
      const fPct = fWr != null ? (fWr * 100).toFixed(1) : null;
      const span =
        sPct != null && fPct != null
          ? `<i class="comm-db-ln ${sWr >= fWr ? "up" : "down"}" style="left:${Math.min(sPct, fPct)}%;width:${Math.max(1, Math.abs(sPct - fPct))}%"></i>`
          : "";
      const tip = `${x.weapon_id}: ${tr("Mains (>=60%)")} ${sWr != null ? commPct(sWr) : "–"} (${x.specialist_matches}) · ${tr("Flex (<20%)")} ${fWr != null ? commPct(fWr) : "–"} (${x.flex_matches})`;
      return `<div class="comm-db-row" title="${esc(tip)}">
        <b title="${esc(x.weapon_id)}">${esc(x.weapon_id)}</b>
        <span class="comm-db-track">
          <u style="left:50%"></u>
          ${span}
          ${fPct != null ? `<em class="comm-db-flex" style="left:${fPct}%"></em>` : ""}
          ${sPct != null ? `<em class="comm-db-main" style="left:${sPct}%"></em>` : ""}
        </span>
        <span class="comm-db-val">${sWr != null ? commPct(sWr) : "–"}</span>
      </div>`;
    })
    .join("");
  return `<div class="panel comm-vis-card">
    <div class="comm-head-row">
      <h2>${esc(tr("Specialist vs. Flex"))}</h2>
      <div class="comm-legend">
        <span><i class="comm-dot main"></i>${esc(tr("Mains"))}</span>
        <span><i class="comm-dot flex"></i>${esc(tr("Flex"))}</span>
      </div>
    </div>
    <div class="comm-db">${svgRows}</div>
  </div>`;
}

function commOpportunityPanel(opp) {
  const rows = (opp || []).slice(0, 10);
  if (!rows.length) {
    return `<div class="panel comm-vis-card"><h2>${esc(tr("Teammate cost"))}</h2><p class="empty">${esc(tr("No data in this view yet."))}</p></div>`;
  }
  const avgD = rows.reduce((n, r) => n + r.avg_mate_deaths, 0) / rows.length;
  const maxD = Math.max(avgD * 1.4, ...rows.map((r) => r.avg_mate_deaths), 1);
  return `<div class="panel comm-vis-card">
    <div class="comm-head-row">
      <h2>${esc(tr("Teammate cost"))}</h2>
      <span class="comm-pill">${esc(tr("Avg {n} deaths", { n: avgD.toFixed(1) }))}</span>
    </div>
    <div class="comm-opp">${rows
      .map((x) => {
        const pctW = Math.min(100, (x.avg_mate_deaths / maxD) * 100);
        const bad = x.avg_mate_deaths > avgD * 1.05;
        return `<div class="comm-opp-row" title="${esc(`${x.weapon_id}: ${x.avg_mate_deaths.toFixed(1)} ${tr("Mate deaths")} · ${x.avg_team_wipes.toFixed(1)} ${tr("Team wipes")}`)}">
          <b title="${esc(x.weapon_id)}">${esc(x.weapon_id)}</b>
          <span class="rec-bar"><i style="width:${pctW.toFixed(1)}%;background:${bad ? "#FF5722" : "#22FF98"}"></i><u style="left:${((avgD / maxD) * 100).toFixed(1)}%"></u></span>
          <span>${x.avg_mate_deaths.toFixed(1)}</span>
        </div>`;
      })
      .join("")}</div>
  </div>`;
}

function commMatchupHeatmap(matchups) {
  const list = matchups || [];
  const builds = ["L", "M", "H"];
  const cells = new Map();
  let maxK = 1;
  for (const m of list) {
    if (!builds.includes(m.killer_build) || !builds.includes(m.victim_build)) continue;
    const k = `${m.killer_build}:${m.victim_build}`;
    const cur = cells.get(k) || { kills: 0, hs: 0, rev: 0 };
    cur.kills += m.kills;
    cur.hs += m.headshot_kills;
    cur.rev += m.quick_revived;
    cells.set(k, cur);
    if (cur.kills > maxK) maxK = cur.kills;
  }
  const topWeapons = list.slice(0, 6);
  return `<div class="panel comm-vis-card comm-hm-card">
    <div class="comm-head-row">
      <h2>${esc(tr("Build matchups"))}</h2>
      <span class="sub">${esc(tr("Attacker → Victim"))}</span>
    </div>
    <div class="comm-hm">
      <span></span>
      ${builds.map((b) => `<b class="comm-hm-h" style="color:${BUILD_COLOR[b]}">${esc(tr(BUILD_NAME[b]))}</b>`).join("")}
      ${builds
        .map(
          (kb) =>
            `<b class="comm-hm-h" style="color:${BUILD_COLOR[kb]}">${esc(tr(BUILD_NAME[kb]))}</b>` +
            builds
              .map((vb) => {
                const c = cells.get(`${kb}:${vb}`) || { kills: 0, hs: 0, rev: 0 };
                const alpha = c.kills ? 0.14 + (c.kills / maxK) * 0.62 : 0.04;
                const hsPct = c.kills ? `${Math.round((c.hs / c.kills) * 100)}% HS` : "";
                return `<div class="comm-hm-cell" style="background:rgba(56,34,255,${alpha.toFixed(2)})" title="${esc(`${BUILD_NAME[kb]} → ${BUILD_NAME[vb]}: ${c.kills} ${tr("Kills")}${hsPct ? ` · ${hsPct}` : ""}`)}">
                  <b>${fmt(c.kills)}</b>
                  <small>${hsPct || "–"}</small>
                </div>`;
              })
              .join("")
        )
        .join("")}
    </div>
    ${
      topWeapons.length
        ? `<div class="comm-hm-tags">${topWeapons
            .map((w) => `<span class="comm-tag"><i class="comm-dot" style="background:${commBuildCol(w.killer_build)}"></i>${esc(w.weapon_id)} <b>${fmt(w.kills)}</b></span>`)
            .join("")}</div>`
        : ""
    }
  </div>`;
}

function commDataHtml(data, settings) {
  const sources = data.rollup.sources || [];
  return `<h1>${esc(tr("Sharing & data"))}</h1>
    <p class="sub lead">${esc(tr("Control whether anonymized summaries can be shared and export your own open dataset anytime."))}</p>
    <div class="slist">
      <div class="srow">
        <span class="k">${esc(tr("Share anonymized match summaries"))}
          <small>${esc(tr("No player names, Embark IDs, teammates, opponents, or video paths are ever included. Private matches and live games are excluded. You can turn this off at any time."))}</small>
          ${data.endpoint_ready ? `<small>${esc(tr("Your opt-in matches are sent securely to clips.vshub.io with zero personal data."))}</small>` : `<small>${esc(tr("Uploading is not live yet in this build, so nothing leaves your PC today."))}</small>`}
        </span>
        <div class="c">
          <label class="switch"><input type="checkbox" id="comm-opt-in" ${settings?.share_data ? "checked" : ""} aria-label="${esc(tr("Share anonymized match summaries"))}" /></label>
        </div>
      </div>
      <div class="srow">
        <span class="k">${esc(tr("Anonymous cohort ID"))}
          <small>${esc(tr("Optional random ID used only for within-player comparisons. Reset it anytime to unlink future matches."))}</small>
        </span>
        <div class="c">
          <button class="btn" id="comm-reset-cohort">${ico("refresh-cw")}${esc(tr("Reset cohort ID"))}</button>
        </div>
      </div>
      <div class="srow">
        <span class="k">${esc(tr("Preview of anonymized payload"))}
          <small>${esc(tr("Inspect the exact JSON fields generated for one match before anything is ever sent."))}</small>
        </span>
        <div class="c">
          <button class="btn" id="comm-preview-btn">${ico("eye")}${esc(tr("Inspect JSON"))}</button>
        </div>
      </div>
      <div class="srow">
        <span class="k">${esc(tr("Open data downloads"))}
          <small>${esc(tr("Export your anonymized match dataset ({n} matches) as open JSON or CSV.", { n: fmt(data.count) }))}</small>
        </span>
        <div class="c comm-data-acts">
          <button class="btn" id="comm-dl-json">${ico("download")}${esc(tr("Download JSON"))}</button>
          <button class="btn" id="comm-dl-csv">${ico("download")}${esc(tr("Download CSV"))}</button>
        </div>
      </div>
    </div>
    ${sources.length ? `<p class="note comm-note">${esc(tr("Sources"))}: ${sources.map((s) => `${esc(s.display_name)} (${fmt(s.matches)}, ${esc(s.license || "open")})`).join(" · ")}</p>` : ""}
    <p class="note comm-note">${esc(tr("External sources will appear here side by side with clear attribution and permission once community sharing opens."))}</p>`;
}

function normalizeCommCut(rawCut) {
  if (rawCut === "builds" || rawCut === "loadouts") return "comps";
  if (rawCut === "modes") {
    commPick.arenaTab = "modes";
    return "maps";
  }
  if (rawCut === "rank") {
    commPick.arenaTab = "rank";
    return "maps";
  }
  if (rawCut === "analysis") return "weapons";
  if (rawCut === "maps") {
    if (!COMM_ARENA_TABS.some(([k]) => k === commPick.arenaTab)) commPick.arenaTab = "maps";
    return "maps";
  }
  if (rawCut === "data") return "data";
  return COMM_CUTS.some(([k]) => k === rawCut) ? rawCut : "";
}

async function renderCommunity(rawCut = "") {
  const gen = nav.gen;
  const cut = normalizeCommCut(rawCut);
  setPage(`<div class="page wide comm-wide" id="comm-page">${commCuts(cut)}<div id="comm-body"><p class="sub">${esc(tr("Loading…"))}</p></div>
    <dialog id="comm-dlg" class="clip-now comm-dlg" aria-label="${esc(tr("Preview of anonymized payload"))}">
      <div class="comm-dlg-in">
        <h2>${esc(tr("Preview of anonymized payload"))}</h2>
        <pre id="comm-json"></pre>
        <div class="row"><button class="btn primary" id="comm-dlg-close">${esc(tr("Close"))}</button></div>
      </div>
    </dialog>
  </div>`);

  const filter =
    cut === "data"
      ? null
      : {
          days: commPick.days || null,
          season: commPick.season || null,
          patch: commPick.patch || null,
          mode: commPick.mode || null,
          build: commPick.build || null,
          rank_tier: commPick.rank || null,
          scope: commPick.scope || "lobbies",
        };

  let settings = state.settings;
  let data = null;
  let patchArchive = commPatchesCache;
  try {
    const reqs = [
      invoke("get_settings"),
      invoke("community_preview", filter ? { filter } : {}),
    ];
    if (cut === "patches" && !patchArchive) reqs.push(invoke("community_patches"));
    const res = await Promise.all(reqs);
    [settings, data] = res;
    if (res[2]) patchArchive = commPatchesCache = res[2];
    if (!nav.isCurrent(gen)) return;
    state.settings = state.settingsCache = settings;
  } catch (e) {
    if (!nav.isCurrent(gen)) return;
    const msg = e?.message || String(e);
    toast(esc(msg));
    const body = $("#comm-body");
    if (body) {
      body.innerHTML = `<div class="empty"><p>${esc(msg)}</p><button class="btn small" id="comm-retry">${ico("refresh-cw")}${esc(tr("Try again"))}</button></div>`;
      if ($("#comm-retry")) $("#comm-retry").onclick = () => renderCommunity(cut);
    }
    return;
  }
  if (!nav.isCurrent(gen) || !$("#comm-page")) return;

  const emptyRollup = {
    total_matches: 0,
    total_wins: 0,
    total_decided: 0,
    total_elims: 0,
    total_deaths: 0,
    total_assists: 0,
    total_revives: 0,
    rated_matches: 0,
    avg_feeling: null,
    feeling_counts: [0, 0, 0, 0, 0],
    maps: [],
    modes: [],
    builds: [],
    weapons: [],
    ranks: [],
    specialist_vs_flex: [],
    opportunity_cost: [],
    matchups: [],
    social_carrying_capacity: [],
    weapon_meta: [],
    sources: [],
  };
  data = {
    ...data,
    available_modes: data.available_modes || [],
    available_ranks: data.available_ranks || [],
    rollup: { ...emptyRollup, ...(data.rollup || {}) },
  };

  const body = $("#comm-body");
  if (cut === "data") {
    body.innerHTML = commDataHtml(data, settings);
  } else {
    const mainHtml = cut ? commCutHtml(cut, data, patchArchive) : commOverviewHtml(data, settings);
    body.innerHTML = `<div class="comm-shell">${commSidebarHtml(cut, data, patchArchive)}<div class="comm-main">${mainHtml}</div></div>`;
  }

  if (cut !== "data" && cut !== "patches") wireCommFilters(cut, data);
  if (cut === "comps") wireLoadouts();
  if (cut === "maps") wireArenaTabs();
  if (cut === "patches") {
    wirePatches();
    if (commKeepPatchSearch && $("#cp-q")) {
      const qEl = $("#cp-q");
      qEl.focus();
      try { qEl.setSelectionRange(commKeepPatchSearch.start, commKeepPatchSearch.end); } catch {}
      commKeepPatchSearch = null;
    }
  }
  if (cut === "") wireMetaPanel(data, "unfair");
  else if (cut === "weapons") wireMetaPanel(data, "pick");

  const optBoxes = [...$$(".comm-opt-sync"), ...($$("#comm-opt-in"))];
  const uniqueBoxes = [...new Set(optBoxes)];
  uniqueBoxes.forEach((sw) => {
    sw.onchange = async () => {
      const checked = sw.checked;
      uniqueBoxes.forEach((x) => { x.checked = checked; });
      try {
        const cur = await invoke("get_settings");
        state.settings = state.settingsCache = await invoke("save_settings", {
          settings: { ...cur, share_data: checked },
        });
        toast(esc(tr("Saved")));
      } catch (e) {
        uniqueBoxes.forEach((x) => { x.checked = !checked; });
        toast(esc(e?.message || e));
      }
    };
  });

  const dlg = $("#comm-dlg");
  const prevBtn = $("#comm-preview-btn");
  if (prevBtn) {
    prevBtn.onclick = () => {
      $("#comm-json").textContent = data.sample
        ? JSON.stringify(data.sample, null, 2)
        : tr("No finished public matches yet to preview.");
      dlg.showModal();
    };
  }
  $("#comm-dlg-close").onclick = () => dlg.close();
  dlg.onclick = (e) => {
    if (e.target === dlg) dlg.close();
  };

  const exportAs = async (format) => {
    try {
      const path = await invoke("export_open_data", { format });
      const file = path.split(/[\\/]/).pop();
      toast(
        `${esc(tr("Saved open data to {file}", { file }))} <button class="btn small" id="comm-open-dir">${ico("folder-open")}${esc(tr("Open folder"))}</button>`,
        10000
      );
      const b = $("#comm-open-dir");
      if (b) b.onclick = () => invoke("reveal_file", { path }).catch(() => {});
    } catch (e) {
      toast(esc(e?.message || e));
    }
  };
  if ($("#comm-dl-json")) $("#comm-dl-json").onclick = () => exportAs("json");
  if ($("#comm-dl-csv")) $("#comm-dl-csv").onclick = () => exportAs("csv");
  if ($("#comm-reset-cohort")) {
    $("#comm-reset-cohort").onclick = async () => {
      try {
        await invoke("community_reset_cohort");
        toast(esc(tr("Anonymous cohort ID reset")));
      } catch (e) {
        toast(esc(e?.message || e));
      }
    };
  }
}
