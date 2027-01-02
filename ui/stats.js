// The Stats pages: how you're doing over time, and your record by map, mode,
// build, weapon, teammate and opponent. Every number opens the matches behind it.
const STAT_CUTS = [["", "Overview", "chart-column"], ["patterns", "Patterns", "trending-up"], ["rank", "Rank", "medal"], ["maps", "Maps", "map"], ["modes", "Modes", "gamepad-2"], ["builds", "Builds", "wrench"], ["weapons", "Weapons", "crosshair"], ["teammates", "Teammates", "users"], ["opponents", "Opponents", "swords"]];
const statCuts = (on) => `<nav class="cuts" aria-label="${esc(tr("Stats"))}">${STAT_CUTS.map(([k, l, i]) => `<a href="#/stats${k ? "/" + k : ""}" class="${k === on ? "active" : ""}" ${k === on ? 'aria-current="page"' : ""}>${ico(i)}${esc(tr(l))}</a>`).join("")}</nav>`;
const FEW = 5; // fewer matches than this say little about a win rate
const DAY_MS = 24 * 3600e3;
const BUILDS = { L: "Light", M: "Medium", H: "Heavy" };
const pct = (v) => `${Math.round(v * 100)}%`;
const statMode = (s) => (s.private ? "Private Match" : s.mode);

// ---- which matches: one row of filters above every page (Rank has only the period)
const statPick = { days: 0, mode: "", src: "", open: null, metric: "kd" };
const PERIODS = [[7, "7 days"], [30, "30 days"], [0, "All"]];
const inMode = (s) => !statPick.mode || statMode(s) === statPick.mode;
const since = (days, back = 0) => (s) => !days || (s.started_ms >= Date.now() - (back + 1) * days * DAY_MS && s.started_ms < Date.now() - back * days * DAY_MS);
const periodPick = () => `<div class="seg" id="st-days" role="radiogroup" aria-label="${esc(tr("Period"))}">${PERIODS.map(([d, l]) => `<button type="button" role="radio" data-d="${d}" aria-checked="${d === statPick.days}" class="${d === statPick.days ? "active" : ""}">${esc(tr(l))}</button>`).join("")}</div>`;
function wirePeriod(redraw) {
  $$("#st-days button").forEach((b) => (b.onclick = () => { statPick.days = +b.dataset.d; redraw(); $(`#st-days [data-d="${statPick.days}"]`)?.focus(); }));
}
function statFilters(all, sources = true) {
  const modes = [...new Set(all.map(statMode).filter(Boolean))].sort();
  if (statPick.mode && !modes.includes(statPick.mode)) statPick.mode = "";
  return `<div class="st-filters">${periodPick()}
    <select id="st-mode" aria-label="${esc(tr("Mode"))}"><option value="">${esc(tr("Every mode"))}</option>${modes.map((m) => `<option value="${esc(m)}" ${m === statPick.mode ? "selected" : ""}>${esc(tr(m))}</option>`).join("")}</select>${sources && anyVideo(state.sessions) ? sourceSelect("st-src", statPick.src) : ""}</div>`;
}
function wireFilters(redraw) {
  wirePeriod(redraw);
  $("#st-mode").onchange = (e) => { statPick.mode = e.target.value; redraw(); $("#st-mode")?.focus(); };
  if ($("#st-src")) $("#st-src").onchange = (e) => { statPick.src = e.target.value; redraw(); $("#st-src")?.focus(); };
}

async function renderStats(cut) {
  if (cut === "rank") return renderRanked();
  const gen = nav.gen;
  const here = location.hash;
  if (!state.sessions) await loadSessions(); else loadSessions().then(() => { if (nav.isCurrent(gen) && location.hash === here && $("#stats")) draw(); });
  if (!nav.isCurrent(gen) || location.hash !== here) return;
  statPick.open = null;
  let key = null;
  const draw = () => {
    // Without the videos that don't show a whole match.
    if (!anyVideo(state.sessions)) statPick.src = "";
    const all = (state.sessions || []).filter((s) => s.id !== state.status?.live?.id && !uncounted(s));
    const k = JSON.stringify([statPick, all, i18n.locale()]);
    if (k === key) return;
    key = k;
    // Patterns are of recorded matches only (see patterns.js).
    const from = fromSource(cut === "patterns" ? "app" : statPick.src), now = all.filter(inMode).filter(from).filter(since(statPick.days));
    const body = !all.length ? `<h1>${esc(tr("Your stats"))}</h1><div class="empty">${esc(tr("No matches yet."))}</div>`
      : !now.length ? `<h1>${esc(tr("Your stats"))}</h1><div class="empty">${esc(tr("No matches here. Pick a longer period, or change the other filters."))}</div>`
      : cut === "patterns" ? patternsPage(now, all.filter(from))
      : cut ? recordPage(cut, now) : overview(now, statPick.days ? all.filter(inMode).filter(from).filter(since(statPick.days, 1)) : []);
    const html = `${statCuts(cut)}${all.length ? statFilters(all, cut !== "patterns") : ""}${body}`;
    if ($("#stats")) $("#stats").innerHTML = html; else setPage(`<div class="page wide" id="stats">${html}</div>`);
    if (!all.length) return;
    wireFilters(draw);
    if (!now.length) return;
    openGame($("#stats"));
    if (cut === "patterns") wirePatterns(draw); else if (cut) wireRecords(now, cut, draw); else wireOverview(now, draw);
  };
  $("#stats")?.removeAttribute("id"); // another cut's page: this one replaces it
  draw();
}

// ------------------------------------------------------------- overview
const METRICS = {
  kd: { name: "K/D", of: (t) => t.elims / Math.max(t.deaths, 1), show: (v) => v.toFixed(2) },
  win: { name: "Win rate", of: (t) => (t.decided ? t.won / t.decided : null), show: pct, top: 1 },
  elims: { name: "Elims a match", of: (t) => t.elims / t.n, show: (v) => v.toFixed(1) },
  revives: { name: "Revives a match", of: (t) => t.revives / t.n, show: (v) => v.toFixed(1) },
};
function overview(now, before) {
  const t = sumUp(now), b = sumUp(before);
  const delta = (k) => {
    const m = METRICS[k], v = m.of(t), was = before.length ? m.of(b) : null;
    if (v == null || was == null || (k === "win" ? Math.min(t.decided, b.decided) : Math.min(t.n, b.n)) < FEW) return "";
    const d = k === "win" ? Math.round((v - was) * 100) : +(v - was).toFixed(k === "kd" ? 2 : 1);
    if (!d) return `<small>${esc(tr("Same as the {days} days before", { days: statPick.days }))}</small>`;
    const dir = tr(d > 0 ? "Up" : "Down");
    const amt = k === "win" ? tr("{n} points", { n: Math.abs(d) }) : String(Math.abs(d));
    return `<small><b style="color:${rsInk(d)}">${esc(dir)} ${esc(amt)}</b> ${esc(tr("on the {days} days before", { days: statPick.days }))}</small>`;
  };
  const tile = (k) => { const v = METRICS[k].of(t); return `<div class="stile"><span>${esc(tr(METRICS[k].name))}</span><b>${v == null ? "–" : METRICS[k].show(v)}</b>${delta(k)}</div>`; };
  const w = METRICS.win.of(t);
  return `<h1>${esc(t.decided < FEW ? tr("Your stats") : tr("You win {pct} of your matches", { pct: pct(w) }))}</h1>
    <p class="sub lead">${esc(plural(t.n, "match", "matches"))}${t.decided ? `, ${esc(tr("{w} won", { w: t.won }))}` : ""}, ${esc(plural(t.elims, "elim"))}</p>
    <div class="stiles">${Object.keys(METRICS).map(tile).join("")}</div>
    <div class="panel"><div class="row rchart-head"><h2>${esc(tr("Over time"))}</h2><span class="spacer"></span>
      <div class="seg small" id="st-metric" role="radiogroup" aria-label="${esc(tr("Number to show"))}">${Object.entries(METRICS).map(([k, m]) => `<button type="button" role="radio" data-k="${k}" aria-checked="${k === statPick.metric}" class="${k === statPick.metric ? "active" : ""}">${esc(tr(m.name))}</button>`).join("")}</div></div>
      <div class="rchart" id="st-chart"></div></div>
    ${bestMatches(now)}`;
}
// Your records, each opening its match.
function bestMatches(list) {
  const top = (of, least = 1) => list.reduce((a, s) => { const v = of(s.totals, s); return v != null && v >= least && (!a || v > a.v) ? { s, v } : a; }, null);
  const got = [
    ["Most elims", top((t) => t.elims), (v) => fmt(v)],
    ["Best K/D", top((t) => (t.elims >= 5 ? t.elims / Math.max(t.deaths, 1) : null), 0.01), (v) => v.toFixed(2)],
    ["Most assists", top((t) => t.assists), (v) => fmt(v)],
    ["Most revives", top((t) => t.revives), (v) => fmt(v)],
    ["Best combat score", top((t) => t.combat), (v) => fmt(v)],
    ["Best support score", top((t) => t.support), (v) => fmt(v)],
  ].filter(([, x]) => x);
  if (!got.length) return "";
  return `<h2 class="sect">${esc(tr("Your best matches"))}</h2><div class="bests">${got.map(([name, { s, v }, show]) => `<button class="best" data-open="${esc(s.id)}">${thumb(s)}<span><small>${esc(tr(name))}</small><b>${show(v)}</b><small>${esc(mapLook(s.map, s.id)?.title || tr("Unknown map"))}, ${when(s.started_ms).day}</small></span></button>`).join("")}</div>`;
}
// One point per play session, or per week once there are too many.
function statPoints(list) {
  let groups = playSessions(list).reverse();
  let weekly = false;
  if (groups.length > 40) {
    weekly = true;
    const byWeek = new Map();
    for (const s of [...list].sort((a, b) => a.started_ms - b.started_ms)) {
      const d = new Date(s.started_ms); d.setHours(0, 0, 0, 0); d.setDate(d.getDate() - ((d.getDay() + 6) % 7));
      byWeek.set(+d, [s, ...(byWeek.get(+d) || [])]);
    }
    groups = [...byWeek.values()];
  }
  return { weekly, groups };
}
function drawStatChart(list) {
  const el = $("#st-chart"); if (!el) return;
  const m = METRICS[statPick.metric], { weekly, groups } = statPoints(list);
  const pts = groups.map((g) => ({ g, t: sumUp(g) })).map((p) => ({ ...p, v: m.of(p.t) })).filter((p) => p.v != null);
  if (pts.length < 2) { el.innerHTML = `<div class="empty" style="border:0">${esc(tr("The graph appears after two evenings of play."))}</div>`; return; }
  const W = Math.max(480, el.clientWidth), H = 260, L = 46, R = 20, T = 14, B = 30;
  const avg = m.of(sumUp(list)), most = Math.max(...pts.map((p) => p.v));
  const step = [0.1, 0.25, 0.5, 1, 2, 5, 10, 20, 50].find((s) => most / s <= 5) || 100;
  const hi = m.top || Math.max(step, Math.ceil(most / step) * step), st = m.top ? 0.25 : step;
  const x = (i) => L + (i * (W - L - R)) / (pts.length - 1), y = (v) => T + (1 - v / hi) * (H - T - B), px = (n) => n.toFixed(1);
  let grid = "";
  for (let v = 0; v <= hi + 1e-6; v += st) grid += `<line x1="${L}" x2="${W - R}" y1="${px(y(v))}" y2="${px(y(v))}" class="${v ? "g" : "axis"}"/><text x="${L - 8}" y="${px(y(v) + 4)}" class="gl" text-anchor="end">${m.top ? pct(v) : +v.toFixed(2)}</text>`;
  const at = (p) => p.g[p.g.length - 1].started_ms, year = yearsApart(pts.map(at)), day = (p) => shortDay(at(p), year);
  // Dates that fit, always the first and the last.
  const every = Math.max(1, Math.ceil(pts.length / Math.floor((W - L - R) / (year ? 120 : 90))));
  const dates = pts.map((p, i) => ((i % every === 0 && pts.length - 1 - i >= every) || i === pts.length - 1 ? `<text x="${px(x(i))}" y="${H - 9}" class="gl" text-anchor="${i === pts.length - 1 ? "end" : i ? "middle" : "start"}">${day(p)}</text>` : "")).join("");
  const say = (p) => `${weekly ? tr("Week of {day}", { day: day(p) }) : day(p)}: ${m.show(p.v)}, ${plural(p.t.n, "match", "matches")}`;
  el.innerHTML = `<svg viewBox="0 0 ${W} ${H}" width="100%" height="${H}" class="rsvg stsvg" role="group" aria-label="${esc(tr(m.name))} ${esc(tr(weekly ? "each week" : "each evening"))}">
    ${grid}<line x1="${L}" x2="${W - R}" y1="${px(y(avg))}" y2="${px(y(avg))}" class="avg"/>
    <path d="${pts.map((p, i) => `${i ? "L" : "M"}${px(x(i))} ${px(y(p.v))}`).join("")}" class="ln"/>${dates}
    <line class="xh" y1="${T}" y2="${H - B}" x1="0" x2="0" visibility="hidden"/>
    ${pts.map((p, i) => `<circle cx="${px(x(i))}" cy="${px(y(p.v))}" r="${pts.length > 60 ? 3 : 5}" class="pt" data-i="${i}" tabindex="0" role="button" aria-label="${esc(say(p))}. ${esc(tr("Show its matches"))}"/>`).join("")}</svg>
    <p class="note">${esc(tr(weekly ? "Each point is a week of play." : "Each point is one session of play."))} ${esc(tr("The dashed line is your average, {v}. Click a point for its matches.", { v: m.show(avg) }))}</p>
    <div class="rtip" hidden></div><div id="st-behind"></div>`;
  const svg = $("svg", el), tip = $(".rtip", el), xh = $(".xh", svg), dots = $$(".pt", svg);
  const point = (i) => {
    const p = pts[i], bx = svg.getBoundingClientRect(), cx = x(i);
    dots.forEach((d, n) => d.classList.toggle("on", n === i));
    xh.setAttribute("x1", cx); xh.setAttribute("x2", cx); xh.setAttribute("visibility", "visible");
    tip.innerHTML = `<b>${m.show(p.v)}</b> <span class="note">${esc(tr(m.name))}</span><br>${esc(weekly ? tr("Week of {day}", { day: day(p) }) : day(p))}<br>${esc(plural(p.t.n, "match", "matches"))}, ${esc(tr("{w} of {d} won", { w: p.t.won, d: p.t.decided }))}`;
    tip.hidden = false;
    const left = (cx / W) * bx.width;
    tip.style.left = Math.max(4, left + 14 + tip.offsetWidth > bx.width ? left - tip.offsetWidth - 14 : left + 14) + "px";
    tip.style.top = Math.max(4, y(p.v) - tip.offsetHeight - 10) + "px";
  };
  const leave = () => { tip.hidden = true; xh.setAttribute("visibility", "hidden"); dots.forEach((d) => d.classList.remove("on")); };
  const nearest = (e) => { const bx = svg.getBoundingClientRect(), mx = ((e.clientX - bx.left) / bx.width) * W; return pts.reduce((a, _, i) => (Math.abs(x(i) - mx) < Math.abs(x(a) - mx) ? i : a), 0); };
  const show = (i) => { const b = $("#st-behind"); b.innerHTML = behind(pts[i].g, weekly ? tr("Week of {day}", { day: day(pts[i]) }) : day(pts[i])); wireBehind(b, pts[i].g, tr("Best of {name}", { name: day(pts[i]) })); };
  svg.onmousemove = (e) => point(nearest(e));
  svg.onmouseleave = leave;
  svg.onclick = (e) => show(nearest(e));
  dots.forEach((d, i) => { d.onfocus = () => point(i); d.onblur = leave; d.onkeydown = (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); show(i); } }; });
  window.onresize = () => { clearTimeout(drawStatChart._t); drawStatChart._t = setTimeout(() => { if (document.body.contains(el)) drawStatChart(list); }, 150); };
}
function wireOverview(now) {
  drawStatChart(now);
  $$("#st-metric button").forEach((b) => (b.onclick = () => {
    statPick.metric = b.dataset.k;
    $$("#st-metric button").forEach((x) => { x.classList.toggle("active", x === b); x.setAttribute("aria-checked", String(x === b)); });
    drawStatChart(now);
  }));
}

// ------------------------------------------------------------- the matches behind a number
const BEHIND = 8;
function behind(list, title) {
  const g = [...list].sort((a, b) => b.started_ms - a.started_ms), best = bestOf(g);
  return `<div class="behind"><div class="row"><b>${esc(title)}</b><span class="spacer"></span>${best.length ? `<button class="btn small" data-reel>${esc(best.length === 1 ? tr("Reel of its best moment") : tr("Reel of the best {n} moments", { n: best.length }))}</button>` : ""}</div>
    ${g.slice(0, BEHIND).map((s) => `<button class="bh" data-open="${esc(s.id)}"><b>${esc(mapLook(s.map, s.id)?.title || tr("Unknown map"))}</b><span>${esc(tr(statMode(s) || "Unknown mode"))}</span>${resultBadge(s)}<span>${esc(plural(s.totals.elims, "elim"))}, ${esc(plural(s.totals.deaths, "death"))}</span><span>${when(s.started_ms).day}, ${hhmm(s.started_ms)}</span>${videoTag(s)}</button>`).join("")}
    ${g.length > BEHIND ? `<p class="note">${esc(tr("The latest {shown} of {total}.", { shown: BEHIND, total: g.length }))} <a href="#/matches" class="st-link">${esc(tr("All matches"))}</a></p>` : ""}</div>`;
}
function wireBehind(el, list, name) {
  openGame(el);
  const b = $("[data-reel]", el); if (b) b.onclick = () => openReelOf([...list].sort((a, c) => c.started_ms - a.started_ms), name);
}

// ------------------------------------------------------------- records
// How a page splits matches: the groups one match belongs to.
const CUTS = {
  maps: { col: "Map", none: "Your maps", best: (n) => tr("You win most on {name}", { name: n }), of: (s) => [s.map && mapLook(s.map).title], reel: (n) => tr("Best on {name}", { name: n }) },
  modes: { col: "Mode", none: "Your modes", best: (n) => tr("You win most in {name}", { name: n }), of: (s) => [statMode(s)], reel: (n) => tr("Best of {name}", { name: n }), trKey: true },
  builds: { col: "Build", none: "Your builds", best: (n) => tr("You win most as {name}", { name: n }), of: (s) => [BUILDS[s.company?.build]], reel: (n) => tr("Best as {name}", { name: n }), note: "Your build is the one the scoreboard showed most in each match.", trKey: true },
  teammates: { col: "Teammate", none: "Your teammates", best: (n) => tr("You win most with {name}", { name: n }), of: (s) => s.company?.mates || [], least: 2, reel: (n) => tr("Best with {name}", { name: n }), note: "Teammates from two or more matches." },
};
function recordRows(cut, list) {
  const groups = new Map();
  for (const s of list) for (const k of CUTS[cut].of(s)) if (k) groups.set(k, [...(groups.get(k) || []), s]);
  return [...groups].filter(([, g]) => g.length >= (CUTS[cut].least || 1)).map(([n, g]) => { const t = sumUp(g); return { n, g, t, p: t.decided ? t.won / t.decided : null }; })
    .sort((a, b) => (b.t.decided >= FEW) - (a.t.decided >= FEW) || (b.p ?? -1) - (a.p ?? -1) || b.t.n - a.t.n);
}
// Opponents: who came out ahead, over every match you met.
function foeRows(list) {
  const by = new Map();
  for (const s of list) for (const f of s.company?.foes || []) {
    const r = by.get(f.name) || { n: f.name, g: [], e: 0, d: 0 };
    r.g.push(s); r.e += f.elims; r.d += f.deaths; by.set(f.name, r);
  }
  return [...by.values()].filter((r) => r.e + r.d >= 3).sort((a, b) => b.e + b.d - (a.e + a.d) || b.e - a.e);
}
// Your elims with each weapon the kill feed showed. The matches behind one keep
// only its moments, so a reel made from there is of that weapon.
function armRows(list) {
  const by = new Map();
  for (const s of list) for (const [w, n] of Object.entries(s.company?.weapons || {})) {
    const r = by.get(w) || { n: w, g: [], e: 0 };
    r.g.push(withWeapon([s], w)[0]); r.e += n; by.set(w, r);
  }
  return [...by.values()].sort((a, b) => b.e - a.e || a.n.localeCompare(b.n));
}
const MOST_ROWS = 30;
const recRow = (r, cells, few, display = r.n) => `<button class="rec ${few ? "few" : ""}" data-rec="${esc(r.n)}" aria-expanded="${statPick.open === r.n}"><b>${esc(display)}</b>${cells}</button>${statPick.open === r.n ? behind(r.g, display) : ""}`;
function recordPage(cut, list) {
  if (cut === "opponents") {
    const rows = foeRows(list), nemesis = rows.filter((r) => r.d > r.e).sort((a, b) => b.d - b.e - (a.d - a.e))[0];
    return `<h1>${esc(nemesis ? tr("{name} has your number", { name: nemesis.n }) : tr("Your opponents"))}</h1><p class="sub lead">${esc(tr("Players you've met at least three times in a fight. The light mark is an even score."))}</p>
      ${rows.length ? `<div class="panel recs foes"><div class="rec rec-h"><span>${esc(tr("Opponent"))}</span><span>${esc(tr("Your share of the fights"))}</span><span>${esc(tr("You got"))}</span><span>${esc(tr("Got you"))}</span><span>${esc(tr("Matches"))}</span></div>
      ${rows.slice(0, MOST_ROWS).map((r) => recRow(r, `<span class="rec-bar"><i style="width:${(r.e / (r.e + r.d)) * 100}%"></i><u style="left:50%"></u></span><b>${r.e}</b><b>${r.d}</b><span>${r.g.length}</span>`)).join("")}</div>` : `<div class="empty">${esc(tr("Nobody yet."))}</div>`}`;
  }
  if (cut === "weapons") {
    const rows = armRows(list), known = rows.reduce((n, r) => n + r.e, 0), rest = Math.max(0, sumUp(list).elims - known), most = rows[0];
    if (!most) return `<h1>${esc(tr("Your weapons"))}</h1><div class="empty">${esc(tr("No weapons yet. The app reads them from the kill feed while it records, and from the video of older matches while THE FINALS is closed."))}</div>`;
    return `<h1>${esc(rows[1]?.e === most.e ? tr("Your weapons") : tr("{name} gets you the most elims", { name: most.n }))}</h1><p class="sub lead">${esc(tr("{n} with a known weapon.", { n: plural(known, "elim") }))}</p>
      <div class="panel recs"><div class="rec rec-h"><span>${esc(tr("Weapon"))}</span><span>${esc(tr("Share of these elims"))}</span><span></span><span>${esc(tr("Elims"))}</span><span>${esc(tr("Matches"))}</span></div>
      ${rows.slice(0, MOST_ROWS).map((r) => recRow(r, `<span class="rec-bar"><i style="width:${(r.e / known) * 100}%"></i></span><b>${pct(r.e / known)}</b><span>${r.e}</span><span>${r.g.length}</span>`)).join("")}
      <p class="note">${rest ? `${esc(tr(rest === 1 ? "{n} more elim has no weapon: the icon wasn't clear, or it's an older match without its video." : "{n} more elims have no weapon: the icon wasn't clear, or it's an older match without its video.", { n: rest }))} ` : ""}${esc(tr("Mines of every kind count as one."))}</p></div>`;
  }
  const c = CUTS[cut] || CUTS.maps, rows = recordRows(cut in CUTS ? cut : "maps", list);
  const all = sumUp(list), avg = all.decided ? all.won / all.decided : null;
  const best = rows.find((r) => r.t.decided >= FEW && r.p > avg);
  const showName = (n) => (c.trKey ? tr(n) : n);
  return `<h1>${esc(best ? c.best(showName(best.n)) : tr(c.none))}</h1>
    <p class="sub lead">${esc(plural(all.n, "match", "matches"))}${avg == null ? "" : `, ${esc(tr("{pct} won. The light mark is that average.", { pct: pct(avg) }))}`}</p>
    ${rows.length ? `<div class="panel recs"><div class="rec rec-h"><span>${esc(tr(c.col))}</span><span>${esc(tr("Win rate"))}</span><span></span><span>${esc(tr("K/D"))}</span><span>${esc(tr("Matches"))}</span></div>
      ${rows.slice(0, MOST_ROWS).map((r) => recRow(r, `<span class="rec-bar"><i style="width:${r.p == null ? 0 : r.p * 100}%"></i>${avg == null ? "" : `<u style="left:${avg * 100}%"></u>`}</span><b>${r.p == null ? "–" : pct(r.p)}</b><span>${kd(r.t.elims, r.t.deaths)}</span><span>${r.t.n}</span>`, r.t.decided < FEW, showName(r.n))).join("")}
      <p class="note">${esc(tr("Paler bars have fewer than {n} finished matches. In ranked, only first place counts as a win.", { n: FEW }))}${c.note ? " " + esc(tr(c.note)) : ""}</p></div>` : `<div class="empty">${esc(tr("Nothing to show yet."))}</div>`}`;
}
function wireRecords(list, cut, draw) {
  $$("[data-rec]").forEach((b) => (b.onclick = () => {
    statPick.open = statPick.open === b.dataset.rec ? null : b.dataset.rec;
    draw();
    $$("[data-rec]").find((x) => x.dataset.rec === b.dataset.rec)?.focus();
  }));
  const box = $(".recs .behind"); if (!box) return;
  const row = (cut === "opponents" ? foeRows(list) : cut === "weapons" ? armRows(list) : recordRows(cut, list)).find((r) => r.n === statPick.open);
  if (row) wireBehind(box, row.g, cut === "opponents" ? tr("Against {name}", { name: row.n }) : cut === "weapons" ? tr("Best with {name}", { name: row.n }) : CUTS[cut].reel(CUTS[cut].trKey ? tr(row.n) : row.n));
}
