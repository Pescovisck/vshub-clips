"use strict";
// Community dashboard styled after Stats: overview KPIs, record bars by map,
// mode, build, weapon, and rank tier, plus opt-in anonymized sharing and open
// data export (#22, #23).

const COMM_CUTS = [
  ["", "Overview", "chart-column"],
  ["maps", "Maps", "map"],
  ["modes", "Modes", "gamepad-2"],
  ["builds", "Builds", "wrench"],
  ["weapons", "Weapons", "crosshair"],
  ["rank", "Rank", "medal"],
  ["data", "Sharing & data", "download"],
];

const COMM_FEEL_LABELS = [
  [1, "Rough"],
  [2, "Tough"],
  [3, "Okay"],
  [4, "Good"],
  [5, "Great"],
];

const commCuts = (on) =>
  `<nav class="cuts" aria-label="${esc(tr("Community"))}">${COMM_CUTS.map(
    ([k, l, i]) =>
      `<a href="#/community${k ? "/" + k : ""}" class="${k === on ? "active" : ""}" ${k === on ? 'aria-current="page"' : ""}>${ico(i)}${esc(tr(l))}</a>`
  ).join("")}</nav>`;

const commPct = (v) => `${Math.round(v * 100)}%`;
const commKd = (e, d) => (e / Math.max(d, 1)).toFixed(2);
const commFeel = (sum, n) => (n ? `${(sum / n).toFixed(1)} / 5` : "–");
const commLabelOf = (cut, key) => (cut === "maps" ? (mapLook(key)?.title || key) : cut === "builds" || cut === "rank" || cut === "modes" ? tr(key) : key);

const COMM_META = {
  maps: { col: "Map", none: "Community maps", best: (n) => tr("Highest win rate on {name}", { name: n }) },
  modes: { col: "Mode", none: "Community modes", best: (n) => tr("Highest win rate in {name}", { name: n }) },
  builds: { col: "Build", none: "Community builds", best: (n) => tr("Highest win rate as {name}", { name: n }) },
  weapons: { col: "Weapon", none: "Community weapons", best: (n) => tr("Most played weapon: {name}", { name: n }) },
  rank: { col: "Rank", none: "Community rank tiers", best: (n) => tr("Highest win rate in {name}", { name: n }) },
};

const commBucketList = (rollup, cut) => {
  const key = cut === "rank" ? "ranks" : cut;
  return rollup[key] || [];
};

const commDecidedOf = (row) => (row.decided != null ? row.decided : row.matches);

const commSortRows = (rows) =>
  [...rows].sort(
    (a, b) =>
      (commDecidedOf(b) >= FEW) - (commDecidedOf(a) >= FEW) ||
      (commDecidedOf(b) ? b.wins / commDecidedOf(b) : -1) - (commDecidedOf(a) ? a.wins / commDecidedOf(a) : -1) ||
      b.matches - a.matches
  );

function commBarRow(label, winRate, avg, kdStr, feelStr, matches, few) {
  return `<div class="rec ${few ? "few" : ""}">
    <b title="${esc(label)}">${esc(label)}</b>
    <span class="rec-bar"><i style="width:${winRate == null ? 0 : Math.max(0, Math.min(100, winRate * 100))}%"></i>${avg == null ? "" : `<u style="left:${avg * 100}%"></u>`}</span>
    <b>${winRate == null ? "–" : commPct(winRate)}</b>
    <span>${kdStr}</span>
    <span>${feelStr}</span>
    <span>${fmt(matches)}</span>
  </div>`;
}

function commRecordPanel(cut, rows, avg, limit = 30) {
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
        return commBarRow(
          commLabelOf(cut, x.key),
          wr,
          avg,
          commKd(x.elims, x.deaths),
          commFeel(x.feeling_sum, x.feeling_n),
          x.matches,
          dec < FEW
        );
      })
      .join("")}
    <p class="note">${esc(tr("Paler bars have fewer than {n} finished matches.", { n: FEW }))} ${esc(tr("External sources will appear here side by side with clear attribution and permission once community sharing opens."))}</p>
  </div>`;
}

function commOverviewHtml(data, settings) {
  const r = data.rollup;
  const total = r.total_matches || 0;
  const decided = r.total_decided != null ? r.total_decided : total;
  const wins = r.total_wins != null ? r.total_wins : 0;
  const elims = r.total_elims || 0;
  const deaths = r.total_deaths || 0;
  const assists = r.total_assists || 0;
  const revives = r.total_revives || 0;
  const rated = r.rated_matches || 0;
  const counts = r.feeling_counts || [0, 0, 0, 0, 0];
  const avg = decided ? wins / decided : null;

  const headline =
    avg != null && decided >= FEW
      ? tr("Community win rate is {pct}", { pct: commPct(avg) })
      : tr("Community overview");

  const scope = data.endpoint_ready
    ? tr("Live anonymized community data.")
    : tr("Local preview of your anonymized public matches — uploading is not live yet.");

  const tiles = [
    [tr("Win rate"), avg == null ? "–" : commPct(avg), decided ? tr("{w} of {d} finished", { w: fmt(wins), d: fmt(decided) }) : tr("No finished matches yet")],
    [tr("K/D"), total ? commKd(elims, deaths) : "–", tr("{e} elims · {d} deaths", { e: fmt(elims), d: fmt(deaths) })],
    [tr("Elims a match"), total ? (elims / total).toFixed(1) : "–", tr("{a} assists · {r} revives", { a: fmt(assists), r: fmt(revives) })],
    [tr("Match feel"), r.avg_feeling != null ? `${r.avg_feeling.toFixed(1)} / 5` : "–", tr("{n} rated matches", { n: fmt(rated) })],
  ]
    .map(([lbl, val, sub]) => `<div class="stile"><span>${esc(lbl)}</span><b>${esc(val)}</b><small>${esc(sub)}</small></div>`)
    .join("");

  const topMaps = commSortRows(r.maps || []).slice(0, 5);
  const mapsPanel = `<div class="panel recs comm-recs">
    <div class="comm-head-row">
      <h2>${esc(tr("Top maps"))}</h2>
      <a class="btn small ghost" href="#/community/maps">${esc(tr("All maps"))}${ico("arrow-right")}</a>
    </div>
    ${
      topMaps.length
        ? `<div class="rec rec-h">
            <span>${esc(tr("Map"))}</span>
            <span>${esc(tr("Win rate"))}</span>
            <span></span>
            <span>${esc(tr("K/D"))}</span>
            <span>${esc(tr("Feel"))}</span>
            <span>${esc(tr("Matches"))}</span>
          </div>
          ${topMaps
            .map((x) => {
              const dec = commDecidedOf(x);
              return commBarRow(commLabelOf("maps", x.key), dec ? x.wins / dec : null, avg, commKd(x.elims, x.deaths), commFeel(x.feeling_sum, x.feeling_n), x.matches, dec < FEW);
            })
            .join("")}`
        : `<p class="empty">${esc(tr("No data in this view yet."))}</p>`
    }
  </div>`;

  const maxFeel = Math.max(1, ...counts);
  const feelPanel = `<div class="panel recs comm-feel">
    <div class="comm-head-row">
      <h2>${esc(tr("Match feel"))}</h2>
      <span class="sub">${esc(tr("{n} rated", { n: fmt(rated) }))}</span>
    </div>
    ${
      rated
        ? `<div class="rec rec-h"><span>${esc(tr("Rating"))}</span><span>${esc(tr("Share"))}</span><span></span><span>${esc(tr("Matches"))}</span></div>
          ${[...COMM_FEEL_LABELS]
            .reverse()
            .map(([n, lbl]) => {
              const c = counts[n - 1] || 0;
              return `<div class="rec ${c < FEW ? "few" : ""}">
                <b>${n} · ${esc(tr(lbl))}</b>
                <span class="rec-bar"><i style="width:${(c / maxFeel) * 100}%"></i></span>
                <b>${rated ? commPct(c / rated) : "–"}</b>
                <span>${fmt(c)}</span>
              </div>`;
            })
            .join("")}`
        : `<p class="empty">${esc(tr("Rate matches in their report to see how they feel."))}</p>`
    }
  </div>`;

  const strip = `<div class="comm-strip">
    <div class="comm-strip-text">
      <b>${esc(tr("Share anonymized match summaries"))}</b>
      <small>${esc(data.endpoint_ready ? tr("No player names, Embark IDs, teammates, opponents, or video paths are ever included.") : tr("Uploading is not live yet in this build, so nothing leaves your PC today."))}</small>
    </div>
    <div class="comm-strip-acts">
      <button class="btn small" id="comm-preview-btn">${ico("eye")}${esc(tr("See what gets sent"))}</button>
      <a class="btn small" href="#/community/data">${ico("download")}${esc(tr("Sharing & data"))}</a>
      <label class="switch"><input type="checkbox" id="comm-opt-in" ${settings?.share_data ? "checked" : ""} aria-label="${esc(tr("Share anonymized match summaries"))}" /></label>
    </div>
  </div>`;

  return `<h1>${esc(headline)}</h1>
    <p class="sub lead">${esc(plural(total, "match", "matches"))}${decided ? `, ${esc(tr("{w} won", { w: fmt(wins) }))}` : ""}, ${esc(plural(elims, "elim"))}. ${esc(scope)}</p>
    <div class="stiles">${tiles}</div>
    <div class="comm-grid">${mapsPanel}${feelPanel}</div>
    ${strip}`;
}

function commCutHtml(cut, data) {
  const r = data.rollup;
  const meta = COMM_META[cut];
  const rows = commBucketList(r, cut);
  const decided = r.total_decided != null ? r.total_decided : r.total_matches;
  const avg = decided ? (r.total_wins || 0) / decided : null;
  const sorted = commSortRows(rows);
  const leader =
    cut === "weapons"
      ? sorted[0]
      : sorted.find((x) => {
          const d = commDecidedOf(x);
          return d >= FEW && avg != null && x.wins / d > avg;
        });
  const headline = leader ? meta.best(commLabelOf(cut, leader.key)) : tr(meta.none);
  const lead =
    avg == null
      ? tr("{n} anonymized matches.", { n: fmt(r.total_matches || 0) })
      : tr("{n} anonymized matches, {pct} won. The light mark is that average.", {
          n: fmt(r.total_matches || 0),
          pct: commPct(avg),
        });
  return `<h1>${esc(headline)}</h1>
    <p class="sub lead">${esc(lead)}</p>
    ${commRecordPanel(cut, rows, avg)}`;
}

function commDataHtml(data, settings) {
  return `<h1>${esc(tr("Sharing & data"))}</h1>
    <p class="sub lead">${esc(tr("Control whether anonymized summaries can be shared and export your own open dataset anytime."))}</p>
    <div class="slist">
      <div class="srow">
        <span class="k">${esc(tr("Share anonymized match summaries"))}
          <small>${esc(tr("No player names, Embark IDs, teammates, opponents, or video paths are ever included. Private matches and live games are excluded. You can turn this off at any time."))}</small>
          ${data.endpoint_ready ? "" : `<small>${esc(tr("Uploading is not live yet in this build, so nothing leaves your PC today."))}</small>`}
        </span>
        <div class="c">
          <label class="switch"><input type="checkbox" id="comm-opt-in" ${settings?.share_data ? "checked" : ""} aria-label="${esc(tr("Share anonymized match summaries"))}" /></label>
        </div>
      </div>
      <div class="srow">
        <span class="k">${esc(tr("Preview of anonymized payload"))}
          <small>${esc(tr("Inspect the exact JSON fields generated for one match before anything is ever sent."))}</small>
        </span>
        <div class="c">
          <button class="btn" id="comm-preview-btn">${ico("eye")}${esc(tr("See what gets sent"))}</button>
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
    <p class="note comm-note">${esc(tr("External sources will appear here side by side with clear attribution and permission once community sharing opens."))}</p>`;
}

async function renderCommunity(rawCut = "") {
  const cut = COMM_CUTS.some(([k]) => k === rawCut) ? rawCut : "";
  setPage(`<div class="page wide" id="comm-page">${commCuts(cut)}<div id="comm-body"></div>
    <dialog id="comm-dlg" class="clip-now comm-dlg" aria-label="${esc(tr("Preview of anonymized payload"))}">
      <div class="comm-dlg-in">
        <h2>${esc(tr("Preview of anonymized payload"))}</h2>
        <pre id="comm-json"></pre>
        <div class="row"><button class="btn primary" id="comm-dlg-close">${esc(tr("Close"))}</button></div>
      </div>
    </dialog>
  </div>`);

  let settings = state.settings;
  let data = null;
  try {
    [settings, data] = await Promise.all([invoke("get_settings"), invoke("community_preview")]);
    state.settings = state.settingsCache = settings;
  } catch (e) {
    toast(esc(e?.message || e));
    return;
  }
  if (!$("#comm-page")) return;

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
  };
  data = { ...data, rollup: { ...emptyRollup, ...(data.rollup || {}) } };

  const body = $("#comm-body");
  body.innerHTML =
    cut === "data"
      ? commDataHtml(data, settings)
      : cut
        ? commCutHtml(cut, data)
        : commOverviewHtml(data, settings);

  const sw = $("#comm-opt-in");
  if (sw) {
    sw.onchange = async () => {
      try {
        const cur = await invoke("get_settings");
        state.settings = state.settingsCache = await invoke("save_settings", {
          settings: { ...cur, share_data: sw.checked },
        });
        toast(esc(tr("Saved")));
      } catch (e) {
        sw.checked = !sw.checked;
        toast(esc(e?.message || e));
      }
    };
  }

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
}
