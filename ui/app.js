"use strict";
// VSHUB Clips UI. Plain JS, no build step. Talks to the Rust side through
// Tauri commands (invoke) and events (listen). A mock backend kicks in when
// opened outside the app, for UI development in a normal browser.

const T = window.__TAURI__;
const invoke = T ? T.core.invoke : (cmd, args, options) => MockBackend.invoke(cmd, args, options);
const listen = T ? T.event.listen : (ev, cb) => MockBackend.listen(ev, cb);
const fileSrc = T ? (p) => T.core.convertFileSrc(p, "media") : (p) => p;

const state = {
  status: null,
  settings: null,
  sessions: null,
  report: null, // { view, matchIdx, filter, tab }
};

// ------------------------------------------------------------- helpers
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const $ = (sel, el = document) => el.querySelector(sel);
const $$ = (sel, el = document) => [...el.querySelectorAll(sel)];
const pad = (n) => String(n).padStart(2, "0");
function clock(ms) {
  if (ms == null || !isFinite(ms)) return "--:--";
  const neg = ms < 0; ms = Math.abs(ms);
  const s = Math.floor(ms / 1000), m = Math.floor(s / 60), h = Math.floor(m / 60);
  const body = h ? `${h}:${pad(m % 60)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`;
  return (neg ? "-" : "") + body;
}
// For the axis of a graph, with the year only when it covers more than one.
const yearsApart = (all) => new Set(all.map((ms) => new Date(ms).getFullYear())).size > 1;
const shortDay = (ms, year) => new Date(ms).toLocaleDateString(i18n.locale(), { day: "numeric", month: "short", ...(year && { year: "numeric" }) });
function when(ms) {
  const d = new Date(ms);
  const today = new Date(); const yest = new Date(Date.now() - 864e5);
  const day = d.toDateString() === today.toDateString() ? tr("Today") : d.toDateString() === yest.toDateString() ? tr("Yesterday")
    : d.toLocaleDateString(i18n.locale(), { weekday: "short", day: "numeric", month: "short", ...(d.getFullYear() !== today.getFullYear() && { year: "numeric" }) });
  return { day, time: d.toLocaleTimeString(i18n.locale(), { hour: "numeric", minute: "2-digit" }) };
}
const money = (v) => (v == null ? "—" : "$" + Number(v).toLocaleString());
const kd = (e, d) => (e / Math.max(d, 1)).toFixed(2);
const gb = (b) => (b < 1e9 ? Math.round(b / 1e6) + " MB" : (b / 1e9).toFixed(b > 1e10 ? 0 : 1) + " GB");

// ------------------------------------------------------------- ranked model
// Divisions are 2,500 RS wide: Bronze 4 starts at 0, Diamond 1 at 47,500.
// Ruby is the live Top 500 (above Diamond 1), so it has no fixed threshold.
const TIERS = ["Bronze", "Silver", "Gold", "Platinum", "Diamond"];
const DIV = 2500;
// Game modes the recorder can tell apart (settings: which games to record).
// Modes as the game's playlist menu groups them: [stored name, shown name].
// Private Match covers scrims on any ruleset.
const MODE_GROUPS = [
  ["Core modes", "core", [["Ranked", "Ranked Cashout"], ["Cashout", "Cashout"], ["Cashout (Bots)", "Cashout (Bots)"], ["Quick Cash (Bots)", "Quick Cash (Bots)"]]],
  ["Quickplay", "quick", [["Quick Cash", "Quick Cash"], ["Solo Showdown", "Solo Showdown"], ["Point Break", "Point Break"], ["Power Shift", "Power Shift"], ["Team Deathmatch", "Team Deathmatch"], ["Limited-time modes", "Limited-time modes"]]],
  ["Practice", "practice", [["Practice Range", "Practice Range"], ["Private Match", "Private Match"]]],
];
const MODE_ICONS = { core: ico("coins"), quick: ico("zap"), practice: ico("target"), private: ico("lock") };
function rankAt(rs) {
  const i = Math.max(0, Math.min(19, Math.floor(rs / DIV)));
  const tier = TIERS[Math.floor(i / 4)], div = 4 - (i % 4);
  return { i, tier, div, name: `${tier} ${div}`, floor: i * DIV, icon: `img/ranks/League_${tier}_${div}.png` };
}
const RUBY = { name: "Ruby", icon: "img/ranks/League_Ruby.png", ruby: true };
const nextRank = (r) => (r.i === 19 ? RUBY : rankAt((r.i + 1) * DIV));
// Rank name for an RS, with Ruby from the live Top 500 cutoff when known.
const rankNameAt = (v, top) => (top?.cutoff != null && v >= top.cutoff ? "Ruby" : rankAt(v).name);
const fmt = (n) => Number(n).toLocaleString();
const signed = (v) => (v > 0 ? "+" : v < 0 ? "−" : "±") + fmt(Math.abs(v));
// RS after a ranked game, where known.
const rsAfter = (e) => e?.rs_after ?? (e?.rs_before != null && e?.total != null ? e.rs_before + e.total : null);
async function loadRanked() {
  const ask = async (cmd) => { try { return (await invoke(cmd)) || []; } catch { return []; } };
  [state.ranked, state.board] = await Promise.all([ask("ranked_history"), ask("leaderboard_points")]);
  return state.ranked;
}
// Your RS over time, oldest first: after each ranked game, and as seen on the
// public leaderboard. The leaderboard runs a while behind, so where it says
// what a game already did (or still shows the score before it) it adds its
// place to that point; only a score no game explains gets a point of its own.
const BOARD_LAG_MS = 2 * 3600e3;
function rankPoints() {
  const ended = (e) => e.ended_ms ?? e.started_ms;
  const pts = (state.ranked || []).map((e) => ({ e, at: ended(e), v: rsAfter(e) })).filter((p) => p.v != null);
  for (const b of state.board || []) {
    let i = pts.findLastIndex((p) => p.at <= b.at_ms);
    const same = (p) => p && Math.abs(p.v - b.score) <= 1;
    if (!same(pts[i]) && b.at_ms - pts[i]?.at < BOARD_LAG_MS) {
      const before = pts.slice(0, i).findLastIndex((p) => pts[i].at - p.at < DAY_MS && same(p));
      if (before >= 0) i = before;
      else if (Math.abs((pts[i].e?.rs_before ?? NaN) - b.score) <= 1) continue; // the score going in
    }
    if (same(pts[i])) pts[i].place = b.place;
    else pts.splice(i + 1, 0, { e: null, at: b.at_ms, v: b.score, place: b.place });
  }
  return pts;
}
function currentRs() {
  const last = rankPoints().at(-1), h = state.ranked || [];
  if (last) return last.v;
  for (let i = h.length - 1; i >= 0; i--) if (h[i].rs_before != null) return h[i].rs_before;
  return null;
}
// Top 500: in Diamond 1, compare your RS with the public leaderboard (only the
// leaderboard is downloaded; nothing about you is sent). Cached for 30 minutes.
// Compact capture/encode cost line for the status panel.
function perfLine(s) {
  const p = s.perf;
  const eng = p.engine === "hardware" ? "Hardware" : "Standard";
  const fb = s.engine_fallback ? " (fallback)" : "";
  const ms = (us) => (us / 1000).toFixed(us < 10000 ? 1 : 0);
  let t = `${eng}${fb} · ${ms(p.cb_avg_us)} ms/frame`;
  if (p.engine !== "hardware") t += ` · wait ${ms(p.wait_avg_us)} ms`;
  t += ` · queue ${p.queue_avg.toFixed(1)}`;
  if (p.dropped || p.duplicated) t += ` · ${p.dropped} dropped`;
  return t;
}
function perfTitle(p) {
  return `${p.frames} frames this chunk\ncapture callback ${p.cb_avg_us} us avg, ${p.cb_max_us} us max\nGPU copy wait ${p.wait_avg_us} us avg, ${p.wait_max_us} us max\nencoder queue ${p.queue_avg.toFixed(1)} avg, ${p.queue_max} max\n${p.dropped} dropped, ${p.duplicated} duplicated`;
}

async function top500(rs) {
  if (rs == null || rs < 19 * DIV) return null;
  try { if ((await getSettingsCached()).top500 === false) return null; } catch {}
  const key = "fr.top500cache";
  try { const c = JSON.parse(sessionStorage.getItem(key) || "null"); if (c && Date.now() - c.at < 30 * 60e3) return place(c.scores, c.season); } catch {}
  function place(scores, season) {
    const position = scores.filter((v) => v > rs).length + 1;
    return { season, position, cutoff: scores[499] ?? null, ruby: position <= 500 };
  }
  try {
    // Latest season the leaderboard has.
    let season = Number(localStorage.getItem("fr.lbseason")) || 12, data = null;
    for (let n = season; n < season + 6; n++) {
      const r = await fetch(`https://api.the-finals-leaderboard.com/v1/leaderboard/s${n}/crossplay`);
      if (!r.ok) break;
      data = await r.json(); season = n;
    }
    if (!data) return null;
    localStorage.setItem("fr.lbseason", String(season));
    const scores = data.data.map((x) => x.rankScore).sort((a, b) => b - a);
    await saveOwnScore(data.data, season);
    sessionStorage.setItem(key, JSON.stringify({ at: Date.now(), scores, season }));
    return place(scores, season);
  } catch { return null; }
}
// Your own row on it, kept for the graph: it's exact, and there's no history to
// download. Names repeat without their number, so it needs that.
async function saveOwnScore(rows, season) {
  const me = ((await getSettingsCached()).player_name || "").trim().toLowerCase();
  const row = /.#\d+$/.test(me) && rows.find((x) => x.name?.trim().toLowerCase() === me);
  if (!Number.isInteger(row?.rank) || !Number.isInteger(row.rankScore)) return;
  try { state.board = await invoke("save_leaderboard_point", { season, place: row.rank, score: row.rankScore }); } catch {}
}
async function getSettingsCached() { if (!state.settingsCache) state.settingsCache = await invoke("get_settings"); return state.settingsCache; }

// The rank readout, like the in-game one: current rank, progress to the next,
// and (for a game) the change it made. `before` highlights the delta; if the
// game crossed a division, the bar shows the new pair.
function rankWidget(rs, { before = null, top = null, size = "", placement = null } = {}) {
  if (rs == null) return "";
  // Bar segments are skewed parallelograms, so the edges between them are
  // slanted: filled parts meet with no gap, the empty track starts after a
  // small slanted gap. The bar clips the outer ends straight.
  const seg = (cls, from, to, gapBefore = 0) => {
    const l = from <= 0 ? "-12px" : `calc(${from}% + ${gapBefore}px)`;
    const w = to >= 100 ? `calc(${100 - Math.max(0, from)}% + 24px)` : from <= 0 ? `calc(${to}% + 12px)` : `calc(${to - from}% - ${gapBefore}px)`;
    return `<i class="${cls}" style="left:${l};width:${w}"></i>`;
  };
  const GAP = 4;
  const ruby = !!top?.ruby;
  const r = rankAt(rs);
  const nx = ruby ? null : nextRank(r);
  const span = ruby ? 1 : r.i === 19 ? Math.max(DIV, (top?.cutoff ?? 20 * DIV) - r.floor) : DIV;
  const pos = (v) => (ruby ? 100 : Math.max(0, Math.min(100, ((v - r.floor) / span) * 100)));
  let bar = "", tag = "";
  const p = pos(rs);
  if (before == null || before === rs || ruby) {
    bar = seg("f gold", 0, p) + (p < 100 ? seg("e", p, 100, GAP) : "");
  } else {
    const b = rankAt(before);
    if (b.i < r.i) {
      // Promoted: the new division's bar, all of it gained.
      bar = seg("f gold", 0, p) + seg("e", p, 100, GAP);
      tag = ` <span class="up">▲</span>`;
    } else if (b.i > r.i) {
      // Demoted: what's left, then the lost part to the end of the bar.
      bar = seg("f white", 0, p) + seg("f loss", p, 100);
      tag = ` <span class="down">▼</span>`;
    } else if (rs > before) {
      const q = pos(before);
      bar = seg("f white", 0, q) + seg("f gold", q, p) + seg("e", p, 100, GAP);
    } else {
      const q = pos(before);
      bar = seg("f white", 0, p) + seg("f loss", p, q) + seg("e", q, 100, GAP);
    }
  }
  const within = rs - r.floor;
  let label, value;
  if (before != null) {
    const d = rs - before;
    label = placement ? placeLabel(placement) : tr(d >= 0 ? "Won" : "Lost");
    value = `<b class="${d >= 0 ? "gain" : "lossv"}">${signed(d)}</b>`;
  } else if (ruby) {
    label = tr("Rank score"); value = `<b class="gain">#${fmt(top.position)}</b>`;
  } else if (r.i === 19) {
    label = tr("Rank score");
    value = top?.cutoff != null ? `<b class="gain">${fmt(within)}</b> / ${fmt(span - 1)}` : `<b class="gain">${fmt(rs)}</b>`;
  } else {
    label = tr("Rank score"); value = `<b class="gain">${fmt(within)}</b> / ${fmt(DIV - 1)}`;
  }
  const rankName = ruby ? "Ruby" : r.name;
  const extra = !ruby && r.i === 19 && top ? ` • #${fmt(top.position)}` : "";
  const strip = `${esc(rankName)}${tag} • ${fmt(rs)} RS${extra}`;
  return `<div class="rankw ${size}">
    <img class="rb" src="${ruby ? RUBY.icon : r.icon}" alt="${esc(rankName)}" title="${esc(rankName)}">
    <div class="rp"><div class="rl">${label}</div><div class="rv">${value}</div>
      <div class="rbar">${bar}</div><div class="rstrip">${strip}</div></div>
    ${nx ? `<img class="rb" src="${nx.icon}" alt="${esc(nx.name)}" title="${esc(nx.name)}">` : `<span class="rb"></span>`}</div>`;
}

// Ranked: final placement replaces won/lost.
const ordinal = (n) => n + ({ 1: "st", 2: "nd", 3: "rd" }[n % 100 > 10 && n % 100 < 14 ? 0 : n % 10] || "th");
// Ranked places 5-6 and 7-8 are shared (out in knockout round 1).
const placeShort = (p) => (p === 5 || p === 6 ? "5th–6th" : p === 7 || p === 8 ? "7th–8th" : ordinal(p));
function placeLabel(p) { return `${placeShort(p)} place`; }
// RS change, gold for gains and grey for losses like the game. The breakdown
// (base + performance bonus) is on hover; while the bonus is unknown it's just
// the base change.
function rsHtml(r, big = false) {
  if (!r || r.total == null) return "";
  const sign = (v) => (v > 0 ? "+" : v < 0 ? "−" : "±") + Math.abs(v).toLocaleString();
  const parts = [];
  if (r.base != null) parts.push(`Base ${sign(r.base)}`);
  if (r.perf_bonus != null) parts.push(`Performance ${sign(r.perf_bonus)}`);
  const start = r.rs_start ?? r.rs_before ?? r.rs_before_chained;
  if (start != null && r.rs_after != null) parts.push(`${start.toLocaleString()} → ${r.rs_after.toLocaleString()} RS`);
  const tip = parts.join(" · ");
  const cls = r.total >= 0 ? "up" : "down";
  return big
    ? `<div class="total rs ${cls}" title="${tip}"><b>${sign(r.total)}</b><small>RS</small></div>`
    : `<span class="rs ${cls}" title="${tip}">${sign(r.total)} RS</span>`;
}
function resultBadge(s, live) {
  if (live) return `<span class="badge live">${esc(tr("In progress"))}</span>`;
  const p = s.ranked?.placement;
  if (p) return `<span class="badge place ${p === 1 ? "first" : ""}">${placeShort(p)}</span>`;
  const last = s.matches?.length ? s.matches[s.matches.length - 1] : null;
  switch (s.result) {
    case "victory": return `<span class="badge win">${esc(tr("Won"))}</span>`;
    case "out": return s.tournament ? `<span class="badge out">${esc(tr("Out"))}${last ? " · " + esc(last.label) : ""}</span>` : `<span class="badge out">${esc(tr("Lost"))}</span>`;
    case "advance": return `<span class="badge">${esc(tr("Advanced"))}</span>`;
    case "generic": return `<span class="badge">${esc(tr("Finished"))}</span>`;
    default: return `<span class="badge">—</span>`;
  }
}
// A game's mode as the game names it. Private matches (scrims) lead with
// that, then the ruleset they were played on.
function modeName(s, full) {
  return esc(tr((full && s.mode === "Ranked" ? "Ranked Cashout" : s.mode) || (s.tournament ? "Tournament" : "Match"))) + (s.tournament && s.mode && !/tour|rank|cashout/i.test(s.mode) ? ` · ${esc(tr("tournament"))}` : "");
}
// In the games list: a private match's ruleset sits under it, small.
function modeOnly(s) {
  if (!s.private) return modeName(s);
  return `${esc(tr("Private Match"))}${s.mode && s.mode !== "Private Match" ? `<small class="rule">${modeName(s)}</small>` : ""}`;
}
function modeLabel(s) {
  const m = s.private ? `${esc(tr("Private Match"))}${s.mode && s.mode !== "Private Match" ? ` · ${modeName(s, true)}` : ""}` : modeName(s, true);
  return m + (s.map ? ` <span class="map">· ${esc(s.map)}</span>` : "");
}

// ------------------------------------------------------------- motion
// The shared animation helpers. Everything here moves with transform and
// opacity only (nothing reflows), never holds up input, and does nothing when
// the system asks for reduced motion. Durations and easings come from the CSS
// tokens (--dur-*, --ease-*), so the stylesheet and these stay in step.
const Motion = (() => {
  const mq = window.matchMedia("(prefers-reduced-motion: reduce)");
  const css = (name, fb) => getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fb;
  const ms = (name, fb) => { const v = css(name, fb); return v.endsWith("ms") ? parseFloat(v) : parseFloat(v) * 1000; };
  const off = () => mq.matches;
  const dur = (k = "") => ms(`--dur${k ? "-" + k : ""}`, "200ms");
  const ease = (k = "out") => css(`--ease-${k}`, "cubic-bezier(.2,.7,.2,1)");
  const anim = (el, frames, opts = {}) => (off() || !el?.animate ? null : el.animate(frames, { duration: dur(), easing: ease(), ...opts }));
  const keyOf = (el) => el.dataset.fk;
  // A copy goes once its animation is done (it can start late when the
  // new view is heavy to draw), or after a while regardless.
  const dropWhen = (g, a) => { const t = setTimeout(() => g.remove(), dur() + 800); a?.finished.then(() => { clearTimeout(t); g.remove(); }, () => {}); if (!a) { clearTimeout(t); g.remove(); } };

  // A copy of what a container shows now, laid over the same spot once the
  // real one has changed. It sits next to the real element, so the same CSS
  // applies; it takes no input.
  function ghostOf(cap, el) {
    const g = cap.clone;
    g.removeAttribute("id"); for (const x of g.querySelectorAll("[id]")) x.removeAttribute("id");
    Object.assign(g.style, { position: "absolute", left: el.offsetLeft + "px", top: el.offsetTop + "px", width: cap.w + "px", height: cap.h + "px", margin: "0", pointerEvents: "none", zIndex: "3", minHeight: "0", maxHeight: "none" });
    el.after(g);
    g.scrollTop = cap.scroll;
    return g;
  }

  // What a container looks like before a change: a copy of it and where
  // each keyed ([data-fk]) element sits.
  function capture(sel, root = document) {
    const el = typeof sel === "string" ? root.querySelector(sel) : sel;
    if (!el || off()) return null;
    const rects = new Map();
    for (const x of el.querySelectorAll("[data-fk]")) rects.set(keyOf(x), x.getBoundingClientRect());
    const clone = el.cloneNode(true);
    // A copied <video> or <canvas> is blank: put in a still of what it shows.
    const src = [...el.querySelectorAll("video, canvas")], dst = [...clone.querySelectorAll("video, canvas")];
    src.forEach((v, i) => {
      const w = v.videoWidth || v.width, h = v.videoHeight || v.height, d = dst[i];
      if (!d || !w || !h || (v.tagName === "VIDEO" && v.readyState < 2)) return;
      const c = document.createElement("canvas"); c.width = w; c.height = h;
      try { c.getContext("2d").drawImage(v, 0, 0); } catch { return; }
      c.className = d.className; c.style.cssText = d.style.cssText + ";width:100%;height:100%;display:block;object-fit:contain;background:#000";
      d.replaceWith(c);
    });
    return { sel, el, rects, clone, w: el.offsetWidth, h: el.offsetHeight, scroll: el.scrollTop };
  }
  const find = (cap) => (typeof cap.sel === "string" ? document.querySelector(cap.sel) : cap.el);

  // FLIP: keyed elements still there glide from where they were; new ones
  // ease in; gone ones leave from a copy of the old view.
  function flip(cap, { enter = "up", exit = "fade" } = {}) {
    if (!cap) return;
    const el = find(cap); if (!el) return;
    const now = new Map();
    for (const x of el.querySelectorAll("[data-fk]")) now.set(keyOf(x), x);
    for (const [k, x] of now) {
      const was = cap.rects.get(k);
      if (was) {
        const r = x.getBoundingClientRect(), dx = was.left - r.left, dy = was.top - r.top;
        if (Math.abs(dx) > 0.5 || Math.abs(dy) > 0.5) anim(x, [{ transform: `translate(${dx}px, ${dy}px)` }, { transform: "none" }]);
      } else if (cap.rects.size) {
        anim(x, enter === "side" ? [{ opacity: 0, transform: "translateX(18px)" }, { opacity: 1, transform: "none" }] : [{ opacity: 0, transform: "translateY(4px)" }, { opacity: 1, transform: "none" }], { easing: ease(), duration: dur() });
      }
    }
    const gone = [...cap.rects.keys()].filter((k) => !now.has(k));
    if (!gone.length) return;
    const g = ghostOf(cap, el);
    g.style.visibility = "hidden"; g.style.background = "none"; g.style.border = "0"; g.style.boxShadow = "none";
    let last = null;
    for (const x of g.querySelectorAll("[data-fk]")) {
      if (now.has(keyOf(x))) continue;
      x.style.visibility = "visible";
      last = anim(x, exit === "side" ? [{ opacity: 1, transform: "none" }, { opacity: 0, transform: "translateX(-24px)" }] : [{ opacity: 1, transform: "none" }, { opacity: 0, transform: "scaleY(.6)" }], { duration: dur("fast"), fill: "forwards" }) || last;
    }
    dropWhen(g, last);
  }

  // Crossfade: the old view fades out on top of the new one, which is
  // there in full from the start (fading both would dip to the background
  // halfway). shift: the old view's offset (a page scrolled down).
  // opaque: the copy has the page's background (a whole page; parts keep
  // their own).
  function crossfade(cap, { opaque = false } = {}) {
    if (!cap) return;
    const el = find(cap); if (!el) return;
    const g = ghostOf(cap, el);
    // The copy covers what it sits on (old and new never show through each
    // other): the background of the nearest box that has one.
    if (opaque) { g.style.background = "var(--bg)"; g.style.zIndex = "60"; }
    else {
      let bg = "", x = el;
      while (x && x !== document.documentElement) { const c = getComputedStyle(x).backgroundColor; if (c && c !== "transparent" && !/rgba\([^)]*,\s*0\)$/.test(c)) { bg = c; break; } x = x.parentElement; }
      g.style.background = bg || "var(--bg)";
    }
    dropWhen(g, anim(g, [{ opacity: 1 }, { opacity: 0 }], { duration: dur(), easing: ease("inout"), fill: "forwards" }));
  }

  // Layout change (theatre): each element glides from its old box to its
  // new one. Scaled ones (the video) also grow or shrink into place.
  function layout(sels, change, scaled = []) {
    if (off()) { change(); return; }
    const els = sels.map((s) => document.querySelector(s)).filter(Boolean);
    const before = els.map((x) => x.getBoundingClientRect());
    // Panels that change size leave a copy where they were, fading out
    // (their old spot would otherwise clear in one frame).
    const copies = els.map((x) => (scaled.some((s) => x.matches(s)) ? null : x.cloneNode(true)));
    change();
    els.forEach((x, i) => {
      const a = before[i], b = x.getBoundingClientRect();
      if (!b.width || !b.height) return;
      const dx = a.left - b.left, dy = a.top - b.top;
      const sc = scaled.some((s) => x.matches(s));
      const resized = Math.abs(a.width - b.width) > 2 || Math.abs(a.height - b.height) > 2;
      const t0 = sc ? `translate(${dx}px, ${dy}px) scale(${a.width / b.width}, ${a.height / b.height})` : `translate(${dx}px, ${dy}px)`;
      if (Math.abs(dx) < 1 && Math.abs(dy) < 1 && !sc && !resized) return;
      if (!sc && resized && copies[i]) {
        const g = copies[i], op = x.offsetParent?.getBoundingClientRect() || { left: 0, top: 0 };
        g.removeAttribute("id"); for (const y of g.querySelectorAll("[id]")) y.removeAttribute("id");
        Object.assign(g.style, { position: "absolute", left: a.left - op.left + (x.offsetParent?.scrollLeft || 0) + "px", top: a.top - op.top + (x.offsetParent?.scrollTop || 0) + "px", width: a.width + "px", height: a.height + "px", margin: "0", pointerEvents: "none", zIndex: "3", gridColumn: "auto" });
        x.after(g);
        dropWhen(g, anim(g, [{ opacity: 1 }, { opacity: 0 }], { duration: dur(), fill: "forwards" }));
        anim(x, [{ transform: t0, opacity: 0 }, { transform: "none", opacity: 1 }], { duration: dur("slow") });
        return;
      }
      // Grows from its top-left corner (set on the element itself for the run).
      x.style.transformOrigin = "0 0";
      const g = anim(x, [{ transform: t0 }, { transform: "none" }], { duration: dur("slow") });
      if (g) g.finished.then(() => (x.style.transformOrigin = ""), () => (x.style.transformOrigin = "")); else x.style.transformOrigin = "";
    });
  }

  // A page or panel arriving.
  const enter = (el, y = 6) => anim(el, [{ opacity: 0, transform: `translateY(${y}px)` }, { opacity: 1, transform: "none" }], { duration: dur("slow") });

  // Numbers: tick from the old value to the new one.
  const readTicks = (root = document) => new Map([...root.querySelectorAll("[data-tick]")].map((x) => [x.dataset.tick, x.textContent]));
  function tick(prev, root = document) {
    if (!prev || off()) return;
    for (const x of root.querySelectorAll("[data-tick]")) {
      const was = prev.get(x.dataset.tick), to = x.textContent;
      if (was == null || was === to) continue;
      const a = parseFloat(was.replace(/[^\d.-]/g, "")), b = parseFloat(to.replace(/[^\d.-]/g, ""));
      if (!isFinite(a) || !isFinite(b)) continue;
      const dp = (to.split(".")[1] || "").replace(/\D/g, "").length, d = dur("slow"), t0 = performance.now();
      const step = (t) => {
        const k = Math.min(1, (t - t0) / d), e = 1 - Math.pow(1 - k, 3);
        x.textContent = k >= 1 ? to : (a + (b - a) * e).toFixed(dp);
        if (k < 1 && x.isConnected) requestAnimationFrame(step);
      };
      requestAnimationFrame(step);
      anim(x, [{ transform: "translateY(-2px)" }, { transform: "none" }], { duration: d });
    }
  }
  return { off, dur, ease, anim, capture, flip, crossfade, layout, enter, readTicks, tick };
})();

// The game page's export button text, following an export in progress.
const EXPORT_BTN = (id) => `${ico("download")}${exportLabel(id)}`;
function exportLabel(id) {
  const x = state.exporting;
  if (!x) return tr("Export video");
  return x.id === id && !x.clip ? tr("Exporting {pct}%", { pct: Math.round(x.p * 100) }) : tr("Export video");
}
// Every button that makes a video, after one started, got further or ended.
function savingPaint() {
  const btn = $("#export-btn"), cb = $("#ct-save");
  if (btn) { btn.innerHTML = EXPORT_BTN(btn.dataset.id); btn.disabled = !!state.exporting; }
  if (cb) { cb.innerHTML = CLIP_BTN(); cb.disabled = !!state.exporting; }
  reelSaving(); copyPaint();
}
function confirmModal({ title, message, confirmLabel = tr("Confirm"), cancelLabel = tr("Cancel"), danger = false }) {
  let dlg = $("#app-confirm");
  if (!dlg) {
    dlg = document.createElement("dialog");
    dlg.id = "app-confirm";
    dlg.className = "clip-now app-confirm";
    dlg.setAttribute("aria-modal", "true");
    dlg.setAttribute("aria-labelledby", "ac-title");
    document.body.appendChild(dlg);
  }
  const paras = String(message || "")
    .split(/\n\n+/)
    .filter(Boolean)
    .map((p) => `<p>${esc(p)}</p>`)
    .join("");
  dlg.innerHTML = `<div class="app-confirm-in">
    <h2 id="ac-title">${danger ? ico("triangle-alert") : ""}${esc(title || "")}</h2>
    ${paras}
    <div class="row app-confirm-acts">
      <button type="button" class="btn" id="ac-cancel">${esc(cancelLabel)}</button>
      <button type="button" class="btn ${danger ? "danger" : "primary"}" id="ac-ok">${esc(confirmLabel)}</button>
    </div>
  </div>`;
  return new Promise((resolve) => {
    let settled = false;
    const finish = (ans) => {
      if (settled) return;
      settled = true;
      dlg.removeEventListener("cancel", onCancel);
      dlg.onclick = null;
      if (dlg.open) dlg.close();
      dlg.innerHTML = "";
      resolve(ans);
    };
    const onCancel = (e) => { e.preventDefault(); finish(false); };
    dlg.addEventListener("cancel", onCancel);
    dlg.onclick = (e) => { if (e.target === dlg) finish(false); };
    $("#ac-cancel", dlg).onclick = () => finish(false);
    $("#ac-ok", dlg).onclick = () => finish(true);
    dlg.showModal();
    $("#ac-cancel", dlg).focus();
  });
}
function toast(html, ms = 6000) {
  const t = $("#toast");
  t.innerHTML = html; t.hidden = false; t.classList.remove("out");
  clearTimeout(toast._t);
  toast._t = setTimeout(() => { t.classList.add("out"); setTimeout(() => { if (t.classList.contains("out")) t.hidden = true; }, Motion.dur("fast")); }, ms);
}
// A page arriving: the old one stays up until the new one is ready, then
// the new one eases in (never a blank frame between).
function setPage(html) {
  const app = $("#app"), main = document.querySelector("main");
  const cap = app.firstElementChild ? Motion.capture(app) : null, was = main.scrollTop;
  teardownReport();
  app.innerHTML = html;
  main.scrollTop = 0;
  if (cap) Motion.crossfade(cap, { opaque: true }); else Motion.enter(app.firstElementChild);
}

// ------------------------------------------------------------- status
function renderPill() {
  const p = $("#status-pill"); const s = state.status;
  let cls = "pill-idle", label = tr("Waiting for THE FINALS");
  if (!state.records) { cls = state.recorder ? "pill-ready" : "pill-off"; label = state.recorder ? tr("Finals Replay is on") : tr("Finals Replay is off"); p.title = state.recorder ? tr("Finals Replay is recording your matches") : tr("Your matches aren't being recorded"); }
  else if (s) {
    if (!s.game_running) { cls = "pill-idle"; label = tr("Waiting for THE FINALS"); }
    else if (s.recording) { cls = "pill-rec"; label = s.phase === "in_match" ? tr("Recording · in match") : s.live ? tr("Recording · between rounds") : tr("Recording"); }
    else { cls = "pill-ready"; label = s.phase === "menu" ? tr("Game detected · in menus") : tr("Game detected"); }
  }
  p.className = "pill " + cls;
  if (state.records) p.title = label;
  $(".label", p).textContent = label;
}

// ------------------------------------------------------------- navigation state machine
const nav = {
  gen: 0,
  cleanups: [],
  begin() {
    this.gen += 1;
    for (const fn of this.cleanups.splice(0)) {
      try { fn(); } catch {}
    }
    return this.gen;
  },
  isCurrent(g) { return g === this.gen; },
  onLeave(fn) { this.cleanups.push(fn); },
};

// ------------------------------------------------------------- routing
const ROUTES = [["#/settings", "settings"], ["#/ranked", "stats"], ["#/stats", "stats"], ["#/highlights", "highlights"], ["#/reel", "highlights"], ["#/layouts", "highlights"], ["#/videos", "videos"], ["#/community", "community"], ["#/matches", "matches"], ["#/import", "import"], ["#/game", "matches"]];
function route() {
  nav.begin();
  const h = location.hash || "#/";
  const at = ROUTES.find(([p]) => h.startsWith(p))?.[1] || "tonight";
  $$(".topbar [data-route]").forEach((a) => { const on = a.dataset.route === at; a.classList.toggle("active", on); if (on) a.setAttribute("aria-current", "page"); else a.removeAttribute("aria-current"); });
  importBar();
  const m = h.match(/^#\/game\/([^/?]+)/);
  if (m) return renderReport(decodeURIComponent(m[1]));
  if (at !== "highlights") state.hlBack = null;
  if (h.startsWith("#/layouts")) return renderLayouts(); // a step of making a reel
  if (h.startsWith("#/import")) return renderImport();
  switch (at) {
    case "settings": return renderSettings();
    case "stats": return renderStats(h.startsWith("#/ranked") ? "rank" : h.slice(8).replace(/[/?].*/, ""));
    case "matches": return renderMatches();
    case "highlights": return renderHighlights();
    case "videos": return renderVideos(decodeURIComponent(h.slice(9)));
    case "community": return renderCommunity(h.slice(12).replace(/[/?].*/, ""));
    default: return renderTonight();
  }
}
window.addEventListener("hashchange", () => { footage?.v.pause(); route(); });

// ------------------------------------------------------------- tonight
// Matches in play sessions: a break of three hours or more starts a new one.
const BREAK_MS = 3 * 3600e3;
const hhmm = (ms) => new Date(ms).toLocaleTimeString(i18n.locale(), { hour: "numeric", minute: "2-digit" });
function playSessions(list) {
  const out = [];
  for (const s of [...list].sort((a, b) => b.started_ms - a.started_ms)) {
    const g = out[out.length - 1], next = g?.[g.length - 1];
    if (next && next.started_ms - (s.ended_ms ?? s.started_ms) < BREAK_MS) g.push(s); else out.push([s]);
  }
  return out; // newest first, and so are the matches in each
}
// Won, lost, or null when the report doesn't know (still running, unread).
function won(s) {
  if (s.ranked?.placement) return s.ranked.placement === 1;
  return s.result === "victory" ? true : s.result === "out" || s.result === "defeat" ? false : null;
}
const plural = (n, one, many = one + "s") => `${fmt(n)} ${tr(n === 1 ? one : many)}`;
function sumUp(list) {
  const t = { n: list.length, won: 0, decided: 0, elims: 0, deaths: 0, assists: 0, revives: 0, rs: null };
  for (const s of list) {
    if (uncounted(s)) continue;
    const w = won(s); if (w != null) { t.decided++; if (w) t.won++; }
    for (const k of ["elims", "deaths", "assists", "revives"]) t[k] += s.totals[k] || 0;
    if (s.ranked?.total != null) t.rs = (t.rs ?? 0) + s.ranked.total;
  }
  return t;
}
// "Tonight" while the last match is fresh, otherwise the day it was. One that
// went on past midnight is "Last night": part of it was today.
function sessionName(g) {
  const last = g[0], first = g[g.length - 1], end = last.ended_ms ?? last.started_ms;
  const from = when(first.started_ms).day, d = from === tr("Yesterday") && when(last.started_ms).day === tr("Today") ? tr("Last night") : from;
  return { fresh: Date.now() - end < 8 * 3600e3, day: d, span: g.length > 1 ? `${hhmm(first.started_ms)} to ${hhmm(last.started_ms)}` : hhmm(first.started_ms) };
}
const rsInk = (v) => (v > 0 ? "var(--elim)" : v < 0 ? "var(--death)" : "var(--muted)");
const rsText = (v) => (v == null ? "" : `<b style="color:${rsInk(v)}">${signed(v)} RS</b>`);
// A match's picture, or its map's colour with the name when there is none.
function thumb(s, cls = "") {
  const look = mapLook(s.map, s.id);
  return `<span class="thumb ${cls} ${look?.img ? "" : "plain"}" style="${mapVars(look)}">${look?.img ? "" : `<i class="h">${esc(look?.title || tr("Unknown map"))}</i>`}</span>`;
}
const openGame = (el) => $$("[data-open]", el).forEach((b) => (b.onclick = (e) => { if (!e.target.closest(".del")) location.hash = "#/game/" + encodeURIComponent(b.dataset.open); }));

async function loadSessions() {
  try { state.sessions = (await invoke("list_sessions")) || []; } catch { state.sessions = []; }
  try { state.mapArt = (await invoke("map_art")) || {}; } catch { state.mapArt = {}; }
  return state.sessions;
}
// Matches you keep: cleaning up never takes their video. Only this app's own
// recordings can go, so only those can be kept.
const KEEP_WHY = "Keep this video: it isn't deleted to free up space", KEPT_WHY = "You keep this video. Click to let it go when space is needed";
const keepBtn = (on) => `${ico("pin", on ? "solid" : "")}${esc(tr(on ? "Video kept" : "Keep video"))}`;
const keptRoom = (list) => { const k = (list || []).filter((s) => s.kept && !s.footage_deleted); return { n: k.length, bytes: k.reduce((n, s) => n + s.footage_bytes, 0) }; };
async function keepMatch(id, on) {
  try { await invoke("keep_match", { id, on }); } catch (e) { toast(esc(e)); return false; }
  await loadSessions();
  const room = keptRoom(state.sessions), cap = state.status?.cap_gb ?? state.settings?.storage_cap_gb ?? 40;
  if (!on) toast("This video can be deleted again when space is needed.");
  else if (room.bytes > cap * 0.8e9) toast(`Kept. The videos you keep take ${gb(room.bytes)} of your ${cap} GB, so newer matches lose theirs sooner. <a class="btn small" href="#/settings">Storage limit</a>`, 12000);
  else toast("Kept. This video isn't deleted to free up space.");
  return true;
}
// Reports changed: redraw whichever list is showing.
async function refreshLists() {
  if (!$("#tonight") && !$("#matches")) return;
  await loadSessions();
  paintTonight(); paintMatches();
}

async function renderTonight() {
  const gen = nav.gen;
  setPage(`<div class="page wide">
    <div id="dash-banner"></div>
    <div id="dash-live"></div>
    <div id="tonight"></div>
    <div class="grid-2 recorder" ${state.records ? "" : "hidden"}>
      <div class="panel" id="dash-status"></div>
      <div class="panel" id="dash-storage"></div>
    </div>
    <section class="hubstrip"><div><h2>${esc(tr("Part of Versus Hub"))}</h2><p>${esc(tr("The home for esports communities and their tournaments."))}</p></div><button class="btn" id="open-hub">${ico("external-link")}${esc(tr("Open Versus Hub"))}</button></section>
  </div>`);
  $("#open-hub").onclick = () => invoke("open_hub").catch(() => {});
  updateDashboardLive();
  if (state.sessions) paintTonight();
  await Promise.all([loadSessions(), loadRanked()]);
  if (!nav.isCurrent(gen)) return;
  paintTonight();
}

function paintTonight() {
  const el = $("#tonight"); if (!el) return;
  const liveId = state.status?.live?.id;
  const done = (state.sessions || []).filter((s) => s.id !== liveId);
  const reel = done.length ? nightOf(playSessions(done)[0]) : null, making = !!state.exporting?.night;
  const key = JSON.stringify([done, Object.keys(state.mapArt || {}), state.ranked?.length, reel, making, i18n.locale()]);
  if (el._key === key) return; el._key = key;
  if (!done.length) {
    el.innerHTML = `<div class="empty">${ico("gamepad-2", "big")}<h2>${esc(tr("No matches yet"))}</h2>${esc(tr("Play THE FINALS with VSHUB Clips running and your matches show up here."))}<p>${esc(tr("Have videos of older matches?"))} <a class="st-link" href="#/import">${esc(tr("Import them"))}</a></p></div>`;
    return;
  }
  const g = playSessions(done)[0], t = sumUp(g), name = sessionName(g), last = g[0], look = mapLook(last.map, last.id);
  const head = name.fresh
    ? tr("{n} this session", { n: plural(t.n, "match", "matches") })
    : tr("{n}, {day}", { n: plural(t.n, "match", "matches"), day: name.day });
  const best = bestOf(g), len = best.reduce((n, m) => n + momentMs(m), 0), recap = recapOf(g, done);
  const heroSub = making
    ? tr("Your reel of the night is being made. You can go on using the app.")
    : reel
      ? tr("Your reel of the night is ready.")
      : best.length
        ? tr("A reel of your best {n} is ready, {len} long.", { n: best.length === 1 ? tr("moment") : tr("{n} moments", { n: best.length }), len: clock(len) })
        : tr("Open one, find the moment and press C to cut a clip.");
  el.innerHTML = `<div class="tn-top">
      <section class="hero ${look?.img ? "" : "plain"}" style="${mapVars(look)}">
        <div><h1>${esc(head)}</h1><p>${esc(heroSub)}</p></div>
        <div class="row">${making ? "" : reel ? `<a class="btn primary" href="${videoLink(reel)}">${ico("play")}${esc(tr("Watch your reel"))}</a>` : best.length ? `<button class="btn primary" id="tn-reel">${ico("clapperboard")}${esc(tr("Open the reel"))}</button>` : ""}<button class="btn${!making && (best.length || reel) ? "" : " primary"}" data-open="${esc(last.id)}">${ico("play")}${esc(tr("Open last match"))}</button><a class="btn" href="#/matches">${ico("swords")}${esc(tr("All matches"))}</a></div>
      </section>
      ${rankCard(g, t, !!recap)}
    </div>
    ${recap ? recapPart(recap, name.fresh) : ""}
    <h2 class="sect">${esc(tr(name.fresh ? "This session's matches" : "Your last session"))}</h2>
    <div class="cards">${g.map((s) => `<button class="mcard" data-open="${esc(s.id)}">${thumb(s, "big")}
      <span class="mc-b"><span class="mc-t"><b>${esc(mapLook(s.map, s.id)?.title || tr("Unknown map"))}</b>${rsText(s.ranked?.total)}</span>
      <span class="sub">${s.private ? esc(tr("Private Match")) : modeName(s)}, ${hhmm(s.started_ms)}</span>
      <span class="mc-r">${resultBadge(s)}<span>${esc(plural(s.totals.elims, "elim"))}, ${esc(plural(s.totals.deaths, "death"))}</span></span></span></button>`).join("")}</div>`;
  openGame(el); wireRecap(el, recap);
  if ($("#tn-reel")) $("#tn-reel").onclick = () => openReelOf(g, tr("Best of {name}", { name: name.fresh ? tr("this session") : name.day }));
}

// The yellow card: what the session did to your rank, or how it went.
// With the recap below, which has K/D and wins over the matches it can compare,
// this one only counts: the same number twice, over other matches, looks wrong.
function rankCard(g, t, recap) {
  const rs = currentRs(), r = rs == null ? null : rankAt(rs);
  const top = t.rs != null ? [`${signed(t.rs)} RS`, r ? tr("You're at {rank}", { rank: r.name }) : tr("Ranked this session")] : r ? [r.name, `${fmt(rs)} RS`] : recap ? [plural(t.elims, "elim"), tr("This session")] : [kd(t.elims, t.deaths), tr("K/D this session")];
  const count = (k) => [fmt(t[k]), tr(t[k] === 1 ? k.slice(0, -1) : k)];
  const three = !recap ? [[tr("{w} of {d}", { w: t.won, d: t.decided }), tr("won")], [kd(t.elims, t.deaths), tr("K/D")], count("revives")] : (t.rs != null || r ? ["elims", "deaths", "assists"] : ["deaths", "assists", "revives"]).map(count);
  const ids = new Set(g.map((s) => s.id));
  const pts = (state.ranked || []).filter((e) => ids.has(e.id));
  const vals = pts.length ? [pts[0].rs_before, ...pts.map(rsAfter)].filter((v) => v != null) : [];
  let chart = "";
  if (vals.length > 1) {
    const lo = Math.min(...vals), hi = Math.max(...vals), y = (v) => 88 - ((v - lo) / (hi - lo || 1)) * 80, x = (i) => 6 + (i / (vals.length - 1)) * 288;
    chart = `<svg viewBox="0 0 300 96" role="img" aria-label="${esc(tr("Rank score this session"))}"><path d="${vals.map((v, i) => `${i ? "L" : "M"}${x(i).toFixed(1)} ${y(v).toFixed(1)}`).join("")}" fill="none" stroke="var(--card-line)" stroke-width="5" stroke-linejoin="round" stroke-linecap="round"/></svg>`;
  }
  return `<section class="rankcard"><div><h1>${esc(top[0])}</h1><div>${esc(top[1])}</div></div>${chart}
    <div class="rc-n">${three.map(([n, of]) => `<div><b>${n}</b>${esc(of)}</div>`).join("")}</div>
    <a class="btn" href="#/stats">${ico("chart-column")}${esc(tr("See your stats"))}</a></section>`;
}

// ------------------------------------------------------------- matches
async function renderMatches() {
  const gen = nav.gen;
  setPage(`<div class="page wide"><div class="ma-top"><div><h1>${esc(tr("Every match you've played"))}</h1><p class="sub lead">${esc(tr("Grouped by session, newest first"))}</p></div><span id="ma-src"></span>${importLink()}</div><div id="matches"></div></div>`);
  if (state.sessions) paintMatches();
  await loadSessions();
  if (!nav.isCurrent(gen)) return;
  paintMatches();
}
function paintMatches() {
  const el = $("#matches"); if (!el) return;
  const liveId = state.status?.live?.id;
  if (!state.sessions) return;
  const src = anyVideo(state.sessions) ? state.maFrom || "" : "", list = state.sessions.filter(fromSource(src));
  if (anyVideo(state.sessions)) { $("#ma-src").innerHTML = sourceSelect("ma-from", src); $("#ma-from").onchange = (e) => { state.maFrom = e.target.value; paintMatches(); $("#ma-from")?.focus(); }; } else $("#ma-src").innerHTML = "";
  const key = JSON.stringify([list, Object.keys(state.mapArt || {}), liveId, i18n.locale()]);
  if (el._key === key) return;
  const cap = el._key ? Motion.capture(el) : null;
  el._key = key;
  if (!list.length) { el.innerHTML = `<div class="empty">${esc(state.sessions.length ? tr("No matches from there.") : tr("No matches yet. Play with VSHUB Clips running, or import videos you already have."))}</div>`; return; }
  el.innerHTML = playSessions(list).map((g) => {
    const t = sumUp(g), n = sessionName(g);
    return `<section class="night"><div class="night-h"><h2>${esc(n.day)}</h2><span class="sub">${n.span}</span>${rsText(t.rs)}<span class="sub">${g.every(uncounted) ? esc(tr("Not in your stats")) : `${esc(tr("{w} of {d} won", { w: t.won, d: t.decided }))}, ${kd(t.elims, t.deaths)} K/D`}</span></div>
      ${g.map((s) => { const live = s.id === liveId, dur = s.ended_ms ? clock(s.ended_ms - s.started_ms) : "";
        return `<div class="mrow" role="link" tabindex="0" data-fk="${esc(s.id)}" data-open="${esc(s.id)}">${thumb(s)}
          <span class="mr-n"><b>${esc(mapLook(s.map, s.id)?.title || tr("Unknown map"))}</b><small>${modeOnly(s)}</small>${videoTag(s)}</span>
          <span class="mr-r">${resultBadge(s, live)}</span>
          <span class="mr-s">${esc(plural(s.totals.elims, "elim"))}, ${esc(plural(s.totals.deaths, "death"))}, ${esc(plural(s.totals.assists, "assist"))}</span>
          <span class="mr-rs">${rsText(s.ranked?.total)}</span>
          <span class="mr-w">${hhmm(s.started_ms)}<small>${s.footage_deleted ? esc(tr(s.video ? "video is gone" : "video expired")) : dur}</small></span>
          ${!state.records ? "" : s.video || s.footage_deleted || live ? `<span class="keep-gap"></span>` : `<button class="icon-btn keep${s.kept ? " on" : ""}" aria-pressed="${!!s.kept}" title="${esc(tr(s.kept ? KEPT_WHY : KEEP_WHY))}" aria-label="${esc(tr("Keep this video"))}">${ico("pin", s.kept ? "solid" : "")}</button>`}
          ${state.records ? `<button class="icon-btn del" title="${esc(tr(s.video ? "Take it out of your matches" : "Delete this match"))}" aria-label="${esc(tr(s.video ? "Take it out of your matches" : "Delete this match"))}">${ico(s.video ? "x" : "trash-2")}</button>` : ""}</div>`; }).join("")}</section>`;
  }).join("");
  Motion.flip(cap);
  openGame(el);
  $$(".mrow", el).forEach((row) => {
    row.onkeydown = (e) => { if (e.key === "Enter" && e.target === row) row.click(); };
    const keep = $(".keep", row);
    if (keep) keep.onclick = async (e) => {
      e.stopPropagation();
      if (await keepMatch(row.dataset.open, !keep.classList.contains("on"))) { paintMatches(); $(`.mrow[data-open="${CSS.escape(row.dataset.open)}"] .keep`)?.focus(); }
    };
    const del = $(".del", row);
    if (del) del.onclick = async (e) => {
      e.stopPropagation();
      const video = state.sessions?.find((s) => s.id === row.dataset.open)?.video;
      if (video) {
        try { state.old = await invoke("place_old_video", { id: video.id, to: "clip" }); toast(`Out of your matches and stats. Its highlights stay. <a class="btn small" href="#/import">Undo it in Import</a>`); } catch (err) { toast(esc(err)); }
        refreshLists(); return;
      }
      if (!(await confirmModal({ title: tr("Delete match?"), message: tr("Delete this match's report and footage? This can't be undone."), confirmLabel: tr("Delete"), danger: true }))) return;
      try { await invoke("delete_session", { id: row.dataset.open }); } catch (err) { toast(esc(err)); }
      refreshLists();
    };
  });
}

// ------------------------------------------------------------- highlights, community
async function renderHighlights() {
  const gen = nav.gen;
  const back = state.hlBack; state.hlBack = null;
  if (!back) state.reelStep = 0;
  setPage(`<div class="page wide hl" id="clips-page"><div class="hl-main"><div id="moments"></div></div>${reelPanel()}${clipBox}</div>`);
  wireClipBox();
  wireReel();
  // Back from the layouts, the page is where it was left.
  $("#rl-edit").onclick = () => { state.hlBack = { top: document.querySelector("main").scrollTop, all: paintMoments.all }; };
  await loadSessions();
  if (!nav.isCurrent(gen)) return;
  if (state.hlFrom && (!state.old || !back)) { state.oldNew = false; await loadOld(); if (!nav.isCurrent(gen)) return; }
  paintMoments(back?.all);
  if (back && $("#clips-page")) document.querySelector("main").scrollTop = back.top;
}
// The best moments of recent matches, the newest play session first.
function paintMoments(all = false) {
  paintMoments.all = all; paintMoments.again = () => paintMoments(all);
  const el = $("#moments"); if (!el) return;
  if (state.hlFrom === "old") return paintOld(el, all);
  // Only the weapons these moments have, and only when there's a choice.
  const mine = (state.sessions || []).filter((s) => !s.video);
  const time = new Map();
  for (const m of momentsOf(mine)) for (const w of new Set((m.weapons || []).filter(Boolean))) time.set(w, (time.get(w) || 0) + momentMs(m));
  const arms = [...time].sort((a, b) => b[1] - a[1]);
  if (!time.has(state.arm)) state.arm = "";
  const baseMine = withWeapon(mine, state.arm);
  const usedCount = momentsOf(baseMine).filter((m) => usedIn(momentItem(m).key).length > 0).length;
  const filteredMine = filterUnused(baseMine);
  const groups = playSessions(filteredMine).filter((g) => momentsOf(g).length);
  const emptyHidden = !groups.length && state.hideUsed && usedCount > 0;
  if (!groups.length && !emptyHidden) { el.innerHTML = `<div class="clips-h"><div><h1>${esc(tr("Highlights"))}</h1><p>${esc(tr("Your best moments show up here after a match: multiple elims, team wipes, paybacks and wins. With your microphone in the recording, also when you laugh or shout."))}</p></div>${importLink()}</div>${hlControlsRow(usedCount)}`; wireHlControls(el, all); return; }
  const shown = groups.slice(0, all ? groups.length : 2);
  const armHtml = arms.length > 1 ? `<select id="mo-arm" aria-label="${esc(tr("Weapon"))}"><option value="">${esc(tr("Every weapon"))}</option>${arms.map(([w, ms]) => `<option value="${esc(w)}" ${w === state.arm ? "selected" : ""}>${esc(w)}, ${clock(ms)}</option>`).join("")}</select>` : "";
  el.innerHTML = `<div class="clips-h"><div><h1>${esc(tr("Highlights"))}</h1><p>${esc(tr("Click the ones you want in your reel."))}</p></div>${importLink()}</div>${hlControlsRow(usedCount, armHtml)}`
    + (state.arm && momentsOf(filteredMine).length ? weaponVideoBar(filteredMine, state.arm) : "")
    + (emptyHidden ? `<div class="empty"><p>${esc(tr("All highlights here are already used in videos."))}</p><button type="button" class="btn small" id="mo-show-used">${esc(tr("Show used highlights"))}</button></div>` : "")
    + shown.map((g, i) => {
      const ms = momentsOf(g), keys = [...new Set(ms.map((m) => momentItem(m).key))], bestN = bestOf(g).length;
      return `<section class="night" data-g="${i}"><div class="night-h"><h2>${esc(sessionName(g).day)}</h2><span class="sub">${esc(plural(ms.length, "moment"))}</span><div class="night-acts">${bestN > 1 && bestN < keys.length ? `<button class="btn small ghost" data-best="${i}">${ico("sparkles")}${esc(tr("Pick the best {n}", { n: bestN }))}</button>` : ""}${keys.length ? `<button type="button" class="btn small ghost" data-all="${i}" data-keys="${esc(keys.join("\n"))}">${ico("list-plus")}${esc(tr("Add all {n}", { n: keys.length }))}</button>` : ""}</div></div><div class="clip-grid"></div></section>`;
    }).join("")
    + (groups.length > shown.length ? `<div class="row more"><button class="btn" id="mo-more">${ico("chevron-down")}${esc(tr("Show older moments"))}</button></div>` : "");
  if (state.arm && momentsOf(filteredMine).length) wireWeaponVideoBar(el, filteredMine, state.arm, () => paintMoments(all));
  shown.forEach((g, i) => {
    const ms = momentsOf(g);
    momentGrid($(`[data-g="${i}"] .clip-grid`, el), ms.sort((a, b) => b.score - a.score));
    const best = $(`[data-best="${i}"]`, el); if (best) best.onclick = () => openReelOf(g, tr("Best of {name}", { name: sessionName(g).day }));
    const addAll = $(`[data-all="${i}"]`, el); if (addAll) addAll.onclick = () => addGroupToReel(ms, sessionName(g).day);
  });
  markPicks();
  wireHlControls(el, all);
  if ($("#mo-show-used")) $("#mo-show-used").onclick = () => { state.hideUsed = false; paintMoments(all); };
  if ($("#mo-arm")) $("#mo-arm").onchange = (e) => { state.arm = e.target.value; paintMoments(all); $("#mo-arm")?.focus(); };
  if ($("#mo-more")) $("#mo-more").onclick = () => paintMoments(true);
}
// The first of these moments, and the rest on request.
function momentGrid(grid, list) {
  const draw = (n) => {
    grid.innerHTML = list.slice(0, n).map(momentCard).join("") + (list.length > n ? `<button class="ccard mo-all">${esc(plural(list.length - n, "more moment"))}</button>` : "");
    wirePicks(grid, list.slice(0, n).map(momentItem), (k) => watchMoment(list[k]));
    const b = $(".mo-all", grid); if (b) b.onclick = () => draw(list.length);
  };
  draw(list.length > 8 ? 7 : 8);
}
// Community view is implemented in ui/community.js.

function updateDashboardLive() {
  if (!$("#dash-status")) return;
  const s = state.status;
  const banner = [];
  if (!state.records && state.recorder === false) banner.push(`<div class="banner err">${ico("triangle-alert")}<div><b>Finals Replay was closed, so your matches aren't being recorded.</b> <span class="sub">VSHUB Clips can take over. It restarts to do that.</span></div><span class="spacer"></span><button class="btn primary" id="take-over">${ico("video")}Record with VSHUB Clips</button></div>`);
  if (s?.player_name_missing) banner.push(`<div class="banner">${ico("user-pen")}<div><b>${esc(tr("Set your in-game name."))}</b></div><span class="spacer"></span><a class="btn primary" href="#/settings">${ico("settings")}${esc(tr("Open settings"))}</a></div>`);
  if (s && !s.ocr_ok) banner.push(`<div class="banner err">${ico("triangle-alert")}<div><b>${esc(tr("Text recognition unavailable."))}</b> <span class="sub">${esc(tr("Install the English language pack in Windows."))}</span></div></div>`);
  if (s?.profile_warning) banner.push(`<div class="banner err">${ico("triangle-alert")}<div>${esc(s.profile_warning)}</div></div>`);
  $("#dash-banner").innerHTML = banner.join("");
  if ($("#take-over")) $("#take-over").onclick = () => invoke("restart_app").catch((e) => toast(esc(e)));

  // Laid out like the Storage card beside it: heading, the state in big type,
  // a three-step track where the meter is, and one plain-language line.
  const stalled = !!(s?.capturing && s.last_frame_age_ms >= 10000);
  const capOk = !!(s?.capturing && !stalled);
  let icon = "", title, note, warn = false;
  if (!s) { title = tr("Starting up"); note = tr("Connecting to the recorder…"); }
  else if (!s.game_running) { title = tr("Waiting for THE FINALS"); note = tr("Launch the game and recording starts by itself."); }
  else if (stalled) { icon = "warn"; title = tr("No picture"); note = tr("No frames from the game. Is it minimised?"); warn = true; }
  else if (!s.capturing) { title = tr("Game found"); note = tr("Starting capture…"); }
  else if (s.recording) {
    icon = "rec"; title = s.live ? tr("Recording your game") : tr("Recording");
    const lv = s.live;
    note = lv ? [tr(lv.mode || (lv.tournament ? "Tournament" : "Match")), new Date(lv.started_ms).toLocaleTimeString(i18n.locale(), { hour: "numeric", minute: "2-digit" }), lv.matches?.length > 1 ? tr("round {n}", { n: lv.matches.length }) : ""].filter(Boolean).join(" · ") : tr("Saving footage in the background.");
  } else { icon = "ready"; title = tr("Ready"); note = tr("Recording starts when a match begins."); }
  if (s?.engine_fallback) { note = tr("Hardware engine unavailable, using Standard."); warn = true; }
  if (s?.overhead_measuring) { icon = "warn"; title = tr("Measuring overhead"); note = `${s.overhead_test}.`; }
  // A game of a mode left out in settings: found, but not recorded.
  const skipped = s?.skipped_mode && !s?.overhead_measuring ? s.skipped_mode : null;
  if (skipped) { icon = ""; title = tr("Not recording"); note = tr("{mode} isn't recorded", { mode: skipped }); }
  const step = (label, on, bad) => `<div class="st-step ${on ? "on" : ""} ${bad ? "bad" : ""}"><i></i><span>${esc(tr(label))}</span></div>`;
  const lastFrame = tr(capOk ? "receiving frames" : stalled ? "no frames (game minimised?)" : "not capturing");
  const nerr = s?.errors?.length || 0;
  $("#dash-status").innerHTML = `
    <div class="st-head"><h2>${esc(tr("Status"))}</h2>
      <button class="st-more ${state.statusMore ? "open" : ""}" title="${esc(tr("Details"))}" aria-label="${esc(tr("Details"))}" aria-expanded="${!!state.statusMore}">
        ${ico("info")}
        ${nerr ? `<b class="st-badge">${nerr}</b>` : ""}
      </button></div>
    <div class="st-main"><span class="st-dot ${icon}"></span><span class="st-title">${esc(title)}</span></div>
    <div class="st-track">${step("Game", !!s?.game_running)}${step("Capture", capOk, stalled)}${step(skipped ? "Not recorded" : "Recording", !!s?.recording)}</div>
    <div class="note st-note ${warn ? "warn" : ""}">${esc(note)}${skipped ? ` · <a href="#/settings" class="st-link">${esc(tr("Change"))}</a>` : ""}</div>
    <div class="st-pop ${state.statusMore ? "open" : ""}">
      <div class="kv">
        <span>${esc(tr("Capture"))}</span><b>${esc(lastFrame)}</b>
        <span>${esc(tr("Text recognition"))}</span><b>${s ? (s.ocr_ok ? tr("{ms} ms per region", { ms: s.ocr_ms.toFixed(0) }) : tr("unavailable")) : "—"}</b>
        ${s?.perf ? `<span>${esc(tr("Encoder"))}</span><b title="${esc(perfTitle(s.perf))}">${esc(perfLine(s))}</b>` : ""}
        ${s?.diagnostics ? `<span>${esc(tr("Diagnostics"))}</span><b>${esc(tr("saving tuning captures"))}</b>` : ""}
      </div>
      ${nerr ? `<div class="st-warns">${s.errors.map(esc).join("<br>")}</div>` : ""}
    </div>`;
  $("#dash-status .st-more").onclick = (e) => { e.stopPropagation(); state.statusMore = !state.statusMore; updateDashboardLive(); };
  $("#dash-status .st-pop").onclick = (e) => e.stopPropagation();
  if (!state.statusPopWired) {
    state.statusPopWired = true;
    document.addEventListener("click", () => { if (state.statusMore) { state.statusMore = false; updateDashboardLive(); } });
    document.addEventListener("keydown", (e) => { if (e.key === "Escape" && state.statusMore) { state.statusMore = false; updateDashboardLive(); } });
  }

  const used = s?.footage_gb ?? 0, cap = s?.cap_gb ?? state.settings?.storage_cap_gb ?? 40;
  const q = state.settings?.quality ?? "low";
  const perHour = gbPerHour(q, state.settings?.av1);
  $("#dash-storage").innerHTML = `<h2>${esc(tr("Storage"))}</h2>
    <div class="row"><span class="num" style="font-size:20px;font-weight:650">${gb(used * 1e9)}</span><span class="sub">${esc(tr("of {cap} GB", { cap }))}</span></div>
    <div class="meter"><div style="width:${Math.min(100, (used / cap) * 100).toFixed(1)}%"></div></div>
    <div class="note" style="margin-top:10px">${esc(tr("≈ {h} h of footage at {q} quality", { h: Math.max(0, Math.floor(cap / perHour)), q }))}</div>`;

  const live = s?.skipped_mode ? null : s?.live;
  $("#dash-live").innerHTML = live ? `<div class="panel">
      <div class="row"><h2 style="margin:0">${esc(tr("Current game"))}</h2><span class="badge live">${esc(tr("Live"))}</span><span class="sub">${modeLabel(live)} · ${when(live.started_ms).time}</span><span class="spacer"></span>
        <button class="btn small" id="btn-bookmark" title="${esc(tr("Bookmark now"))}">${ico("bookmark")}${esc(tr("Bookmark now"))}</button>
        <button class="btn small" id="btn-finish" title="${esc(tr("End game now"))}">${ico("flag")}${esc(tr("End game now"))}</button></div>
      <div class="live-rounds">${live.matches.map((m, i) => `<div class="live-round ${!m.ended ? "current" : ""}">
          <div class="t">${esc(m.label)}${!m.ended ? ` · ${esc(tr("playing"))}` : ""}</div>
          <div class="statline"><span class="e"><b>${m.stats.elims}</b>E</span><span class="d"><b>${m.stats.deaths}</b>D</span><span><b>${m.stats.assists}</b>A</span><span><b>${m.stats.revives}</b>R</span></div>
          <div class="note" style="margin-top:4px">${m.stats.team_cash != null ? `${esc(tr("Team"))} ${money(m.stats.team_cash)}` : ""}</div>
        </div>`).join("") || `<div class="note">${esc(tr("Waiting for the first round to start…"))}</div>`}</div>
      ${live.recent.length ? `<div class="feed">${live.recent.map(([t, k, d]) => `<div><span class="num">${when(t).time}</span> · ${k === "elim" ? `<span style="color:var(--elim)">${esc(tr("Elim"))}</span>` : k === "death" ? `<span style="color:var(--death)">${esc(tr("Death"))}</span>` : esc(tr("Bookmark"))}${d ? " · " + esc(d) : ""}</div>`).join("")}</div>` : ""}
    </div>` : "";
  const fin = $("#btn-finish"); if (fin) fin.onclick = () => { invoke("finish_session"); toast(tr("Ending the game and building the report…")); };
  const bm = $("#btn-bookmark"); if (bm) bm.onclick = () => { invoke("add_live_bookmark"); toast(tr("Bookmark added")); };
}

// Map identity for the games list: the name as the loading screen shows it, the
// loading screen's block colour (read after each game; the ones below are for
// maps not seen yet), and a picture: one the player put in the map's folder, or
// the one that comes with the app.
const MAP_TITLE = { "Nozomi Citadel": "Nozomi/Citadel", "Kyoto 1568": "Kyoto" };
const MAP_COLOUR = { "Bernal": [25, 145, 58], "Fangwai City": [186, 23, 68], "Kyoto 1568": [186, 23, 68], "Galaxy Estates": [214, 127, 35], "Las Vegas Stadium": [186, 23, 68], "Monaco": [223, 179, 56], "Nozomi Citadel": [165, 99, 196], "Seoul": [47, 156, 189], "Starlight Hollow": [186, 23, 68], "SYS$HORIZON": [161, 90, 194] };
// The game's own art, by Embark Studios.
const MAP_PICTURE = {
  "Bernal": "img/maps/bernal.webp",
  "Fangwai City": "img/maps/fangwai-city.webp",
  "Fortune Stadium": "img/maps/fortune-stadium.webp",
  "Galaxy Estates": "img/maps/galaxy-estates.webp",
  "Kyoto 1568": "img/maps/kyoto-1568.webp",
  "Las Vegas": "img/maps/las-vegas.webp",
  "Las Vegas Stadium": "img/maps/las-vegas-stadium.webp",
  "Monaco": "img/maps/monaco.webp",
  "Nozomi Citadel": "img/maps/nozomi-citadel.webp",
  "PEACE Center": "img/maps/peace-center.webp",
  "SYS$HORIZON": "img/maps/sys-horizon.webp",
  "Seoul": "img/maps/seoul.webp",
  "Skyway Stadium": "img/maps/skyway-stadium.webp",
  "Starlight Hollow": "img/maps/starlight-hollow.webp",
};
const BLUE = [56, 34, 255]; // a map whose colour isn't known yet
function mapLook(map, seed = "") {
  if (!map) return null;
  const art = state.mapArt?.[map];
  const rgb = art?.colour || MAP_COLOUR[map] || BLUE;
  let img = MAP_PICTURE[map] || null;
  if (art?.images?.length) {
    // Different games of a map show different stills (time of day, weather).
    let h = 0; for (const ch of seed) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
    img = fileSrc(art.images[h % art.images.length]);
  }
  return { title: MAP_TITLE[map] || map, rgb, img };
}

// CSS variables for a map's colour and still (see .styled / .has-art).
function mapVars(look) {
  if (!look) return "";
  return `${look.rgb ? `--mc:rgb(${look.rgb.join(",")});` : ""}${look.img ? `--art:url('${look.img.replace(/'/g, "%27")}');` : ""}`;
}

// The player takes the footage's own shape (ultrawide, 16:10, 4:3...).
function setVideoAspect(v) {
  if (!v?.videoWidth || !v.videoHeight) return;
  const a = Math.min(4, Math.max(1.2, v.videoWidth / v.videoHeight));
  const root = document.documentElement;
  if (Math.abs((parseFloat(root.style.getPropertyValue("--va")) || 16 / 9) - a) < 0.01) return;
  const go = () => root.style.setProperty("--va", a.toFixed(4));
  if ($("#player")) Motion.layout(["#player"], go, ["#player"]); else go();
}

// ------------------------------------------------------------- report
let footage = null;
// Jumping to an event starts this long before it (Settings > Jump lead-in).
const LEAD = () => Math.round((state.settings?.lead_in_s ?? 5) * 1000);
const ICON = {
  play: ico("play", "solid"), pause: ico("pause", "solid"), prev: ico("skip-back", "solid"), next: ico("skip-forward", "solid"),
  plus: ico("plus"), fs: ico("maximize"), fsExit: ico("minimize"), clip: ico("scissors"), mark: ico("bookmark", "solid"), pencil: ico("pencil"),
  vol: (lvl) => ico(lvl === 0 ? "volume-x" : lvl > 1 ? "volume-2" : "volume-1"),
};

// Fullscreen the replay stage (video + timeline + controls). The Tauri window
// goes fullscreen too, so it covers the whole monitor.
async function toggleFullscreen() {
  const stage = document.querySelector(".stage"); if (!stage) return;
  const win = T?.window?.getCurrentWindow?.();
  if (!document.fullscreenElement) {
    try { await stage.requestFullscreen(); } catch {}
    try { await win?.setFullscreen(true); } catch {}
  } else {
    try { await document.exitFullscreen(); } catch {}
    try { await win?.setFullscreen(false); } catch {}
  }
}
document.addEventListener("fullscreenchange", () => {
  Motion.anim(document.querySelector(".stage"), [{ opacity: 0.55, transform: "scale(.985)" }, { opacity: 1, transform: "none" }], { duration: Motion.dur("slow") });
  const fs = document.querySelector("#b-fs"); if (fs) fs.innerHTML = document.fullscreenElement ? ICON.fsExit : ICON.fs;
  if (!document.fullscreenElement) { try { T?.window?.getCurrentWindow?.().setFullscreen(false); } catch {} }
});
// Bring a row into view inside its own list only: scrollIntoView also
// scrolls the page and every scrolling parent under the user.
function revealIn(list, row) {
  if (!list || !row) return;
  const lr = list.getBoundingClientRect(), rr = row.getBoundingClientRect();
  if (rr.top < lr.top) list.scrollTop -= lr.top - rr.top;
  else if (rr.bottom > lr.bottom) list.scrollTop += rr.bottom - lr.bottom;
}
function closeWhoPop() { const p = document.getElementById("who-pop"); if (p) p.parentNode.removeChild(p); }
function teardownReport() {
  closeWhoPop();
  if (footage) { footage.destroy(); footage = null; }
  const st = state.report?._stash; if (st) { st.footage.destroy(); state.report._stash = null; }
  document.onkeydown = null;
}

class Footage {
  constructor(video, chunks, onTime, onGap) {
    this.v = video;
    this.chunks = chunks.filter((c) => c.exists).sort((a, b) => a.start_ms - b.start_ms);
    this.cur = -1; this.pending = null; this.onTime = onTime; this.onGap = onGap; this.wantPlay = false;
    this._h = {
      meta: () => { setVideoAspect(this.v); if (this.pending != null) { this.v.currentTime = Math.max(0, this.pending / 1000); this.pending = null; } if (this.wantPlay) this.v.play().catch(() => {}); },
      time: () => this.onTime(this.abs()),
      ended: () => this.next(),
      error: () => { this.onGap("This footage file couldn't be played."); },
    };
    if (!video._shown) {
      video.style.opacity = "0";
      const show = () => { video.removeEventListener("seeked", show); video.removeEventListener("loadeddata", show); video._shown = true; video.style.opacity = ""; Motion.anim(video, [{ opacity: 0 }, { opacity: 1 }], { duration: Motion.dur() }); };
      video.addEventListener("seeked", show); video.addEventListener("loadeddata", show);
      setTimeout(show, 3000);
    }
    video.addEventListener("loadedmetadata", this._h.meta);
    video.addEventListener("timeupdate", this._h.time);
    video.addEventListener("ended", this._h.ended);
    video.addEventListener("error", this._h.error);
    this.raf = () => { if (!this.v.paused) this.onTime(this.abs()); this._r = requestAnimationFrame(this.raf); };
    this._r = requestAnimationFrame(this.raf);
  }
  destroy() {
    cancelAnimationFrame(this._r); this._hold?.remove(); this._hold = null;
    this.v.pause();
    this.v.removeAttribute("src"); this.v.load();
  }
  // While another file loads, its video still says 0: the time it's going to.
  abs() { return this.cur < 0 ? null : this.chunks[this.cur].start_ms + (this.pending ?? this.v.currentTime * 1000); }
  span() { return this.chunks.length ? [this.chunks[0].start_ms, this.chunks[this.chunks.length - 1].end_ms] : null; }
  // Moving to another file blanks a <video> until the new one decodes: a
  // still of the current frame covers it until then.
  hold() {
    const v = this.v;
    if (v.readyState < 2 || !v.videoWidth || !v.parentNode) return;
    this.unhold();
    const c = document.createElement("canvas");
    c.width = v.videoWidth; c.height = v.videoHeight; c.className = "hold";
    try { c.getContext("2d").drawImage(v, 0, 0); } catch { return; }
    v.after(c); this._hold = c;
    // Every file switch ends in a seek (to the offset, even 0): its frame is decoded by "seeked".
    const done = () => { v.removeEventListener("seeked", done); if (this._hold === c) this.unhold(); };
    v.addEventListener("seeked", done);
    clearTimeout(this._holdT); this._holdT = setTimeout(done, 2000);
  }
  // The still fades out over the new frame rather than cutting to it.
  unhold() {
    const c = this._hold; if (!c) return;
    this._hold = null;
    const a = Motion.anim(c, [{ opacity: 1 }, { opacity: 0 }], { duration: Motion.dur("fast"), fill: "forwards" });
    if (a) a.finished.then(() => c.remove(), () => c.remove()); else c.remove();
  }
  load(i, offsetMs, play) {
    this.wantPlay = play;
    if (i !== this.cur) {
      if (this.cur >= 0) this.hold();
      this.cur = i; this.pending = offsetMs;
      this.v.src = fileSrc(this.chunks[i].path);
    } else if (this.v.readyState < 1) {
      // Still loading this file: seek once it's ready.
      this.pending = offsetMs;
    } else {
      this.v.currentTime = Math.max(0, offsetMs / 1000);
      if (play) this.v.play().catch(() => {});
    }
    this.onGap(null);
  }
  seek(abs, play = !this.v.paused) {
    if (!this.chunks.length) { this.onGap("No footage for this game."); return; }
    let i = this.chunks.findIndex((c) => abs >= c.start_ms && abs < c.end_ms);
    if (i < 0) {
      i = this.chunks.findIndex((c) => c.start_ms > abs);
      if (i < 0) { this.onGap("No footage at this point (after the recording ended)."); return; }
      abs = this.chunks[i].start_ms;
    }
    this.load(i, abs - this.chunks[i].start_ms, play);
  }
  next() {
    if (this.cur + 1 < this.chunks.length) this.load(this.cur + 1, 0, true);
  }
  toggle() { if (this.cur < 0) return; this.v.paused ? this.v.play().catch(() => {}) : this.v.pause(); }
}

// ------------------------------------------------------------- clip tool
// Picks a part of the game and saves it as its own video: a zoomed strip
// under the timeline with a handle at each end. r.clip holds the choice, so
// it survives the page being redrawn.
const CLIP_MIN = 500, CLIP_BEFORE = 5000, CLIP_AFTER = 15000;
// Footage between two moments, in ms: time spent in menus isn't recorded.
const footageMs = (chunks, a, b) => chunks.reduce((n, c) => n + (c.exists ? Math.max(0, Math.min(b, c.end_ms) - Math.max(a, c.start_ms)) : 0), 0);
const seconds = (ms) => (ms < 60000 ? `${(ms / 1000).toFixed(1)} s` : `${clock(ms)}`);
// The strip shows the clip with room to grow on both sides.
function clipWindow(c, [lo, hi]) {
  const len = c.out - c.in, w = Math.min(hi - lo, Math.max(60000, len * 2)), mid = (c.in + c.out) / 2;
  const from = Math.max(lo, Math.min(hi - w, mid - w / 2));
  return [from, from + w];
}
const CLIP_BTN = () => `${ico("save")}${clipLabel()}`;
function clipLabel() {
  const x = state.exporting;
  return x?.clip ? `Saving ${Math.round(x.p * 100)}%` : "Save clip";
}
function makeClipTool(r, { origin, pct, items }) {
  const s = r.view.session, chunks = r.view.chunks.filter((c) => c.exists).sort((a, b) => a.start_ms - b.start_ms);
  const span = chunks.length ? [chunks[0].start_ms, chunks[chunks.length - 1].end_ms] : null;
  const box = () => $("#clip");
  let win = null, preview = false;
  const x = (t) => Math.max(0, Math.min(100, ((t - win[0]) / (win[1] - win[0])) * 100));
  const clamp = (t) => Math.max(span[0], Math.min(span[1], t));
  function band() {
    const el = $("#clip-band"); if (!el) return;
    el.hidden = !r.clip; if (!r.clip) return;
    const a = pct(r.clip.in);
    el.style.left = a + "%"; el.style.width = Math.max(0.2, pct(r.clip.out) - a) + "%";
  }
  // Moves what depends on the choice, without rebuilding the strip under a drag.
  function place() {
    const c = r.clip, el = box(); if (!c || !el || el.hidden) return;
    $(".ct-sel", el).style.left = x(c.in) + "%"; $(".ct-sel", el).style.width = x(c.out) - x(c.in) + "%";
    for (const end of ["in", "out"]) {
      const h = $(`.ct-h[data-end="${end}"]`, el);
      h.style.left = x(c[end]) + "%";
      h.setAttribute("aria-valuenow", Math.round((c[end] - origin) / 1000)); h.setAttribute("aria-valuetext", clock(c[end] - origin));
    }
    $("#ct-from").textContent = clock(c.in - origin); $("#ct-to").textContent = clock(c.out - origin);
    $("#ct-len").textContent = seconds(footageMs(chunks, c.in, c.out));
    band();
  }
  function rewindow() { win = clipWindow(r.clip, span); marks(); place(); head(footage?.abs()); }
  function marks() {
    $(".ct-marks", box()).innerHTML = items().filter((e) => e.t_ms >= win[0] && e.t_ms <= win[1] && (e.kind === "elim" || e.kind === "death"))
      .map((e) => `<span class="ti ${e.kind}" style="left:${x(e.t_ms)}%;color:${teamRgb(e.team)}" title="${clock(e.t_ms - origin)} ${e.kind}${e.detail ? " · " + esc(e.detail) : ""}"></span>`).join("");
  }
  function head(abs) {
    const h = box() && $(".ct-head", box()); if (!h || abs == null) return;
    h.hidden = abs < win[0] || abs > win[1]; h.style.left = x(abs) + "%";
  }
  // Moves one end, keeping the clip long enough and inside the footage.
  function move(end, t) {
    const c = r.clip; t = clamp(t);
    if (end === "in") c.in = Math.min(t, c.out - CLIP_MIN); else c.out = Math.max(t, c.in + CLIP_MIN);
  }
  // Set from the playhead: past the other end, the clip moves along with it.
  function set(end) {
    const t = footage.abs(), c = r.clip; if (t == null) return;
    const len = c.out - c.in;
    if (end === "in" && t > c.out - CLIP_MIN) c.out = clamp(t + len);
    if (end === "out" && t < c.in + CLIP_MIN) c.in = clamp(t - len);
    move(end, t); rewindow();
  }
  function draw() {
    const el = box(), c = r.clip; if (!el) return;
    el.hidden = !c; $("#b-clip").classList.toggle("on", !!c); band();
    if (!c) { el.innerHTML = ""; return; }
    el.innerHTML = `<div class="ct-strip">
        <div class="ct-track"></div><div class="ct-sel"></div><div class="ct-marks"></div><div class="ct-head" hidden></div>
        ${["in", "out"].map((e) => `<button class="ct-h" data-end="${e}" role="slider" aria-label="Clip ${e === "in" ? "start" : "end"}" aria-valuemin="0" aria-valuemax="${Math.round((span[1] - origin) / 1000)}"></button>`).join("")}
      </div>
      <div class="ct-row">
        <button class="btn small" id="ct-in" title="Start the clip at the playhead (I)">${ico("arrow-left-to-line")}Start here</button>
        <button class="btn small" id="ct-out" title="End the clip at the playhead (O)">${ico("arrow-right-to-line")}End here</button>
        <button class="btn small" id="ct-play">${ico("play")}Preview</button>
        <span class="ct-time"><b id="ct-from"></b> to <b id="ct-to"></b> · <b id="ct-len"></b></span>
        <span class="spacer"></span>
        <input type="text" id="ct-title" maxlength="60" placeholder="Name this clip" aria-label="Clip name" value="${esc(c.title)}"/>
        <button class="btn small ghost" id="ct-x">Cancel</button>
        <button class="btn small" id="ct-reel">${ico("list-plus")}Add to reel</button>
        <button class="btn small primary" id="ct-save" ${state.exporting ? "disabled" : ""}>${CLIP_BTN()}</button>
      </div>
      <div class="note">Saving copies the original quality. To do that quickly, a clip can start up to 2 seconds before the point you pick. Videos you create from the reel are cut exactly.${state.settings?.av1 ? " Clips from AV1 recordings are converted and cut exactly too, which takes a little longer." : ""}</div>`;
    const strip = $(".ct-strip", el);
    const at = (ev) => { const b = strip.getBoundingClientRect(); return win[0] + ((ev.clientX - b.left) / b.width) * (win[1] - win[0]); };
    strip.onclick = (ev) => { if (!ev.target.closest(".ct-h")) { preview = false; footage.seek(at(ev)); } };
    $$(".ct-h", el).forEach((h) => {
      const end = h.dataset.end;
      h.onpointerdown = (ev) => { ev.preventDefault(); h.focus(); h.setPointerCapture(ev.pointerId); preview = false; footage.v.pause(); };
      h.onpointermove = (ev) => {
        if (!h.hasPointerCapture(ev.pointerId)) return;
        move(end, at(ev)); place();
        // One seek at a time: the picture follows the handle without piling up.
        if (!footage.v.seeking) footage.seek(c[end], false);
      };
      h.onpointerup = () => { footage.seek(c[end], false); rewindow(); };
      h.onkeydown = (ev) => {
        const d = { ArrowLeft: -1, ArrowRight: 1 }[ev.key]; if (!d) return;
        ev.preventDefault(); ev.stopPropagation();
        move(end, c[end] + d * (ev.shiftKey ? 1000 : 100)); preview = false; footage.seek(c[end], false); rewindow();
      };
    });
    $("#ct-in").onclick = () => set("in"); $("#ct-out").onclick = () => set("out");
    $("#ct-play").onclick = () => { preview = true; footage.seek(c.in, true); };
    $("#ct-title").oninput = (ev) => { c.title = ev.target.value; };
    $("#ct-title").onkeydown = (ev) => { if (ev.key === "Enter") $("#ct-save").click(); };
    $("#ct-x").onclick = close;
    $("#ct-save").onclick = save;
    $("#ct-reel").onclick = () => {
      const mid = chunks.find((k) => k.end_ms > (c.in + c.out) / 2) || chunks[0];
      addToReel({ key: `${s.id}@${Math.round(c.in)}-${Math.round(c.out)}`, id: s.id, mode: s.mode, from: c.in, to: c.out, name: c.title.trim() || "Your clip", why: [s.map && mapLook(s.map).title, `from ${clock(c.in - origin)}`].filter(Boolean).join(", "), still: mid.path, stillMs: Math.max(0, (c.in + c.out) / 2 - mid.start_ms) });
    };
    rewindow();
  }
  async function save() {
    if (state.exporting) return;
    const c = r.clip, b = $("#ct-save");
    const hit = (s.moments || []).filter((m) => m.to_ms > c.in + 1000 && m.from_ms < c.out - 1000);
    const about = {
      made: "clip",
      maps: s.map ? [s.map] : [],
      weapons: [...new Set(hit.flatMap((m) => m.weapons || []).filter(Boolean))],
      used: hit.map((m) => `${s.id}@${m.from_ms}`),
    };
    state.exporting = { id: s.id, clip: true, p: 0, from: { id: s.id, to: Math.round(c.out) }, about }; b.disabled = true; b.innerHTML = CLIP_BTN();
    try { await invoke("export_clip", { id: s.id, fromMs: Math.round(c.in), toMs: Math.round(c.out), title: c.title }); }
    catch (e) { state.exporting = null; b.disabled = false; b.innerHTML = CLIP_BTN(); toast(esc(e)); }
  }
  function toggle() {
    if (r.clip) { close(); return; }
    if (!span) return;
    const t = clamp(footage.abs() ?? origin);
    r.clip = { in: clamp(t - CLIP_BEFORE), out: clamp(t + CLIP_AFTER), title: "" };
    if (r.clip.out - r.clip.in < CLIP_MIN) r.clip.in = clamp(r.clip.out - CLIP_MIN);
    draw();
  }
  // Picks a moment the app found, and plays it.
  function pick(m) {
    r.clip = { in: clamp(m.from_ms), out: clamp(m.to_ms), title: momentName(m) };
    draw(); preview = true; footage.seek(r.clip.in, true);
  }
  function close() { r.clip = null; preview = false; draw(); }
  function onTime(abs) {
    if (!r.clip || !win) return;
    head(abs);
    if (preview && !footage.v.seeking) {
      if (abs >= r.clip.out) { preview = false; footage.v.pause(); footage.seek(r.clip.in, false); }
      else if (abs < r.clip.in - 1000) preview = false;
    }
  }
  return { toggle, close, set, pick, draw, band, onTime };
}

async function renderReport(id) {
  const gen = nav.gen;
  // "Loading" only if it's slow; otherwise the last page holds until the report is ready.
  const slow = setTimeout(() => { if (nav.isCurrent(gen)) setPage(`<div class="page"><div class="empty">${esc(tr("Loading report…"))}</div></div>`); }, 400);
  nav.onLeave(() => { clearTimeout(slow); document.onkeydown = null; });
  let view;
  if (!state.mapArt) { try { state.mapArt = (await invoke("map_art")) || {}; } catch { state.mapArt = {}; } if (!nav.isCurrent(gen)) { clearTimeout(slow); return; } }
  try { view = blueVsRed(await invoke("get_session", { id })); }
  catch (e) { clearTimeout(slow); if (nav.isCurrent(gen)) setPage(`<div class="page"><div class="empty">Couldn't load this game: ${esc(e)}</div></div>`); return; }
  clearTimeout(slow);
  if (!nav.isCurrent(gen)) return;
  const prev = state.report && state.report.view.session.id === id ? state.report : null;
  state.report = { view, matchIdx: prev ? prev.matchIdx : (view.session.matches.length === 1 ? 0 : -1), filter: prev && prev.filter === "team" ? "team" : "key", tab: prev ? prev.tab : "replay", side: prev ? prev.side : "feed" };
  // From a highlight: the match opens with it picked. From the recap: it plays from there.
  const picked = state.pick?.id === id ? state.pick : null; state.pick = null;
  if (picked) { state.report.tab = "replay"; state.report.matchIdx = view.session.matches.length === 1 ? 0 : -1; if (picked.play == null) state.report.clip = { in: picked.in, out: picked.out, title: picked.title }; }
  drawReport();
  if (picked) footage?.seek(picked.play ?? picked.in, picked.play != null);
  alignReport(id);
}

// After a game, deaths are lined up with the footage (the death screen's red
// banner) in the background; the page updates in place when that's done.
async function alignReport(id) {
  let v = null;
  try { v = await invoke("align_session", { id }); } catch { return; }
  const r = state.report;
  if (!v || !r || r.view.session.id !== id || !location.hash.includes(encodeURIComponent(id))) return;
  const t = footage?.abs(); const playing = footage && !footage.v.paused;
  r.view = v;
  if (!drawReport("edit") && t != null) footage.seek(t, playing);
}

function reportRange() {
  const { view, matchIdx } = state.report; const s = view.session;
  const chunkEnd = view.chunks.length ? view.chunks[view.chunks.length - 1].end_ms : null;
  if (matchIdx >= 0 && s.matches[matchIdx]) {
    const m = s.matches[matchIdx];
    const end = m.ended_ms ?? s.ended_ms ?? chunkEnd ?? Date.now();
    return [m.started_ms - 15000, end + 10000, m.started_ms];
  }
  const end = s.ended_ms ?? chunkEnd ?? Date.now();
  return [s.started_ms - 15000, end + 10000, s.started_ms];
}

// Team colours are fixed in THE FINALS (your team is always blue), so the
// palette is too; a colour measured off the screen can be thrown by lighting.
const DEFAULT_TEAM = { blue: [26, 140, 185], orange: [211, 116, 28], pink: [208, 58, 150], purple: [140, 82, 214], red: [214, 48, 74] };
function teamRgbArr(slot) { return DEFAULT_TEAM[slot] || null; }
function teamRgb(slot) { const c = teamRgbArr(slot); return c ? `rgb(${c[0]},${c[1]},${c[2]})` : "#9a96a1"; }
// Lighter variant for text on the dark background.
function teamText(slot) {
  const c = teamRgbArr(slot); if (!c) return "var(--text)";
  const m = (v) => Math.round(v + (255 - v) * 0.28);
  return `rgb(${m(c[0])},${m(c[1])},${m(c[2])})`;
}
// One side against the other (Point Break, Power Shift, Team Deathmatch) is
// blue against red: the team names say nothing there, and any other colour
// is the same opponents misread.
function blueVsRed(view) {
  const side = (slot) => (slot && slot !== "blue" ? "red" : slot);
  for (const m of view?.session?.matches || []) {
    if (!m.lobby?.two_sides) continue;
    for (const t of m.lobby.teams) { t.slot = side(t.slot); t.name = null; }
    for (const x of [...m.lobby.players, ...m.lobby.events, ...m.events]) x.team = side(x.team);
    for (const e of m.lobby.events) e.by_team = side(e.by_team);
    for (const k of m.kills || []) { k.killer_team = side(k.killer_team); k.victim_team = side(k.victim_team); }
  }
  return view;
}
// The in-game scoreboard's own shades: team block, player rows, place column.
const BOARD = { blue: ["#1191CB", "#14506F", "#17384A"], orange: ["#FF7A00", "#7A4010", "#3B2310"], pink: ["#FF2FA8", "#74215A", "#3E1733"], purple: ["#9B45EE", "#4B2B75", "#2B1B41"], red: ["#D0213F", "#7A1C30", "#3E131C"] };
// A round's scoreboard, laid out like the game's: your team, VS, the rest by
// cash. `on` adds what the replay page needs (classes, handles, versus counts).
function boardHtml(s, m, on = {}) {
  const teams = [...m.lobby.teams].sort((x, y) => (y.own - x.own) || ((y.cash ?? -1) - (x.cash ?? -1)));
  // Places follow the cash, so only when every team's was read.
  const place = teams.every((t) => t.cash != null) ? (t) => 1 + teams.filter((x) => x.cash > t.cash).length : () => "";
  // Builds can't change mid-match in Ranked and World Tour, so they're worth showing there.
  const fixedBuilds = /rank|world tour|cashout/i.test(s.mode || "") && !/quick/i.test(s.mode || "");
  // A column nobody else has a number in was never read (revives in older Point Break games).
  const read = {};
  for (const p of m.lobby.players) if (!p.is_player) for (const k in p.stats || {}) if (p.stats[k] != null) read[k] = true;
  const team = (t, ti) => {
    const [c, row, dark] = BOARD[t.slot] || ["#6B6B6B", "#3A3A3A", "#262626"];
    const name = t.name || teamLabel(m, t.slot);
    const rows = t.players.map((n) => {
      const p = m.lobby.players.find((x) => x.name === n) || {}, st = p.stats || {};
      // On the scoreboard, an unread cell is a 0 (lone zeros are often
      // missed); "—" only means the player was never on a scoreboard read.
      const v = (x) => (x == null ? (p.stats ? 0 : "—") : fmt(x));
      const flags = `${p.left_ms ? `<small>left ${clock(p.left_ms - m.started_ms)}</small>` : ""}${p.joined_ms ? `<small>joined ${clock(p.joined_ms - m.started_ms)}</small>` : ""}`;
      return `<div class="sb-row bp ${p.is_player ? "you" : ""} ${p.left_ms ? "gone" : ""} ${on.player?.(n) || ""}" data-fk="p:${esc(n)}" data-p="${esc(n)}" ${on.player ? `title="Click to step through everything involving ${esc(n)}. Right-click for only them"` : ""}>
        <span class="bld" ${fixedBuilds && p.build ? `title="${{ L: "Light", M: "Medium", H: "Heavy" }[p.build]}"` : ""}>${fixedBuilds && p.build ? p.build : ""}</span><span class="nm">${p.club ? `<i class="club">${esc(p.club)}</i>` : ""}<span class="who"><b>${esc(n)}</b>${p.id ? `<i>#${esc(p.id)}</i>` : ""}</span>${flags}${p.is_player ? "" : on.versus?.(n) || ""}</span>
        ${["elims", "assists", "deaths", "revives", "combat", "support", "objective"].map((k) => `<span>${read[k] || st[k] != null ? v(st[k]) : "—"}</span>`).join("")}</div>`;
    }).join("");
    return `<div class="sb-team" data-fk="t:${esc(t.name || t.slot)}" style="--c:${c};--row:${row};--dark:${dark}"><div class="bt ${on.team?.(t) || ""}" data-ti="${ti}" title="${esc(name)}${on.team ? ". Click to step through everything involving this team, right-click for only this team" : ""}"><span class="sb-pos">${place(t)}</span><span class="sb-name"><b>${esc(name)}</b>${t.cash != null ? `<i>${money(t.cash)}</i>` : ""}</span></div><div class="sb-rows">${rows}</div></div>`;
  };
  const html = teams.map(team), own = teams.filter((t) => t.own).length;
  return { teams, html: `<div class="sb-scroll"><div class="sb"><div class="sb-head"><h2>Scoreboard</h2><div class="sb-cols"><span></span><span>${on.title || ""}</span>${["E", "A", "D", "R", "Combat", "Support", "Objective"].map((x) => `<span>${x}</span>`).join("")}</div></div>${html.slice(0, own).join("")}${own && own < teams.length ? `<div class="sb-vs">VS</div>` : ""}${html.slice(own).join("")}</div></div>` };
}
const nameHtml = (n, slot) => (n ? `<b class="tn" style="color:${teamText(slot)}">${esc(n)}</b>` : `<span class="note">someone</span>`);
const tIcon = (kind, slot, cls = "") => `<span class="ti ${kind} ${cls}" style="color:${teamRgb(slot)}"></span>`;
const teamLabel = (m, slot) => {
  const t = m?.lobby?.teams?.find((x) => x.slot === slot);
  return t?.name || (slot ? slot[0].toUpperCase() + slot.slice(1) + " team" : "A team");
};

// Replay view options, remembered between games.
const viewPrefs = {
  get(k) { try { return localStorage.getItem("fr." + k) === "1"; } catch { return false; } },
  set(k, v) { try { localStorage.setItem("fr." + k, v ? "1" : "0"); } catch {} },
};
// Removed by hand, or the same event read twice.
const gone = (e) => e.status === "removed" || e.status === "duplicate" || e.status === "misread";

// After a match ends the scoreboard has settled every reading: doubtful and
// removed ones are hidden unless "show everything" is on. During a live match
// they stay visible so they can be corrected as you go.
function solid(e) {
  if (viewPrefs.get("showAll")) return true;
  return !(gone(e) || (e.status === "disputed" && e.match.ended_ms));
}
function playerName(m) { return m.lobby?.players?.find((p) => p.is_player)?.name || state.report.view.session.player_name || ""; }
// Who a revive involves, from your side: "you" revived someone, someone
// revived "me", or two teammates ("mate").
function reviveSide(k, m) {
  const me = playerName(m);
  if (k.killer && k.killer === me) return "you";
  if (k.victim && k.victim === me) return "me";
  return "mate";
}

// The teammate kill an assist belongs to: the closest one within a few seconds.
function assistKill(e, m) {
  if (!m) return null;
  return (m.kills || [])
    .filter((k) => !k.revive && !k.team_wipe && !k.duplicate && k.killer_team === "blue" && !k.player_involved && Math.abs(k.t_ms - e.t_ms) <= 6000)
    .sort((x, y) => Math.abs(x.t_ms - e.t_ms) - Math.abs(y.t_ms - e.t_ms))[0] || null;
}
// Legend key for an item (what a legend button toggles / highlights).
function itemKey(it) {
  if (it.type === "mine") return it.status === "inferred" ? "missed" : it.kind;
  if (it.type === "kill") return it.k.revive ? (reviveSide(it.k, it.match) === "mate" ? "materez" : "rez") : "mates";
  return it.le.kind === "wipe" ? "wipe" : "joins";
}
// Stat-bar keys an item answers to (hovering a stat highlights these).
function itemStats(it) {
  if (it.type === "mine") return it.status === "inferred" ? [] : it.kind === "elim" ? ["elim"] : it.kind === "death" ? ["death"] : it.kind === "assist" ? ["assist"] : [];
  if (it.type === "kill") {
    const out = [];
    if (it.k.revive && !it.k.no_credit && reviveSide(it.k, it.match) === "you") out.push("revive");
    if (!it.k.revive && it.match.events.some((e) => e.kind === "assist" && solid({ ...e, match: it.match }) && assistKill(e, it.match) === it.k)) out.push("assist");
    return out;
  }
  return [];
}
// Legend toggles. Wipes, joins and missed-footage bands start off; everything
// else starts on. Unset keys fall back to these defaults (and reset clears them).
const LEGEND_DEFAULT_OFF = ["wipe", "joins", "missed"];
const LEGEND_KEYS = ["elim", "death", "mates", "rez", "materez", "wipe", "joins", "missed"];
const legendOn = (k) => {
  let v = null;
  try { v = localStorage.getItem("fr.lg." + k); } catch {}
  return v == null ? !LEGEND_DEFAULT_OFF.includes(k) : v === "1";
};
const setLegendOn = (k, v) => viewPrefs.set("lg." + k, v);
const resetLegend = () => { for (const k of LEGEND_KEYS) { try { localStorage.removeItem("fr.lg." + k); } catch {} } };

// Everything listed for the selected range: your own events, team fights and
// lobby changes, as one time-ordered list.
function rangeItems(filter = state.report.filter) {
  const { view, matchIdx } = state.report; const s = view.session;
  const ms = matchIdx >= 0 ? [s.matches[matchIdx]] : s.matches;
  const out = [];
  for (const m of ms) {
    for (const e of m.events) {
      const key = e.kind === "elim" || e.kind === "death" || e.kind === "bookmark" || e.kind === "assist";
      if (!key) continue;
      const it = { type: "mine", ...e, match: m };
      if (!solid(it)) continue;
      out.push(it);
    }
    for (const k of m.kills || []) {
      if (k.team_wipe || k.duplicate) continue;
      // Your own kills/deaths are already listed as your events.
      if (k.player_involved && !k.revive) continue;
      const show = filter === "team" && k.team_involved;
      if (!show) continue;
      out.push({ type: "kill", t_ms: k.t_ms, k, match: m });
    }
    for (const le of m.lobby?.events || []) {
      // Wipes and leavers/joiners: each behind its own toggle (off by default).
      const show = filter === "team" && legendOn(le.kind === "wipe" ? "wipe" : "joins");
      if (!show) continue;
      out.push({ type: "lobby", t_ms: le.t_ms, le, match: m });
    }
  }
  return out.sort((a, b) => a.t_ms - b.t_ms);
}

function rangeStats() {
  const { view, matchIdx } = state.report; const s = view.session;
  return matchIdx >= 0 ? s.matches[matchIdx].stats : s.totals;
}

// What an elim was made with, under it.
const withArm = (w) => (w ? ` <small>${esc(w)}</small>` : "");
function evLabel(e, origin) {
  const who = e.detail && !/^(Missed|Added|Manual)/.test(e.detail) ? e.detail : "";
  const range = e.status === "inferred" && e.range_start_ms != null ? `${clock(e.range_start_ms - origin)}–${clock(e.t_ms - origin)}` : "";
  switch (e.kind) {
    case "elim": return e.status === "inferred" ? `Missed elim <small>Scoreboard shows one between ${range}</small>` : `You eliminated ${who ? nameHtml(who, e.team) : askChip(e) || "someone"}${withArm(e.weapon)}`;
    case "death":
      if (e.status === "inferred") return `Missed death <small>Scoreboard shows one between ${range}</small>`;
      if (e.team === "blue" && who && who === playerName(e.match || state.report?.view?.session?.matches?.[0] || {})) return `You eliminated yourself`;
      return `${who ? nameHtml(who, e.team) : askChip(e) || "Someone"} eliminated you${e.team === "blue" && who ? ` <small>friendly fire</small>` : ""}${withArm(e.weapon)}`;
    case "assist": { const k = assistKill(e, e.match); return k ? `Assist <span class="arrow">·</span> ${nameHtml(k.killer, k.killer_team)} <span class="arrow">›</span> ${nameHtml(k.victim, k.victim_team)}` : "Assist"; }
    case "revive": return "Revive";
    case "bookmark": return esc(e.detail || "Bookmark");
    default: return esc(e.kind);
  }
}
function itemIcon(it) {
  if (it.type === "mine") {
    if (it.kind === "elim") return it.status === "inferred" ? `<span class="ico inferred"></span>` : tIcon("elim", it.team);
    if (it.kind === "death") return it.status === "inferred" ? `<span class="ico inferred"></span>` : tIcon("death", it.team);
    return `<span class="ico ${it.kind}"></span>`;
  }
  if (it.type === "kill") return it.k.revive ? (reviveSide(it.k, it.match) === "mate" ? `<span class="rv">✚</span>` : `<span class="rzi">✚</span>`) : tIcon(it.k.victim_team === "blue" ? "death" : "elim", it.k.victim_team === "blue" ? it.k.killer_team : it.k.victim_team);
  if (it.le.kind === "wipe") return `<span class="wp" style="background:${teamRgb(it.le.team)}">W</span>`;
  return `<span class="lv">${it.le.kind === "left" ? "⇠" : "⇢"}</span>`;
}
function itemLabel(it, origin) {
  if (it.type === "mine") return evLabel(it, origin);
  if (it.type === "kill") {
    const k = it.k;
    if (k.revive) {
      const side = reviveSide(k, it.match);
      const nc = "";
      if (side === "me") return `${nameHtml(k.killer, k.killer_team)} revived you${nc}`;
      if (side === "you") return `You revived ${nameHtml(k.victim, k.victim_team)}${nc}`;
      return `${nameHtml(k.killer, k.killer_team)} revived ${nameHtml(k.victim, k.victim_team)}${nc}`;
    }
    if (k.self_kill) return `${nameHtml(k.victim, k.victim_team)} eliminated themselves`;
    return `${nameHtml(k.killer, k.killer_team)} <span class="arrow">›</span> ${nameHtml(k.victim, k.victim_team)}${withArm(k.weapon)}${askChip(it)}`;
  }
  const le = it.le;
  if (le.kind === "wipe") {
    const wiped = `<b class="tn" style="color:${teamText(le.team)}">${esc(teamLabel(it.match, le.team))}</b>`;
    const by = le.by_team ? ` by <b class="tn" style="color:${teamText(le.by_team)}">${esc(teamLabel(it.match, le.by_team))}</b>` : "";
    return `${le.team === "blue" ? "Your team" : wiped} ${le.team === "blue" ? "was" : "was"} wiped${by}`;
  }
  return `${nameHtml(le.player, le.team)} ${le.kind === "left" ? "left the match" : "joined the match"} <small>from ${esc(le.source)}</small>`;
}
// A feed row's identity across redraws (for its motion).
function evKey(it) {
  if (it.type === "mine") return "m" + it.id;
  if (it.type === "kill") return `k${it.k.t_ms}${it.k.killer || ""}>${it.k.victim || ""}`;
  return `l${it.le.t_ms}${it.le.kind}${it.le.player || it.le.team || ""}`;
}
// Player names an item involves (for hover highlighting).
function itemPlayers(it) {
  if (it.type === "mine") return it.detail && !/^(Missed|Added|Manual)/.test(it.detail) ? [it.detail] : [];
  if (it.type === "kill") return [it.k.killer, it.k.victim].filter(Boolean);
  return it.le.player ? [it.le.player] : [];
}
function legendHtml(filter) {
  const b = (k, inner, tip = "") => `<button class="lg ${legendOn(k) ? "" : "off"}" data-k="${k}" ${tip ? `title="${tip}"` : ""}>${inner}</button>`;
  const inf = b("missed", `<i style="background:repeating-linear-gradient(45deg,var(--inferred) 0 2px,transparent 2px 4px)"></i>Missed`);
  const mine = b("elim", `${tIcon("elim", "orange")} Your elims`) + b("death", `${tIcon("death", "pink")} Your deaths`);
  const mates = b("mates", `<i class="dotk" style="background:${teamRgb("orange")}"></i><i class="dotk" style="background:${teamRgb("pink")}"></i>Teammates`);
  const rez = b("rez", `<span class="rzi">✚</span> Revives`, "Top row: you revived a teammate. Bottom row: a teammate revived you.");
  const mrez = b("materez", `<i class="dotk" style="background:var(--rez)"></i>Teammate revived`);
  const wipe = b("wipe", `<span class="wp sm" style="background:${teamRgb("pink")}">W</span> Wipes`);
  const lobby = b("joins", `<i style="background:#c9ced6;border-radius:50%"></i>Joins`);
  const reset = `<button class="lg-reset" title="Reset to the default view" aria-label="Reset to the default view">${ico("rotate-ccw")}</button>`;
  return ({ key: mine + inf, team: mine + mates + rez + mrez + wipe + lobby + inf }[filter] || "") + reset;
}
const srcLabel = { popup: "elim popup", killfeed: "killfeed", death_screen: "death screen", merged: "several sources", scoreboard: "scoreboard", manual: "you" };

// Redraws the report. Within the same game on the Replay tab, the <video>
// and its Footage carry over untouched (no black frame, no lost position):
// only what changed is redrawn, and it moves or crossfades into place.
// hint: "round" (round chips), "tab", "edit" (a change to the data), or none.
// Returns true when the player carried over.
function drawReport(hint) {
  const r = state.report; const { view, tab } = r; const s = view.session;
  const t = s.totals; const w = when(s.started_ms);
  const look = mapLook(s.map, s.id);
  const same = r._drawnId === s.id && $("#app .report-head");
  // Replay to Stats: the player is set aside (paused) and comes back as it
  // was, frame and all, on the way back.
  if (same && tab !== "replay" && r._drawnTab === "replay" && footage && $("#player")) {
    footage.v.pause(); r._stash = { player: $("#player"), footage }; footage = null;
  }
  const back = same && tab === "replay" && r._drawnTab !== "replay" && r._stash ? r._stash : null;
  if (back) r._stash = null;
  const keep = back || (same && tab === "replay" && r._drawnTab === "replay" && footage && $("#player") ? { player: $("#player"), footage, chips: $(".stage > .chips") } : null);
  // Before: what's on screen, for the motion afterwards.
  const main = document.querySelector("main"), scroll = main.scrollTop;
  const evScroll = $("#events")?.scrollTop ?? 0;
  const ticks = same ? Motion.readTicks() : null;
  const caps = {};
  if (keep && !back && hint === "round") { for (const k of ["#tl", "#events", "#side-stats", "#legend"]) caps[k] = Motion.capture(k); caps.board = Motion.capture("#board"); }
  else if (keep && !back) { caps.events = Motion.capture("#events"); caps.board = Motion.capture("#board"); }
  else if (same && hint === "tab") caps.body = Motion.capture("#tab-body");
  const ind = $(".tabs .tab-ind")?.style.transform;
  const pageCap = !same && $("#app").firstElementChild ? Motion.capture($("#app")) : null;
  if (keep) { closeWhoPop(); document.onkeydown = null; }
  else if (same && r._stash) { const st = r._stash; r._stash = null; teardownReport(); r._stash = st; } // the set-aside player stays
  else teardownReport();
  // Ranked game: the readout with this game's change highlighted.
  if (s.ranked) setTimeout(async () => {
    await loadRanked();
    const e = (state.ranked || []).find((x) => x.id === s.id);
    const after = rsAfter(e), before = e?.rs_before ?? null;
    const el = $("#rank-strip"); if (!el || after == null) return;
    const top = after >= 19 * DIV ? await top500(after) : null;
    const html = `<a class="rank-strip" href="#/stats/rank" title="Open your rank">${rankWidget(after, { before, top, size: "feed", placement: e?.placement })}</a>`;
    state.rankStrip = { id: s.id, html };
    if (el.innerHTML !== html) el.innerHTML = html;
  });
  const feelLabels = [[1, "Rough"], [2, "Tough"], [3, "Okay"], [4, "Good"], [5, "Great"]];
  const feelTagsList = [["great_fights", "Great fights"], ["unbalanced_lobby", "Unbalanced lobby"], ["frustrating_weapon", "Frustrating weapon"], ["leaver", "Leaver"]];
  const curTags = new Set(s.feeling_tags || []);
  const feelBar = !view.live ? `<div class="feel-bar" id="feel-bar" role="group" aria-label="${esc(tr("How did this match feel?"))}"><span>${esc(tr("How did this match feel?"))}</span><div class="feel-btns">${feelLabels.map(([n, l]) => `<button type="button" class="btn small" data-feel="${n}" aria-pressed="${s.feeling === n}">${n} · ${esc(tr(l))}</button>`).join("")}</div><div class="feel-tags" id="feel-tags" ${s.feeling == null ? "hidden" : ""}>${feelTagsList.map(([k, l]) => `<button type="button" class="btn small ghost" data-feel-tag="${k}" aria-pressed="${curTags.has(k)}">${esc(tr(l))}</button>`).join("")}</div></div>` : "";
  $("#app").innerHTML = `<div class="page" style="max-width:1500px">
    <div class="report-head ${look?.rgb ? "styled" : ""} ${look?.img ? "has-art" : ""}" style="${mapVars(look)}">
      <a class="btn ghost" href="#/matches">${ico("arrow-left")}${esc(tr("Matches"))}</a>
      <div><h1>${modeLabel(s)}</h1>
        <div class="sub">${resultBadge(s, view.live)} &nbsp;${w.day}, ${w.time} · ${trPlural(s.matches.length, "round", "rounds")}${s.ended_ms ? " · " + clock(s.ended_ms - s.started_ms) : ""}${s.id.startsWith("old_") ? ` &nbsp;<span class="v-tag">${ico("video")}${esc(tr("From a video"))}</span>` : ""}</div></div>
      <div class="totals">
        ${s.ranked && !view.live ? `<button class="rs-edit" id="rs-edit" title="Edit RS">${rsHtml(s.ranked, true) || `<div class="total rs"><b>?</b><small>RS</small></div>`}</button>` : rsHtml(s.ranked, true)}
        <div class="total e"><b data-tick="h-e">${t.elims}</b><small>${esc(tr("Elims"))}</small></div>
        <div class="total d"><b data-tick="h-d">${t.deaths}</b><small>${esc(tr("Deaths"))}</small></div>
        <div class="total"><b data-tick="h-a">${t.assists}</b><small>${esc(tr("Assists"))}</small></div>
        <div class="total"><b data-tick="h-r">${t.revives}</b><small>${esc(tr("Revives"))}</small></div>
        <div class="total"><b data-tick="h-kd">${kd(t.elims, t.deaths)}</b><small>${esc(tr("K/D"))}</small></div>
      </div>
    </div>
    <div id="from-video"></div>
    ${s.ranked && !view.live ? rsEditor(s) : ""}
    <div class="tabs">
      <button class="tab ${tab === "replay" ? "active" : ""}" data-tab="replay">${ico("square-play")}${esc(tr("Replay"))}</button>
      <button class="tab ${tab === "stats" ? "active" : ""}" data-tab="stats">${ico("chart-column")}${esc(tr("Stats"))}</button>
      <span class="tab-ind"></span>
      ${view.live ? "" : `<button class="btn small card-btn" id="card-btn" title="${esc(tr("A picture of this match to share"))}">${ico("image")}${esc(tr("Match card"))}</button>`}
      ${state.records && !view.live && !s.id.startsWith("old_") && view.chunks.some((c) => c.exists) ? `<button class="btn small keep-btn" id="keep-btn" aria-pressed="${!!view.kept}" title="${esc(tr(view.kept ? KEPT_WHY : KEEP_WHY))}">${keepBtn(view.kept)}</button>` : ""}
      ${!view.live && view.chunks.some((c) => c.exists) ? `<button class="btn small export-btn" id="export-btn" data-id="${esc(s.id)}">${EXPORT_BTN(s.id)}</button>` : ""}
    </div>
    <div id="tab-body"></div>
    ${feelBar}
  </div>`;
  // The colour block only spans the title (like the games list), leaving the
  // picture clear on the right.
  const head = $(".report-head.styled");
  const fitHead = () => {
    if (!head?.isConnected) return;
    const title = head.children[1].getBoundingClientRect(), box = head.getBoundingClientRect();
    const totals = $(".totals", head)?.getBoundingClientRect();
    // In a small window it stops before the numbers.
    if (title.width) head.style.setProperty("--bw", `${Math.ceil(Math.min(title.right + 44, (totals?.left ?? Infinity) - 24) - box.left)}px`);
  };
  fitHead(); document.fonts.ready.then(fitHead);
  $$(".tab").forEach((b) => (b.onclick = () => { if (state.report.tab === b.dataset.tab) return; state.report.tab = b.dataset.tab; drawReport("tab"); }));
  $$("#feel-bar button[data-feel]").forEach((b) => (b.onclick = async () => {
    const val = Number(b.dataset.feel), next = s.feeling === val ? null : val;
    const tags = next == null ? [] : [...curTags];
    try {
      const saved = await invoke("set_session_feeling", { id: s.id, feeling: next, tags, source: "report" });
      s.feeling = saved;
      s.feeling_tags = tags;
      if (saved == null) curTags.clear();
      const sum = (state.sessions || []).find((x) => x.id === s.id);
      if (sum) sum.feeling = saved;
      $$("#feel-bar button[data-feel]").forEach((x) => x.setAttribute("aria-pressed", String(Number(x.dataset.feel) === saved)));
      $$("#feel-tags button").forEach((x) => x.setAttribute("aria-pressed", String(curTags.has(x.dataset.feelTag))));
      if ($("#feel-tags")) $("#feel-tags").hidden = saved == null;
      toast(esc(tr(saved == null ? "Match feel cleared" : "Match feel saved")));
    } catch (e) { toast(esc(e?.message || e)); }
  }));
  $$("#feel-tags button[data-feel-tag]").forEach((b) => (b.onclick = async () => {
    if (s.feeling == null) return;
    const k = b.dataset.feelTag;
    if (curTags.has(k)) curTags.delete(k); else curTags.add(k);
    const tags = [...curTags];
    try {
      await invoke("set_session_feeling", { id: s.id, feeling: s.feeling, tags, source: "report" });
      s.feeling_tags = tags;
      b.setAttribute("aria-pressed", String(curTags.has(k)));
    } catch (e) { toast(esc(e?.message || e)); }
  }));
  if ($("#card-btn")) $("#card-btn").onclick = () => showCard(view.session);
  const hold = $("#keep-btn");
  if (hold) hold.onclick = async () => {
    const on = !view.kept;
    if (!(await keepMatch(s.id, on))) return;
    view.kept = on; hold.innerHTML = keepBtn(on); hold.setAttribute("aria-pressed", String(on)); hold.title = on ? KEPT_WHY : KEEP_WHY;
  };
  const exp = $("#export-btn");
  if (exp) exp.onclick = async () => {
    if (state.exporting) return;
    state.exporting = { id: s.id, p: 0 };
    exp.innerHTML = EXPORT_BTN(s.id); exp.disabled = true;
    try { await invoke("export_game", { id: s.id }); }
    catch (e) { state.exporting = null; exp.innerHTML = EXPORT_BTN(s.id); exp.disabled = false; toast(esc(e)); }
  };
  if (tab === "replay") drawReplay(keep, hint); else drawStats();
  if (s.ranked && !view.live) wireRsEditor(s);
  if (s.id.startsWith("old_")) videoAsks(s.id);
  // After: put things back where they were and move them on.
  main.scrollTop = scroll;
  placeTabInd(same ? ind : null);
  if (keep && !back) {
    const ev = $("#events"); if (ev && hint !== "round") ev.scrollTop = evScroll;
    if (hint === "round") { for (const k of ["#tl", "#events", "#side-stats", "#legend"]) Motion.crossfade(caps[k]); Motion.flip(caps.board, { enter: "side", exit: "side" }); }
    else { Motion.flip(caps.events); Motion.flip(caps.board, { enter: "side", exit: "side" }); }
  } else if (caps.body) Motion.crossfade(caps.body, { opaque: true });
  else if (!same) { if (pageCap) { main.scrollTop = 0; Motion.crossfade(pageCap, { opaque: true }); } else Motion.enter($("#app").firstElementChild); }
  Motion.tick(ticks);
  r._drawnId = s.id; r._drawnTab = tab;
  return !!keep;
}
// The bar under the active tab slides between tabs.
function placeTabInd(from) {
  const bar = $(".tabs"), ind = $(".tabs .tab-ind"), act = $(".tabs .tab.active");
  if (!bar || !ind || !act) return;
  const to = `translateX(${act.offsetLeft}px) scaleX(${act.offsetWidth / 100})`;
  if (from && from !== to && !Motion.off()) {
    ind.style.transition = "none"; ind.style.transform = from;
    void ind.offsetWidth;
    ind.style.transition = "";
  }
  ind.style.transform = to;
}

// Theatre layout: the video across the full width, the feed beside the
// scoreboard below. Narrow windows always use it; wider ones by choice.
const NARROW = window.matchMedia("(max-width: 1280px)");
function applyTheatre() {
  const rep = $(".replay"); if (!rep) return;
  const forced = NARROW.matches, on = forced || viewPrefs.get("theatre");
  rep.classList.toggle("theatre", on);
  const tab = $("#b-theatre"); if (!tab) return;
  tab.hidden = forced;
  tab.title = on ? "Feed beside the video" : "Wide video, feed below";
  tab.innerHTML = ico(on ? "chevron-left" : "chevron-right");
}
NARROW.addEventListener("change", () => Motion.layout(["#player", "#b-theatre", ".hud", "#board", ".feedbox", ".stage > .chips"], applyTheatre, ["#player"]));

function drawReplay(keep = null, hint = null) {
  closeWhoPop();
  const r = state.report; const { view } = r; const s = view.session;
  const body = $("#tab-body");
  const roundChips = s.matches.length > 1 ? [`<button class="chip ${r.matchIdx === -1 ? "active" : ""}" data-m="-1">${esc(tr("Whole game"))}</button>`, ...s.matches.map((m, i) => `<button class="chip ${r.matchIdx === i ? "active" : ""}" data-m="${i}">${esc(m.label)}</button>`)].join("") : "";
  body.innerHTML = `<div class="replay">
    <div class="stage">
      ${roundChips ? `<div class="chips" style="margin-bottom:10px">${roundChips}</div>` : ""}
      <div class="pwrap"><div class="player" id="player"><video id="vid" preload="metadata"></video><div class="overlay" id="gap" hidden></div><div class="flash" id="flash" hidden></div></div>
        <button class="theatre-tab" id="b-theatre"></button></div>
      <div class="hud" id="hud">
      <div class="timeline" id="tl"></div>
      <div class="cliptool" id="clip" hidden></div>
      <div class="moments" id="game-moments"></div>
      <div class="legend" id="legend"></div>
      <div class="filters" id="filters" hidden></div>
      <div class="controls">
        <button class="pc-btn ev-step" id="b-prev" title="${esc(tr("Previous event (P)"))}">${ICON.prev}</button>
        <button class="pc-play" id="b-play" title="${esc(tr("Play/pause (Space)"))}">${ICON.play}</button>
        <button class="pc-btn ev-step" id="b-next" title="${esc(tr("Next event (N)"))}">${ICON.next}</button>
        <span class="pc-time" id="time"><b>--:--</b></span>
        <span class="spacer"></span>
        <button class="btn small clip-btn" id="b-clip" title="${esc(tr("Make a clip from here (C)"))}" ${view.live || !view.chunks.some((c) => c.exists) ? "disabled" : ""}>${ICON.clip}${esc(tr("Clip"))}</button>
        <span class="menu-wrap"><button class="pc-btn" id="b-add" title="${esc(tr("Add at the playhead"))}" ${view.live ? "disabled" : ""}>${ICON.plus}</button>
          <div class="pc-menu pc-adds" id="add-menu" hidden>
            <button id="a-elim"><span class="ti elim" style="color:var(--elim)"></span>${esc(tr("Add elim"))}</button>
            <button id="a-death"><span class="ti death" style="color:var(--death)"></span>${esc(tr("Add death"))}</button>
            <button id="a-mark">${ICON.mark}${esc(tr("Bookmark"))}</button>
          </div></span>
        <span class="vol"><button class="pc-btn" id="b-mute" title="${esc(tr("Mute (M)"))}"></button><input type="range" id="vol" min="0" max="1" step="0.05" title="${esc(tr("Volume"))}"></span>
        <span class="menu-wrap"><button class="pc-btn pc-speed" id="speed" title="${esc(tr("Playback speed ([ and ])"))}">1x</button>
          <div class="pc-menu" id="speed-menu" hidden>${[2, 1.5, 1, 0.5].map((x) => `<button data-v="${x}">${x}x</button>`).join("")}</div></span>
        <button class="pc-btn" id="b-fs" title="${esc(tr("Fullscreen (F, or double-click the video)"))}">${ICON.fs}</button>
      </div>
      </div>
      <div id="board"></div>
    </div>
    <div class="side panel feedbox ${r.side === "cost" ? "costing" : ""}">
      ${view.live ? "" : `<div class="seg fb-seg">${[["feed", "Feed", "list"], ["cost", "What went wrong", "heart-crack"]].map(([k, l, i]) => `<button data-side="${k}" class="${r.side === k ? "active" : ""}" aria-pressed="${r.side === k}">${ico(i)}${esc(tr(l))}</button>`).join("")}</div>`}
      <div id="ask"></div>
      <div class="row fb-head">${view.live ? `<h2>${esc(tr("Feed"))}</h2>` : ""}
        <span class="chips viewbar">${[["key", "You"], ["team", "Team"]].map(([k, l]) => `<button class="chip ${r.filter === k ? "active" : ""}" data-f="${k}">${esc(tr(l))}</button>`).join("")}</span>
        <span class="spacer"></span>
        <span class="menu-wrap"><button class="icon-btn" id="view-menu-btn" title="${esc(tr("More options"))}" aria-label="${esc(tr("More options"))}">${ico("ellipsis")}</button>
          <div class="menu" id="view-menu" hidden>
            <label><input type="checkbox" id="pref-showall" ${viewPrefs.get("showAll") ? "checked" : ""}> ${esc(tr("Show doubtful and removed readings"))}</label>
            ${hasAnswers(r) ? `<button id="ask-answers">${esc(tr("Names and weapons you confirmed"))}</button>` : ""}
          </div></span>
      </div>
      <div id="rank-strip">${state.rankStrip?.id === s.id ? state.rankStrip.html : ""}</div>
      <div class="side-stats" id="side-stats"></div>
      <div class="events" id="events"></div>
      <div class="costs" id="costs"></div>
    </div>
  </div>`;

  // The same <video> goes back in, in the same task, so it never pauses or blanks.
  if (keep) $("#player").replaceWith(keep.player);
  if (keep?.chips && $(".stage > .chips")) {
    $(".stage > .chips").replaceWith(keep.chips);
    void keep.chips.offsetWidth; // its current look first, so the change animates
    $$(".chip[data-m]", keep.chips).forEach((c) => c.classList.toggle("active", Number(c.dataset.m) === r.matchIdx));
  }
  const [a, b, origin] = reportRange();
  const video = $("#vid"); const gap = $("#gap");
  video._off?.(); // listeners from the last draw
  applyTheatre();
  $("#b-theatre").onclick = (e) => {
    e.stopPropagation();
    // The player grows or shrinks into its new place; the panels glide with it.
    Motion.layout(["#player", "#b-theatre", ".hud", "#board", ".feedbox", ".stage > .chips"], () => { viewPrefs.set("theatre", !viewPrefs.get("theatre")); applyTheatre(); }, ["#player"]);
  };
  $("#b-theatre").ondblclick = (e) => e.stopPropagation();
  // Volume and mute, remembered between games.
  {
    let vol = 1; try { const v = parseFloat(localStorage.getItem("fr.volume")); if (!isNaN(v)) vol = v; } catch {}
    video.volume = vol; video.muted = viewPrefs.get("muted");
    const icon = () => {
      const m = video.muted || video.volume === 0;
      $("#b-mute").innerHTML = ICON.vol(m ? 0 : video.volume < 0.5 ? 1 : 2);
      const v = video.muted ? 0 : video.volume;
      $("#vol").value = v; $("#vol").style.setProperty("--v", v * 100 + "%");
    };
    $("#b-mute").onclick = () => { video.muted = !video.muted; if (!video.muted && video.volume === 0) video.volume = 0.5; viewPrefs.set("muted", video.muted); icon(); };
    $("#vol").oninput = (e) => { video.volume = Number(e.target.value); video.muted = video.volume === 0; viewPrefs.set("muted", video.muted); try { localStorage.setItem("fr.volume", String(video.volume)); } catch {} icon(); };
    icon();
  }
  for (const ev of ["wheel", "pointerdown", "touchstart"]) $("#events").addEventListener(ev, () => ($("#events")._touched = Date.now()), { passive: true });
  const items = () => rangeItems();
  // Filters pick what Prev/Next step through: an event that matches any of
  // them. The feed shows only matches; the timeline still draws what the
  // legend allows, dimming the rest. The legend decides what's drawn,
  // filters what's navigated.
  // Two kinds: the feed's stat buttons (Elims, Deaths...) and picks from the
  // scoreboard (a team, a player, your elims on / deaths to a player).
  // Clicking adds to the same kind and replaces the other kind; right-click
  // keeps only that one.
  r.filters ||= [];
  const match1 = (f, it) =>
    f.type === "stat" ? itemStats(it).includes(f.val)
    : f.type === "player" ? itemPlayers(it).includes(f.val)
    : f.type === "team" ? itemPlayers(it).some((p) => f.members.includes(p))
      || (it.type === "lobby" && it.le.kind === "wipe" && it.match === s.matches[f.mi] && (it.le.team === f.slot || it.le.by_team === f.slot))
    : it.type === "mine" && it.kind === f.kind && it.detail === f.val && it.status !== "inferred";
  // No filter: everything in the current view (You or Team) passes.
  const passes = (it) => !r.filters.length || r.filters.some((f) => match1(f, it));
  const feedItems = () => items().filter(passes);
  const sameFilter = (x, y) => x.type === y.type && x.val === y.val && x.kind === y.kind;
  const tier = (x) => (x.type === "stat" ? "stat" : "who");
  const whoOf = (x) => (x.type === "team" ? x.members : [x.val]);
  // A pick that covers the same player as another replaces it (a player's
  // row vs their elim count, a team vs one of its players). Your elims on and
  // deaths to the same player sit side by side.
  const overlaps = (x, f) => tier(x) === "who" && tier(f) === "who"
    && !(x.type === "vs" && f.type === "vs")
    && whoOf(x).some((p) => whoOf(f).includes(p));
  function toggleFilter(f) {
    const had = r.filters.some((x) => sameFilter(x, f));
    if (had) r.filters = r.filters.filter((x) => !sameFilter(x, f));
    else r.filters = [...r.filters.filter((x) => tier(x) === tier(f) && !overlaps(x, f)), f];
    refilter();
  }
  function soloFilter(f) {
    const only = r.filters.length === 1 && sameFilter(r.filters[0], f);
    r.filters = only ? [] : [f];
    refilter();
  }
  const filterOn = (f) => r.filters.some((x) => sameFilter(x, f));
  function refilter() {
    markPinned(); drawFilters();
    const cap = Motion.capture("#events");
    drawEvents(); drawTimeline(); applyFocus(); restoreSpot();
    Motion.flip(cap);
    $("#events").scrollTop = 0;
    drawBoard();
  }
  const STAT_NAME = { elim: "Elims", death: "Deaths", assist: "Assists", revive: "Revives" };
  function filterLabel(f) {
    if (f.type === "stat") return STAT_NAME[f.val] || f.val;
    if (f.type === "player") return esc(f.val);
    if (f.type === "team") return `Team ${esc(f.val)}`;
    return `${f.kind === "elim" ? "Your elims on" : "Deaths to"} ${esc(f.val)}`;
  }
  function drawFilters() {
    const el = $("#filters"); if (!el) return;
    if (!r.filters.length) { el.hidden = true; el.innerHTML = ""; $("#b-prev").title = "Previous event (P)"; $("#b-next").title = "Next event (N)"; return; }
    el.hidden = false;
    el.innerHTML = `<span class="fl-lab">Prev / Next through</span>${r.filters.map((f, i) => `<button class="fchip" data-i="${i}" title="Click to remove. Right-click to keep only this one">${filterLabel(f)}${ico("x")}</button>`).join("")}<button class="fclear" title="Back to stepping through everything shown">Clear</button>`;
    $$(".fchip", el).forEach((b) => {
      b.onclick = () => { r.filters.splice(Number(b.dataset.i), 1); refilter(); };
      b.oncontextmenu = (ev) => { ev.preventDefault(); soloFilter(r.filters[Number(b.dataset.i)]); };
    });
    $(".fclear", el).onclick = () => { r.filters = []; refilter(); };
    $("#b-prev").title = "Previous filtered event (P)"; $("#b-next").title = "Next filtered event (N)";
  }
  let nowAbs = keep ? keep.footage.abs() : null;
  const clipTool = makeClipTool(r, { origin, pct: (t) => pct(t), items: () => rangeItems("key").filter((e) => !gone(e) && e.status !== "inferred") });
  const onTime = (abs) => { nowAbs = abs; updatePlayhead(abs); clipTool.onTime(abs); };
  const onGap = (msg) => { gap.hidden = !msg; gap.textContent = msg || ""; };
  if (keep) { footage = keep.footage; footage.onTime = onTime; footage.onGap = onGap; }
  else footage = new Footage(video, view.chunks, onTime, onGap);
  const playIcon = () => { $("#b-play").innerHTML = video.paused ? ICON.play : ICON.pause; };
  video.onplay = playIcon; video.onpause = playIcon; playIcon();

  // side stats
  const st = rangeStats();
  $("#side-stats").innerHTML = `<div class="e" data-s="elim"><b data-tick="s-e">${st.elims}</b><small>${esc(tr("Elims"))}</small></div><div class="d" data-s="death"><b data-tick="s-d">${st.deaths}</b><small>${esc(tr("Deaths"))}</small></div><div data-s="assist"><b data-tick="s-a">${st.assists}</b><small>${esc(tr("Assists"))}</small></div><div data-s="revive"><b data-tick="s-r">${st.revives}</b><small>${esc(tr("Revives"))}</small></div>`;
  // With filters applied, the timeline dims what they don't match (markers
  // carry data-f="1" when they do); otherwise nothing is dimmed.
  function restoreSpot() {
    const on = r.filters.length > 0;
    tl.classList.toggle("spot", on); $("#events").classList.remove("spot");
    for (const el of $$("#tl .mk, #tl .inf")) el.classList.toggle("lit", on && el.dataset.f === "1");
    for (const el of $$("#events .ev")) el.classList.remove("lit");
  }
  const markPinned = () => $$("#side-stats [data-s]").forEach((cell) => cell.classList.toggle("pinned", filterOn({ type: "stat", val: cell.dataset.s })));
  $$("#side-stats [data-s]").forEach((el) => {
    el.title = "Click to step through these. Right-click to step through only these";
    el.onmouseenter = () => spotlight("s", el.dataset.s, !r.filters.length);
    el.onmouseleave = restoreSpot;
    el.onclick = () => toggleFilter({ type: "stat", val: el.dataset.s });
    el.oncontextmenu = (ev) => { ev.preventDefault(); soloFilter({ type: "stat", val: el.dataset.s }); };
  });
  // timeline: shows exactly what the list on the right shows.
  const tl = $("#tl"); const span = b - a;
  const pct = (t) => Math.max(0, Math.min(100, ((t - a) / span) * 100));
  function drawTimeline() {
    const parts = [`<div class="track"></div>`];
    for (const c of view.chunks.filter((c) => c.exists && c.end_ms > a && c.start_ms < b)) parts.push(`<div class="footage" style="left:${pct(c.start_ms)}%;width:${pct(c.end_ms) - pct(c.start_ms)}%"></div>`);
    parts.push(`<div class="played" id="played"></div>`);
    if (r.matchIdx === -1 && s.matches.length > 1) for (const m of s.matches) parts.push(`<div class="round-div" style="left:${pct(m.started_ms)}%"><span>${esc(m.label)}</span></div>`);
    for (const it of items()) {
      const lk = itemKey(it);
      if (!legendOn(lk)) continue;
      const dp = `data-p="${esc(itemPlayers(it).join("|"))}" data-k="${lk}" data-s="${itemStats(it).join(" ")}" data-f="${r.filters.length && passes(it) ? 1 : 0}"`;
      if (it.type === "mine") {
        const e = it;
        if (gone(e)) continue;
        const tip = `${clock(e.t_ms - origin)} ${e.kind}${e.detail && !/^(Missed|Added)/.test(e.detail) ? " · " + esc(e.detail) : ""}`;
        if (e.status === "inferred" && e.range_start_ms != null) {
          parts.push(`<div class="inf ${e.kind}" data-k="missed" style="left:${pct(e.range_start_ms)}%;width:${Math.max(0.4, pct(e.t_ms) - pct(e.range_start_ms))}%" title="${e.kind === "elim" ? "Missed elim" : "Missed death"} somewhere in this window"></div>`);
        } else if (e.kind === "elim" || e.kind === "death") {
          parts.push(`<div class="mk ti ${e.kind} me ${e.status}" ${dp} style="left:${pct(e.t_ms)}%;color:${teamRgb(e.team)}" data-t="${e.t_ms}" title="${tip}"></div>`);
        } else if (e.kind === "bookmark") {
          parts.push(`<div class="mk bookmark" style="left:${pct(e.t_ms)}%" data-t="${e.t_ms}" title="${tip}"></div>`);
        }
      } else if (it.type === "kill") {
        const k = it.k;
        if (k.revive) {
          // Yours: a blue cross on your rows (top = you revived someone, bottom =
          // you were revived). Teammates': a small blue dot on the bottom row.
          const side = reviveSide(k, it.match);
          const tip = `${clock(k.t_ms - origin)} ${side === "you" ? "You revived " + esc(k.victim || "?") : side === "me" ? esc(k.killer || "?") + " revived you" : esc(k.killer || "?") + " revived " + esc(k.victim || "?")}`;
          if (side === "mate") parts.push(`<div class="mk tdot death" ${dp} style="left:${pct(k.t_ms)}%;background:var(--rez);color:var(--rez)" data-t="${k.t_ms}" title="${tip}"></div>`);
          else parts.push(`<div class="mk rz ${side === "you" ? "up" : "down"}" ${dp} style="left:${pct(k.t_ms)}%" data-t="${k.t_ms}" title="${tip}">✚</div>`);
          continue;
        }
        const tip = k.self_kill ? `${clock(k.t_ms - origin)} ${esc(k.victim || "?")} eliminated themselves` : `${clock(k.t_ms - origin)} ${esc(k.killer || "?")} › ${esc(k.victim || "?")}`;
        if (k.team_involved) {
          // Teammates: small dots either side of the line, so your own
          // (on-video) markers stand out. Same rows as yours: elims top, deaths bottom.
          const ourKill = k.killer_team === "blue";
          parts.push(`<div class="mk tdot ${ourKill ? "elim" : "death"}" ${dp} style="left:${pct(k.t_ms)}%;background:${teamRgb(ourKill ? k.victim_team : k.killer_team)};color:${teamRgb(ourKill ? k.victim_team : k.killer_team)}" data-t="${k.t_ms}" title="${tip}"></div>`);
        }
      } else {
        const le = it.le; const m = it.match;
        if (le.kind === "wipe") parts.push(`<div class="mk wipe" data-k="wipe" style="left:${pct(le.t_ms)}%;border-color:${teamRgb(le.team)}" data-t="${le.t_ms}" title="${clock(le.t_ms - origin)} ${esc(teamLabel(m, le.team))} wiped"><span style="background:${teamRgb(le.team)}">W</span></div>`);
        else parts.push(`<div class="mk lobbydot" ${dp} style="left:${pct(le.t_ms)}%" data-t="${le.t_ms}" title="${clock(le.t_ms - origin)} ${esc(le.player || "")} ${le.kind}"></div>`);
      }
    }
    parts.push(`<div class="clip-band" id="clip-band" hidden></div><div class="head" id="head"></div><div class="hover" id="hov" hidden></div>`);
    tl.innerHTML = parts.join("");
    clipTool.band();
    $("#legend").innerHTML = legendHtml(r.filter);
    const relegend = () => { const cap = Motion.capture("#events"); drawEvents(); drawTimeline(); applyFocus(); Motion.flip(cap); };
    $("#legend .lg-reset").onclick = () => { resetLegend(); relegend(); };
    $$("#legend .lg").forEach((btn) => {
      const k = btn.dataset.k;
      // Left-click: hide/show just this. Right-click: show only this.
      btn.onclick = () => { setLegendOn(k, !legendOn(k)); relegend(); };
      btn.oncontextmenu = (ev) => {
        ev.preventDefault();
        for (const b of $$("#legend .lg")) setLegendOn(b.dataset.k, b.dataset.k === k);
        relegend();
      };
      btn.onmouseenter = () => spotlight("k", k);
      btn.onmouseleave = restoreSpot;
    });
    updatePlayhead(nowAbs);
  }
  const tAt = (ev) => { const rc = tl.getBoundingClientRect(); return a + ((ev.clientX - rc.left) / rc.width) * span; };
  tl.onmousemove = (ev) => { const h = $("#hov"); h.hidden = false; h.style.left = ((ev.clientX - tl.getBoundingClientRect().left)) + "px"; h.textContent = clock(tAt(ev) - origin); };
  tl.onmouseleave = () => ($("#hov").hidden = true);
  tl.onclick = (ev) => { const mk = ev.target.closest(".mk"); footage.seek(mk ? Number(mk.dataset.t) - LEAD() : tAt(ev)); };

  function updatePlayhead(abs) {
    if (abs == null || !$("#head")) return;
    if (boardRound(abs) !== boardShown) { const cap = Motion.capture("#board"); drawBoard(abs); Motion.flip(cap, { enter: "side", exit: "side" }); }
    const p = pct(abs);
    $("#head").style.left = p + "%";
    $("#played").style.width = p + "%";
    $("#time").innerHTML = `<b>${clock(abs - origin)}</b> / ${clock(b - 10000 - origin)}`;
    // highlight the latest event at/just before the playhead
    let best = null;
    for (const row of $$("#events .ev")) { const t = Number(row.dataset.t); if (t <= abs + 500) best = row; row.classList.remove("now"); }
    // Follow playback in the feed, but leave it alone while the mouse is on it
    // or it was just scrolled by hand.
    const feed = $("#events");
    if (best && best !== updatePlayhead._last && !footage.v.paused && !document.getElementById("who-pop") && !feed.matches(":hover") && Date.now() - (feed._touched || 0) > 8000) revealIn(feed, best);
    updatePlayhead._last = best;
    if (best) best.classList.add("now");
    // The highlight glides to the current row.
    const ind = $("#events .now-ind");
    if (ind) {
      ind.hidden = !best;
      if (best) { ind.style.height = best.offsetHeight + "px"; ind.style.transform = `translateY(${best.offsetTop}px)`; }
    }
  }

  // events list
  function drawEvents() {
    const list = feedItems(); const el = $("#events");
    if (!list.length) { el.innerHTML = `<div class="empty" style="border:0">${r.filters.length ? "Nothing matches these filters." : "Nothing here for this view."}</div>`; return; }
    let html = ""; let lastMatch = null;
    list.forEach((it, idx) => {
      if (r.matchIdx === -1 && it.match !== lastMatch) { html += `<div class="ev-round">${esc(it.match.label)}</div>`; lastMatch = it.match; }
      let stTag = "", acts = "", cls = it.type, title = "", whoBtn = "";
      if (it.type === "mine") {
        const e = it;
        stTag = e.status === "confirmed" ? "" : e.status === "inferred" ? `<span class="st inferred">scoreboard</span>` : e.status === "disputed" ? `<span class="st disputed" title="The scoreboard shows fewer than detected; this one probably isn't real">doubtful</span>` : gone(e) ? (e.status === "duplicate" ? `<span class="st removed" title="The same one read twice">duplicate</span>` : e.status === "misread" ? `<span class="st removed" title="A teammate's revive read as an elimination">misread</span>` : `<span class="st removed">removed</span>`) : "";
        acts = e.status === "inferred" ? "" : gone(e) ? `<button class="icon-btn" data-act="restore" title="Restore" aria-label="Restore">${ico("undo-2")}</button>` : `<button class="icon-btn" data-act="remove" title="Not real: remove" aria-label="Not real: remove">${ico("x")}</button>`;
        // Elims and deaths: name the other player by hand. Always shown when
        // nobody is named; on hover otherwise (to correct a name).
        if ((e.kind === "elim" || e.kind === "death") && e.status !== "inferred" && !gone(e) && !view.live) {
          if (!e.team && askChip(e)) whoBtn = "";
          else if (!e.team) whoBtn = `<button class="who-btn" data-who="1" title="Who was it?">${ICON.pencil}</button>`;
          else acts = `<button class="icon-btn pen" data-who="1" title="Change who it was">${ICON.pencil}</button>` + acts;
        }
        cls += " " + e.status;
        title = `Detected via ${srcLabel[e.source] || e.source}, ${(e.confidence * 100).toFixed(0)}% confidence`;
      }
      html += `<div class="ev ${cls}" data-fk="${evKey(it)}" data-t="${it.t_ms}" data-i="${idx}" data-p="${esc(itemPlayers(it).join("|"))}" data-k="${itemKey(it)}" data-s="${itemStats(it).join(" ")}" ${it.type === "mine" ? `data-id="${it.id}"` : ""} title="${esc(title)}">
        <span class="t">${clock(it.t_ms - origin)}</span><span class="icw">${itemIcon(it)}</span>
        <span class="what">${itemLabel(it, origin)}${whoBtn}${stTag}</span><span class="acts">${view.live ? "" : acts}</span></div>`;
    });
    el.innerHTML = html + `<div class="now-ind" hidden></div>`;
    updatePlayhead._last = null;
    $$(".ev", el).forEach((row) => {
      row.onclick = async (ev) => {
        const who = ev.target.closest("[data-who]");
        if (who) { ev.stopPropagation(); openWho(row, list[Number(row.dataset.i)]); return; }
        const ask = ev.target.closest("[data-ask]");
        if (ask) { ev.stopPropagation(); r.ask = { done: 0, view: "ask", first: ask.dataset.ask }; drawAsk(r); return; }
        const act = ev.target.closest("[data-act]");
        if (act) {
          ev.stopPropagation();
          try { r.view = blueVsRed(await invoke("update_event", { sessionId: s.id, eventId: Number(row.dataset.id), action: act.dataset.act })); }
          catch (err) { toast(esc(err)); return; }
          const t = footage?.abs(); if (!drawReport("edit") && t) footage.seek(t, false);
          return;
        }
        const it = list[Number(row.dataset.i)];
        const t = it.type === "mine" && it.status === "inferred" && it.range_start_ms ? it.range_start_ms : it.t_ms;
        footage.seek(t - LEAD(), true);
      };
    });
  }
  // Who-was-it picker: the players it can have been (the other teams; for a
  // death, also your teammates, whose gas and explosives hurt you, and
  // yourself: the map, your own explosives). Opening it plays the moment so it
  // can be watched.
  function openWho(row, e) {
    closeWho();
    const m = e.match || s.matches.find((x) => x.events.some((y) => y.id === e.id));
    const me = playerName(m);
    const own = (m?.lobby?.teams || []).find((t) => t.own);
    const mates = e.kind === "death" && own ? own.players.filter((n) => n !== me) : [];
    const teams = (m?.lobby?.teams || []).filter((t) => !t.own).concat(mates.length ? [{ ...own, players: mates, name: "Your team" }] : []);
    const isCur = (n) => e.detail === n && !!e.team;
    const pick = (n, slot) => `<button class="wp-p ${isCur(n) ? "cur" : ""}" data-n="${esc(n)}"><i style="background:${teamRgb(slot)}"></i>${esc(n)}</button>`;
    let html = teams.map((t) => `<div class="wp-team"><div class="wp-th" style="color:${teamText(t.slot)}">${esc(t.name || teamLabel(m, t.slot))}</div>${t.players.map((n) => pick(n, t.slot)).join("")}</div>`).join("");
    if (!teams.length) html = `<div class="note" style="padding:8px">No players were read for this round.</div>`;
    const self = e.kind === "death" && me ? `<button class="wp-p wp-self ${isCur(me) ? "cur" : ""}" data-n="${esc(me)}"><i style="background:${teamRgb("blue")}"></i>Myself</button>` : "";
    const auto = e.user_who ? `<button class="wp-auto" data-auto="1">Back to automatic</button>` : "";
    const pop = document.createElement("div");
    pop.className = "who-pop"; pop.id = "who-pop";
    pop.innerHTML = `<div class="wp-head">${e.kind === "elim" ? "Who did you eliminate?" : "Who eliminated you?"}</div><div class="wp-grid">${html}</div>${self || auto ? `<div class="wp-foot">${self}<span class="spacer"></span>${auto}</div>` : ""}`;
    document.body.appendChild(pop);
    const rb = row.getBoundingClientRect(), pw = pop.offsetWidth, ph = pop.offsetHeight;
    pop.style.left = Math.max(8, Math.min(innerWidth - pw - 8, rb.right - pw)) + "px";
    pop.style.top = (rb.bottom + ph + 8 < innerHeight ? rb.bottom + 4 : Math.max(8, rb.top - ph - 4)) + "px";
    row.classList.add("editing");
    pop.onclick = async (ev) => {
      ev.stopPropagation();
      const b = ev.target.closest("[data-n], [data-auto]"); if (!b) return;
      const name = b.dataset.auto ? null : b.dataset.n;
      closeWho();
      try { r.view = blueVsRed(await invoke("set_event_who", { sessionId: s.id, eventId: e.id, who: name })); }
      catch (err) { toast(esc(err)); return; }
      const t = footage?.abs(); const playing = footage && !footage.v.paused;
      if (!drawReport("edit") && t != null) footage.seek(t, playing);
    };
    setTimeout(() => document.addEventListener("click", closeWho, { once: true }));
    // It's placed against the row: anything scrolling under it closes it.
    const onScroll = (ev) => { if (!pop.contains(ev.target)) { closeWho(); removeEventListener("scroll", onScroll, true); } };
    addEventListener("scroll", onScroll, true);
    footage.seek(e.t_ms - LEAD(), true);
  }
  function closeWho() { closeWhoPop(); $$("#events .ev.editing").forEach((x) => x.classList.toggle("editing", false)); }
  drawEvents();
  drawTimeline();
  clipTool.draw();
  drawBoard();
  markPinned(); drawFilters(); restoreSpot();
  if (!view.live) drawCosts(r, origin);
  drawAsk(r);
  if ($("#ask-answers")) $("#ask-answers").onclick = () => { $("#view-menu").hidden = true; r.ask = { done: 0, view: "answers" }; drawAsk(r); };
  $$("[data-side]").forEach((x) => (x.onclick = () => {
    r.side = x.dataset.side;
    $(".feedbox").classList.toggle("costing", r.side === "cost");
    $$("[data-side]").forEach((y) => { y.classList.toggle("active", y === x); y.setAttribute("aria-pressed", y === x); });
  }));

  // Post-match scoreboard for the selected round (the last one for the whole
  // game). Hovering a player highlights everything involving them.
  let focus = null;
  function spotlight(attr, val, scroll = true) {
    const on = (el) => attr && (el.dataset[attr] || "").split(" ").includes(val);
    for (const box of [tl, $("#events")]) box.classList.toggle("spot", !!attr);
    for (const el of $$("#tl .mk, #tl .inf, #events .ev")) el.classList.toggle("lit", !!attr && on(el));
    if (attr && scroll) { const first = $("#events .ev.lit"); if (first) revealIn($("#events"), first); }
  }
  function applyFocus() {
    const on = (el) => focus != null && (el.dataset.p || "").split("|").includes(focus);
    tl.classList.toggle("focus", focus != null);
    $("#events").classList.toggle("focus", focus != null);
    for (const el of $$("#tl .mk, #events .ev")) el.classList.toggle("hl", on(el));
  }
  // The round shown in the scoreboard: the selected one, or in "Whole game"
  // the round under the playhead (the last round before playback starts).
  function boardRound(abs) {
    if (r.matchIdx >= 0) return r.matchIdx;
    if (abs == null) return s.matches.length - 1;
    let i = 0;
    s.matches.forEach((m, k) => { if (abs >= m.started_ms - 5000) i = k; });
    return i;
  }
  var boardShown = -1; // var: read by updatePlayhead before this line runs
  // Rounds have different numbers of teams (4 in knockouts, 2 in a final):
  // the panel keeps the height of the largest round so the page doesn't jump.
  var boardMinH = null;
  function drawBoard(abs = footage?.abs?.()) {
    const el = $("#board"); if (!el) return;
    if (boardMinH == null && s.matches.length > 1) {
      boardMinH = 0;
      el.style.minHeight = "";
      s.matches.forEach((_, k) => { paintBoard(k); boardMinH = Math.max(boardMinH, el.offsetHeight); });
    }
    paintBoard(boardRound(abs));
    if (boardMinH) el.style.minHeight = boardMinH + "px";
  }
  function paintBoard(idx) {
    boardShown = idx;
    const m = s.matches[boardShown];
    const el = $("#board");
    if (!m || !m.lobby?.teams?.length) { el.innerHTML = ""; return; }
    const mine = m.events.filter((e) => !gone(e) && e.status !== "inferred" && e.status !== "disputed");
    const vs = (n) => ({ e: mine.filter((e) => e.kind === "elim" && e.detail === n).length, d: mine.filter((e) => e.kind === "death" && e.detail === n).length });
    const teamF = (t) => ({ type: "team", val: t.name || teamLabel(m, t.slot), slot: t.slot, mi: idx, members: [...t.players] });
    const versus = (n) => {
      const c = vs(n);
      const one = (kind, k, tip) => (k ? `<button class="rel ${filterOn({ type: "vs", kind, val: n }) ? "on" : ""}" data-vs="${kind}" title="${tip} ${k}×. Click to step through these, right-click for only these"><i class="ti ${kind}"></i>${k}</button>` : "");
      return one("elim", c.e, "You eliminated them") + one("death", c.d, "They eliminated you");
    };
    const { teams, html } = boardHtml(s, m, {
      title: esc([s.matches.length > 1 ? m.label : "", m.map || ""].filter(Boolean).join(" · ")),
      player: (n) => (filterOn({ type: "player", val: n }) ? "picked" : ""),
      team: (t) => (filterOn(teamF(t)) ? "picked" : ""),
      versus,
    });
    el.innerHTML = `<div class="board">${html}</div>`;
    $$(".bp", el).forEach((row) => {
      row.onmouseenter = () => { focus = row.dataset.p; row.classList.add("on"); applyFocus(); };
      row.onmouseleave = () => { focus = null; row.classList.remove("on"); applyFocus(); };
      const pick = (ev) => {
        const vs = ev.target.closest("[data-vs]");
        return vs ? { type: "vs", kind: vs.dataset.vs, val: row.dataset.p } : { type: "player", val: row.dataset.p };
      };
      row.onclick = (ev) => toggleFilter(pick(ev));
      row.oncontextmenu = (ev) => { ev.preventDefault(); soloFilter(pick(ev)); };
    });
    $$(".bt", el).forEach((row) => {
      const f = teamF(teams[Number(row.dataset.ti)]);
      row.onmouseenter = () => { for (const r2 of $$(".bp", el)) if (f.members.includes(r2.dataset.p)) r2.classList.add("on"); };
      row.onmouseleave = () => { for (const r2 of $$(".bp.on", el)) r2.classList.remove("on"); };
      row.onclick = () => toggleFilter(f);
      row.oncontextmenu = (ev) => { ev.preventDefault(); soloFilter(f); };
    });
  }

  const jumpEvent = (dir, kind) => {
    const cur = footage.abs() ?? a;
    // Only what's showing on the timeline (legend toggles apply). A missed
    // band jumps to the start of its window.
    const at = (e) => (e.type === "mine" && e.status === "inferred" && e.range_start_ms ? e.range_start_ms : e.t_ms);
    const list = (kind ? rangeItems("key").filter((e) => e.kind === kind) : items().filter((it) => legendOn(itemKey(it)) && passes(it)))
      .filter((e) => !gone(e))
      .sort((x, y) => at(x) - at(y));
    const target = dir > 0 ? list.find((e) => at(e) - LEAD() > cur + 800) : [...list].reverse().find((e) => at(e) - LEAD() < cur - 1500);
    if (target) footage.seek(at(target) - LEAD(), true);
  };
  $("#b-play").onclick = () => { if (footage.cur < 0) footage.seek(origin - 5000, true); else footage.toggle(); };
  $("#b-next").onclick = () => jumpEvent(1);
  $("#b-prev").onclick = () => jumpEvent(-1);
  // Speed: a small menu above the button.
  const setSpeed = (x) => {
    video.playbackRate = x; $("#speed").textContent = `${x}x`; $("#speed").classList.toggle("on", x !== 1);
    $$("#speed-menu button").forEach((b) => b.classList.toggle("active", Number(b.dataset.v) === x));
  };
  setSpeed(video.playbackRate || 1);
  $("#speed").onclick = (ev) => { ev.stopPropagation(); $("#add-menu").hidden = true; $("#speed-menu").hidden = !$("#speed-menu").hidden; };
  $$("#speed-menu button").forEach((b) => (b.onclick = (ev) => { ev.stopPropagation(); setSpeed(Number(b.dataset.v)); $("#speed-menu").hidden = true; }));
  // Click the video to play/pause (single click waits briefly so a double
  // click can mean fullscreen instead).
  let clickTimer = null;
  const flash = (txt) => { const f = $("#flash"); f.innerHTML = txt; f.hidden = false; f.classList.remove("go"); void f.offsetWidth; f.classList.add("go"); clearTimeout(flash._t); flash._t = setTimeout(() => (f.hidden = true), 600); };
  $("#player").onclick = (ev) => {
    if (ev.detail > 1) return;
    clearTimeout(clickTimer);
    clickTimer = setTimeout(() => { $("#b-play").click(); flash(video.paused ? ICON.pause : ICON.play); }, 220);
  };
  $("#player").ondblclick = () => { clearTimeout(clickTimer); toggleFullscreen(); };
  $("#b-fs").onclick = () => toggleFullscreen();
  $("#b-fs").innerHTML = document.fullscreenElement ? ICON.fsExit : ICON.fs;
  // Fullscreen: the timeline and controls float over the video and fade out
  // after a moment without the mouse moving (while playing).
  {
    const stage = $(".stage"); let idleT = null;
    const wake = () => {
      stage.classList.remove("idle"); clearTimeout(idleT);
      idleT = setTimeout(() => { if (document.fullscreenElement === stage && !video.paused && !stage.querySelector(".hud:hover")) stage.classList.add("idle"); }, 2500);
    };
    stage.addEventListener("mousemove", wake);
    video.addEventListener("pause", wake);
    video.addEventListener("play", wake);
    video._off = () => { video.removeEventListener("pause", wake); video.removeEventListener("play", wake); clearTimeout(idleT); };
  }
  $("#b-clip").onclick = () => clipTool.toggle();
  {
    const [a, b] = reportRange(), list = (view.moments || []).filter((m) => m.to_ms > a && m.from_ms < b), box = $("#game-moments");
    box.innerHTML = list.length ? `<b>Best moments</b>${list.slice(0, 8).map((m, i) => `<button class="chip" data-mo="${i}" title="${esc(momentWhy(m))}">${esc(momentName(m))} <small>${clock(m.from_ms - origin)}</small></button>`).join("")}` : "";
    $$("[data-mo]", box).forEach((x) => (x.onclick = () => clipTool.pick(list[+x.dataset.mo])));
  }
  const addAt = async (kind) => {
    const t = footage.abs(); if (t == null) { toast("Start playback first, then add at the playhead."); return; }
    try { r.view = blueVsRed(await invoke("add_event", { sessionId: s.id, tMs: Math.round(t), kind })); } catch (err) { toast(esc(err)); return; }
    if (!drawReport("edit")) footage.seek(t, false);
  };
  $("#b-add").onclick = (ev) => { ev.stopPropagation(); $("#speed-menu").hidden = true; $("#add-menu").hidden = !$("#add-menu").hidden; };
  for (const [id, kind] of [["#a-elim", "elim"], ["#a-death", "death"], ["#a-mark", "bookmark"]]) $(id).onclick = (ev) => { ev.stopPropagation(); $("#add-menu").hidden = true; addAt(kind); };
  $$(".chip[data-m]").forEach((c) => (c.onclick = () => { const i = Number(c.dataset.m); if (i === r.matchIdx) return; r.matchIdx = i; drawReport("round"); }));
  const redraw = () => { const cap = Motion.capture("#events"); drawEvents(); drawTimeline(); applyFocus(); Motion.flip(cap); };
  $$(".chip[data-f]").forEach((c) => (c.onclick = () => { r.filter = c.dataset.f; $$(".chip[data-f]").forEach((x) => x.classList.toggle("active", x === c)); redraw(); }));
  $("#view-menu-btn").onclick = (ev) => { ev.stopPropagation(); $("#view-menu").hidden = !$("#view-menu").hidden; };
  $("#view-menu").onclick = (ev) => ev.stopPropagation();
  if (!state.reportMenuWired) {
    state.reportMenuWired = true;
    document.addEventListener("click", () => { for (const id of ["#view-menu", "#speed-menu", "#add-menu"]) { const m = $(id); if (m) m.hidden = true; } });
  }
  $("#pref-showall").onchange = (ev) => { viewPrefs.set("showAll", ev.target.checked); redraw(); };

  document.onkeydown = (e) => {
    if (e.target.matches("input, select, textarea")) return;
    const step = e.shiftKey ? 1000 : 5000;
    const speeds = [0.5, 1, 1.5, 2];
    switch (e.key) {
      case " ": e.preventDefault(); $("#b-play").click(); break;
      case "ArrowRight": e.preventDefault(); footage.seek((footage.abs() ?? a) + step); break;
      case "ArrowLeft": e.preventDefault(); footage.seek((footage.abs() ?? a) - step); break;
      case "n": case "N": jumpEvent(1); break;
      case "p": case "P": jumpEvent(-1); break;
      case "e": case "E": jumpEvent(1, "elim"); break;
      case "d": case "D": jumpEvent(1, "death"); break;
      case "f": case "F": toggleFullscreen(); break;
      case "c": case "C": if (!e.ctrlKey && !$("#b-clip").disabled) clipTool.toggle(); break;
      case "i": case "I": if (r.clip) clipTool.set("in"); break;
      case "o": case "O": if (r.clip) clipTool.set("out"); break;
      case "Escape": if (r.clip && !document.fullscreenElement) clipTool.close(); break;
      case "m": case "M": $("#b-mute").click(); break;
      case "]": case "[": {
        let i = speeds.indexOf(video.playbackRate); i = Math.max(0, Math.min(speeds.length - 1, i + (e.key === "]" ? 1 : -1)));
        setSpeed(speeds[i]); break;
      }
    }
  };

  // Initial position: start of the selected range (or first event). A kept
  // player stays put unless the new round doesn't include where it is.
  if (keep) {
    const t = footage.abs();
    if (hint === "round" && (t == null || t < a || t > b)) footage.seek(origin - 5000, !video.paused);
    else if (t != null) updatePlayhead(t);
  } else if (view.chunks.some((c) => c.exists)) footage.seek(origin - 5000, false);
  else gap.hidden = false, gap.textContent = tr(view.session.footage_deleted ? "Footage for this game was deleted to free up space. Stats are still here." : "No footage was recorded for this game.");
}

function lobbyPanel(s) {
  return s.matches.filter((m) => m.lobby?.teams?.length)
    .map((m) => `<div class="board">${boardHtml(s, m, { title: esc([s.matches.length > 1 ? m.label : "", m.map || ""].filter(Boolean).join(" · ")) }).html}</div>`).join("");
}

function drawStats() {
  const s = state.report.view.session; const body = $("#tab-body");
  const rows = s.matches.map((m) => {
    const st = m.stats; const dur = m.ended_ms ? clock(m.ended_ms - m.started_ms) : "—";
    const res = { victory: "Won", out: "Out", advance: "Advanced", generic: "Ended" }[m.end_kind] || "—";
    return `<tr><td>${esc(m.label)}</td><td>${res}</td><td>${dur}</td><td class="e">${st.elims}</td><td class="d">${st.deaths}</td><td>${st.assists}</td><td>${st.revives}</td><td>${kd(st.elims, st.deaths)}</td>
      <td>${st.combat ?? "—"}</td><td>${st.support ?? "—"}</td><td>${st.objective ?? "—"}</td><td>${money(st.team_cash)}</td><td>${st.calibrated ? st.scoreboard_reads : "—"}</td></tr>`;
  }).join("");
  const t = s.totals;
  // With one round the sum would repeat the row above it.
  const total = s.matches.length === 1 ? "" : `<tr class="total"><td>Game</td><td></td><td>${s.ended_ms ? clock(s.ended_ms - s.started_ms) : ""}</td><td class="e">${t.elims}</td><td class="d">${t.deaths}</td><td>${t.assists}</td><td>${t.revives}</td><td>${kd(t.elims, t.deaths)}</td><td>${t.combat ?? "—"}</td><td>${t.support ?? "—"}</td><td>${t.objective ?? "—"}</td><td>${money(t.team_cash)}</td><td>${t.scoreboard_reads || "—"}</td></tr>`;
  const mini = (m) => {
    const end = m.ended_ms ?? (m.events.length ? m.events[m.events.length - 1].t_ms : m.started_ms + 1);
    const span = Math.max(1, end - m.started_ms); const x = (tt) => (((tt - m.started_ms) / span) * 1000).toFixed(1);
    const marks = m.events.filter((e) => !gone(e) && e.status !== "disputed").map((e) => {
      const jump = `class="jump" data-t="${e.status === "inferred" ? e.range_start_ms ?? e.t_ms : e.t_ms}"`;
      const tip = `<title>${clock(e.t_ms - m.started_ms)} ${esc(e.kind)}${e.detail && e.team ? " · " + esc(e.detail) : ""}</title>`;
      if (e.status === "inferred") return `<rect ${jump} x="${x(e.range_start_ms ?? e.t_ms)}" y="${e.kind === "elim" ? 4 : 22}" width="${Math.max(3, x(e.t_ms) - x(e.range_start_ms ?? e.t_ms))}" height="6" fill="var(--inferred)" opacity=".45">${tip}</rect>`;
      // A wider invisible strip around each mark makes it easy to hit.
      if (e.kind === "elim") return `<g ${jump}>${tip}<rect x="${x(e.t_ms) - 6}" y="0" width="16" height="16" fill="transparent"/><rect x="${x(e.t_ms)}" y="2" width="4" height="12" rx="1" fill="var(--elim)"/></g>`;
      if (e.kind === "death") return `<g ${jump}>${tip}<rect x="${x(e.t_ms) - 6}" y="18" width="16" height="16" fill="transparent"/><rect x="${x(e.t_ms)}" y="20" width="4" height="12" rx="1" fill="var(--death)"/></g>`;
      return "";
    }).join("");
    return `<svg class="mini" viewBox="0 0 1004 34" preserveAspectRatio="none"><rect x="0" y="16" width="1004" height="2" fill="var(--line-2)"/>${marks}</svg>`;
  };
  body.innerHTML = `<div class="stack">
    <div class="panel"><table class="stats">
      <thead><tr><th>${esc(tr("Round"))}</th><th>${esc(tr("Result"))}</th><th>${esc(tr("Length"))}</th><th>${esc(tr("Elims"))}</th><th>${esc(tr("Deaths"))}</th><th>${esc(tr("Assists"))}</th><th>${esc(tr("Revives"))}</th><th>${esc(tr("K/D"))}</th><th>${esc(tr("Combat"))}</th><th>${esc(tr("Support"))}</th><th>${esc(tr("Objective"))}</th><th>${esc(tr("Team cash"))}</th><th>${esc(tr("Scoreboard"))}</th></tr></thead>
      <tbody>${rows}${total}</tbody>
    </table></div>
    <div class="panel"><h2>${esc(tr("Timeline"))}</h2>
      ${s.matches.map((m) => `<div style="margin-bottom:12px"><div class="row note"><b style="color:var(--text)">${esc(m.label)}</b><span class="spacer"></span><span>${clock(0)}</span>–<span>${m.ended_ms ? clock(m.ended_ms - m.started_ms) : "…"}</span></div>${mini(m)}</div>`).join("")}
      <div class="legend"><span><i style="background:var(--elim)"></i>${esc(tr("Elim (top)"))}</span><span><i style="background:var(--death)"></i>${esc(tr("Death (bottom)"))}</span><span><i style="background:var(--inferred)"></i>${esc(tr("Missed by detection"))}</span></div>
    </div>
    ${lobbyPanel(s)}
    <div class="panel"><h2>${esc(tr("How these numbers were worked out"))}</h2>
      ${s.notes?.length ? `<ul class="note">${s.notes.map((n) => `<li>${esc(n)}</li>`).join("")}</ul>` : ""}
    </div>
    <div class="panel"><h2>${esc(tr("Event log"))}</h2><table class="stats"><thead><tr><th>${esc(tr("Round"))}</th><th>${esc(tr("Time"))}</th><th>${esc(tr("Event"))}</th><th>${esc(tr("Detail"))}</th><th>${esc(tr("Source"))}</th><th>${esc(tr("Confidence"))}</th><th>${esc(tr("Status"))}</th></tr></thead><tbody>
      ${s.matches.flatMap((m) => m.events.map((e) => `<tr class="jump" data-t="${e.status === "inferred" ? e.range_start_ms ?? e.t_ms : e.t_ms}"><td>${esc(m.label)}</td><td>${clock(e.t_ms - m.started_ms)}</td><td>${esc(e.kind)}</td><td style="text-align:left">${esc(e.detail || "")}</td><td>${esc(srcLabel[e.source] || e.source)}</td><td>${(e.confidence * 100).toFixed(0)}%</td><td>${esc(e.status)}</td></tr>`)).join("") || `<tr><td colspan="7" class="note">${esc(tr("No events."))}</td></tr>`}
    </tbody></table></div>
  </div>`;
  // Timeline marks and log rows open the replay at that moment.
  $$(".jump", body).forEach((el) => (el.onclick = () => {
    const t = Number(el.dataset.t), r = state.report;
    if (r.matchIdx >= 0) { let i = 0; s.matches.forEach((m, k) => { if (t >= m.started_ms - 5000) i = k; }); r.matchIdx = i; }
    r.tab = "replay"; drawReport();
    footage?.seek(t - LEAD(), true);
  }));
}

// ------------------------------------------------------------- settings
// The default device, the microphones present, and the chosen one even while
// it's unplugged (by the name it had when chosen).
function micOptions(list, chosen, chosenName) {
  const opts = [["", "Default"], ...list.map((d) => [d.id, d.name])];
  if (chosen && !list.some((d) => d.id === chosen)) opts.push([chosen, chosenName || chosen]);
  return opts.map(([id, name]) => `<option value="${esc(id)}" ${id === (chosen || "") ? "selected" : ""}>${esc(name)}</option>`).join("");
}

// Settings: one column of sections with a sticky index that follows
// the scroll. Every change saves at once (text and number fields when they're
// committed, so a half-typed storage limit never deletes footage). Controls
// that depend on a toggle sit nested under it and fold away when it's off.
const QUALITIES = [["low", "Low", "720p30", 1.2], ["medium", "Medium", "900p30", 2.3], ["high", "High", "1080p60", 4.5], ["max", "Max", "1440p120", 18]];
// An AV1 recording next to an H.264 one (AV1_SIZE in settings.rs).
const AV1_SIZE = 0.7;
const gbPerHour = (q, av1) => (QUALITIES.find((x) => x[0] === q)?.[3] ?? 1.2) * (av1 ? AV1_SIZE : 1);
const gbLabel = (q, av1) => { const n = gbPerHour(q, av1); return `~${n < 10 ? +n.toFixed(1) : Math.round(n)} GB/h`; };
const SET_ICONS = { play: ico("play", "solid"), stop: ico("square", "solid"), chev: ico("chevron-right"), check: ico("check") };

async function renderSettings() {
  const gen = nav.gen;
  await ytRefresh();
  if (!nav.isCurrent(gen)) return;
  const s = (state.settings = await invoke("get_settings"));
  const sw = (id, on, label) => `<label class="switch"><input type="checkbox" id="${id}" ${on ? "checked" : ""} aria-label="${esc(label)}"/></label>`;
  const row = (k, c, cls = "") => `<div class="srow ${cls}">${k}<div class="c">${c}</div></div>`;
  const key = (label, sub, forId) => `<${forId ? `label for="${forId}"` : "span"} class="k">${label}${sub ? `<small>${sub}</small>` : ""}</${forId ? "label" : "span"}>`;
  const sec = (id, icon, title, body) => `<section class="ssec" id="s-${id}"><div class="ssec-h">${ico(icon)}<h2>${title}</h2></div>${body}</section>`;
  const rf = s.record_filter || "all", vol = s.mic_volume ?? 100;
  const sections = [
    sec("rec", "video", tr("Recording"), `<div class="slist">
      ${state.records ? row(key(tr("Check recording"), tr("Records 6 seconds and tells you if anything needs fixing")), `<button class="btn" id="run-check">${ico("video")}${esc(tr("Check recording"))}</button>`) : ""}
      ${row(key(tr("In-game name"), "", "f-name"), `<input id="f-name" type="text" placeholder="Name#1234" value="${esc(s.player_name)}"/>`)}
      <div class="srow stack">${key(tr("Quality"))}<div class="qlist" role="radiogroup" aria-label="${esc(tr("Quality"))}">${QUALITIES.map(([v, l, res]) => `<label><input type="radio" name="f-q" value="${v}" ${s.quality === v ? "checked" : ""}/><span class="n">${esc(tr(l))}</span><span>${res}${v === "max" ? `<span class="w" id="f-qwarn" ${s.quality === "max" ? "" : "hidden"}>${esc(tr("FPS cost, very large files"))}</span>` : ""}</span><span class="gb" data-gb="${v}">${gbLabel(v, s.av1)}</span></label>`).join("")}</div></div>
      <div class="srow" id="av1-row" hidden>${key(tr("Smaller recordings (AV1)"), `<span id="av1-why"></span>`)}<div class="c"><button class="btn" id="av1-get" hidden>${ico("download")}${esc(tr("Get it"))}</button><span id="av1-sw">${sw("f-av1", s.av1, tr("Smaller recordings (AV1)"))}</span></div></div>
      <div class="srow stack"><div class="srow-top">${key(tr("Games to record"))}<div class="seg" id="f-rf" role="radiogroup" aria-label="${esc(tr("Games to record"))}">${["all", "ranked", "custom"].map((v) => `<button type="button" data-rf="${v}" role="radio" aria-checked="${rf === v}" class="${rf === v ? "active" : ""}">${esc(tr({ all: "All", ranked: "Ranked only", custom: "Custom" }[v]))}</button>`).join("")}</div></div>
        <div class="modes" id="f-modes" ${rf === "custom" ? "" : "hidden"}>${MODE_GROUPS.map(([title, kind, modes]) => `<div class="mgroup ${kind}"><div class="mg-h">${title}</div>${modes.map(([v, l]) => `<label class="mpick"><span class="mi">${MODE_ICONS[v === "Private Match" ? "private" : kind]}</span><span class="mn">${esc(l)}</span><input type="checkbox" value="${esc(v)}" ${(s.record_modes || ["Ranked", "Cashout"]).some((m) => m === v || (v === "Cashout" && m === "World Tour")) ? "checked" : ""}/><span class="mc" aria-hidden="true"></span></label>`).join("")}</div>`).join("")}</div></div>
    </div>`),
    sec("import", "folder-open", tr("Importing videos"), `<div class="slist">
      ${row(key(tr("How much of your PC it uses"), tr("You can also change this while videos are being read. It always waits while THE FINALS is open.")), `<select id="f-level" aria-label="${esc(tr("How much of your PC it uses"))}">${LEVELS.map(([v, t, why]) => `<option value="${v}" ${v === (s.import_level || "balanced") ? "selected" : ""}>${esc(tr(t))}: ${esc(tr(why))}</option>`).join("")}</select>`)}
    </div>`),
    sec("audio", "volume-2", tr("Audio"), `<div class="slist">
      ${row(key(tr("Game audio")), sw("f-audio", s.record_audio, tr("Game audio")))}
      <div class="kids" id="k-audio"><div>
        ${row(key(tr("Microphone")), sw("f-mic", s.record_mic, tr("Microphone")))}
        <div class="kids" id="k-mic"><div>
          ${row(key(tr("Device"), "", "f-mic-dev"), `<select id="f-mic-dev">${micOptions([], s.mic_device, s.mic_device_name)}</select>`)}
          ${row(key(tr("Volume"), "", "f-mic-vol"), `<input type="range" class="rng" id="f-mic-vol" min="0" max="200" step="5" value="${vol}"/><output id="f-mic-pct">${vol}%</output>`, "mvol")}
          ${row(key(tr("Test")), `<button class="btn" id="mic-test" aria-expanded="false"></button>`)}
          <div class="mon" id="mic-mon"><div><div class="mon-in"><canvas id="mic-wave" role="img" aria-label="Microphone level"></canvas><div class="pk"><b id="mic-pk">0%</b>Peak</div></div></div></div>
          ${row(key(tr("Find when you laugh or shout"), tr("Adds what led up to it to your highlights. Only the times are kept, on this PC.")), sw("f-voice", s.voice_highlights ?? true, tr("Find when you laugh or shout")))}
          ${row(`<span class="k">${esc(tr("Captions from your voice"))}<small id="f-words-n"></small></span>`, sw("f-words", s.captions, tr("Captions from your voice")))}
          ${row(`<span class="k">${esc(tr("Friends on Discord too"))}<small>${esc(tr("Keeps what Discord plays by itself, on this PC, until the match's video goes. Tell your friends they're recorded."))}</small></span>`, sw("f-friends", s.captions_friends, tr("Friends on Discord too")))}
        </div></div>
      </div></div>
    </div>`),
    sec("storage", "hard-drive", tr("Storage"), `<div class="slist">
      ${row(key(tr("Storage limit"), tr("Above it, the oldest matches lose their video first"), "f-cap"), `<input id="f-cap" class="num-in" type="number" min="2" step="5" value="${s.storage_cap_gb}"/><span class="unit">GB</span>`)}
      <div class="srow usage-row"><div class="usage"><div class="bar"><i id="f-ubar"></i></div><div class="lab"><span id="f-ulab"></span><span id="f-uhrs"></span></div></div></div>
      ${row(key(tr("Delete old match videos"), tr("Also when there's space left"), "f-old"), `<select id="f-old">${[...new Set([0, 7, 14, 30, 60, 90, 180, s.clear_after_days || 0])].sort((a, b) => a - b).map((d) => `<option value="${d}" ${d === (s.clear_after_days || 0) ? "selected" : ""}>${d ? esc(tr("After {n}", { n: plural(d, "day") })) : esc(tr("Never"))}</option>`).join("")}</select>`)}
      <div class="srow stack"><p class="st-what"><b>${esc(tr("What gets deleted:"))}</b> ${esc(tr("the full recording of a match, for good, and the highlights in it that you haven't saved."))}<br><b>${esc(tr("What always stays:"))}</b> ${esc(tr("results and stats, saved clips and reels, videos you imported, and matches you keep with the pin in Matches."))}<span id="f-kept"></span></p></div>
      ${row(key(tr("Recordings folder"), "", "f-dir"), `<input id="f-dir" type="text" value="${esc(s.recordings_dir)}"/><button class="btn" id="open-dir">${ico("folder-open")}${esc(tr("Open"))}</button>`)}
    </div>`),
    sec("reports", "file-text", tr("Reports"), `<div class="slist">
      ${row(key(NIGHT_NAME, tr("When you close THE FINALS, makes a vertical video of your best moments, with the music and effects your reels use. It needs at least three good ones. Nothing is posted.")), sw("f-night", s.reel_of_night, NIGHT_NAME))}
      ${row(key(tr("Top 500"), tr("In Diamond 1, compares you with the public leaderboard and saves your score from it")), sw("f-top500", s.top500 !== false, tr("Top 500")))}
      ${row(key(tr("Jump lead-in"), "", "f-lead"), `<input id="f-lead" class="num-in" type="number" min="0" max="30" step="1" value="${s.lead_in_s ?? 5}"/><span class="unit">s</span>`)}
      ${row(`<span class="k">${esc(tr("Learned from your answers"))}<small id="taught-n"></small></span>`, `<button class="btn small ghost" id="taught-x" hidden></button>`)}
      ${row(key(tr("Diagnostics captures"), tr("Screenshots and text-recognition logs")), sw("f-diag", s.diagnostics, tr("Diagnostics captures")))}
    </div>`),
    sec("app", "app-window", tr("App"), `<div class="slist">
      ${row(key(tr("Interface language"), tr("Changes the app's interface. Keep THE FINALS in English so the app can read the screen."), "f-lang"), `<select id="f-lang" aria-label="${esc(tr("Interface language"))}"><option value="en" ${!s.language || s.language === "en" ? "selected" : ""}>English</option><option value="es" ${s.language === "es" ? "selected" : ""}>Español</option><option value="pt-BR" ${s.language === "pt-BR" ? "selected" : ""}>Português (Brasil)</option></select>`)}
      ${row(key(tr("Post-match rating popup"), tr("Shows a small non-activating corner card when a public match ends so you can rate it right away.")), `<button class="btn small ghost" id="test-feel-popup">${ico("eye")}${esc(tr("Preview popup"))}</button>${sw("f-feel-popup", s.post_match_popup !== false, tr("Post-match rating popup"))}`)}
      ${row(key(tr("Popup on secondary monitor"), tr("Show the post-match rating popup on your second screen when available.")), sw("f-feel-mon", !!s.popup_secondary_monitor, tr("Popup on secondary monitor")))}
      ${row(key(tr("Highlight color"), tr("Headers, buttons and what you pick. Saved clips keep their own colors.")), colourRow())}
      ${row(key(tr("Start with Windows"), tr("In the tray")), sw("f-startup", s.start_with_windows, tr("Start with Windows")))}
      ${row(key(tr("Close to tray"), tr("Keeps recording; reopens on your last game")), sw("f-tray", s.close_to_tray, tr("Close to tray")))}
      ${row(`<span class="k">${esc(tr("Check for updates"))}<small id="f-version"></small></span>`, `<button class="btn small ghost" id="check-update">${ico("refresh-cw")}${esc(tr("Check now"))}</button>${sw("f-updates", s.check_updates !== false, tr("Check for updates"))}`)}
      ${ytRow(row, key)}
      ${row(key(tr("Built on Finals Replay"), tr("The open source recorder by QuentinSoftpaw")), `<button class="btn small ghost" id="kofi-full">${ico("heart")}${esc(tr("Support its author on Ko-fi"))}</button>`)}
      ${row(key(tr("Map pictures and rank icons by Embark Studios"), tr("From THE FINALS. VSHUB Clips is a fan project, not made or endorsed by Embark Studios.")), "")}
    </div>`),
    sec("adv", "wrench", tr("Advanced"), `<button class="disc" id="adv-disc" aria-expanded="false" aria-controls="adv">${SET_ICONS.chev}<span id="adv-l">${esc(tr("Show"))}</span></button>
      <div class="slist" id="adv" hidden>
        ${row(key(tr("Game executable"), "", "f-proc"), `<input id="f-proc" type="text" value="${esc(s.game_process)}" style="width:200px"/>`)}
        ${row(key(tr("Chunk length"), "", "f-chunk"), `<input id="f-chunk" class="num-in" type="number" min="30" max="600" step="30" value="${s.chunk_seconds}"/><span class="unit">s</span>`)}
        ${row(key(tr("Capture engine")), `<div class="seg" id="f-engine" role="radiogroup" aria-label="${esc(tr("Capture engine"))}">${[["hardware", "Hardware"], ["standard", "Standard"]].map(([v, l]) => `<button type="button" data-v="${v}" role="radio" aria-checked="${(s.capture_engine === "standard" ? "standard" : "hardware") === v}" class="${(s.capture_engine === "standard" ? "standard" : "hardware") === v ? "active" : ""}">${esc(tr(l))}</button>`).join("")}</div>`)}
        ${row(key(tr("Detection profile")), `<button class="btn" id="open-cfg">${ico("folder-open")}${esc(tr("Open config folder"))}</button>`)}
        <div class="srow"><span class="k">${esc(tr("Overhead"))}<small id="overhead-why"></small></span><div class="c" id="overhead-c"></div></div>
      </div>`),
  ];
  setPage(`<div class="page sc"><div class="sc-head"><h1>${esc(tr("Settings"))}</h1><span class="ver"></span></div>
    <nav class="sidx" aria-label="Settings sections"><div class="sidx-in" id="sidx">${[["rec", "Recording"], ["import", "Importing"], ["audio", "Audio"], ["storage", "Storage"], ["reports", "Reports"], ["app", "App"], ["adv", "Advanced"]].map(([id, l], i) => `<a href="#s-${id}" class="${i ? "" : "on"}">${esc(tr(l))}</a>`).join("")}<span class="ind" id="sidx-ind"></span></div><span class="saved-tag" id="saved" role="status"></span></nav>
    ${state.records ? "" : `<div class="banner"><div><b>Finals Replay is running, so it does the recording.</b> <span class="sub">VSHUB Clips shows its games and leaves its settings alone. To record with VSHUB Clips and the settings here, close Finals Replay and open VSHUB Clips again.</span></div></div>`}
    ${sections.join("")}</div>`);

  wireColours(); wireYtRow(); wireTaught(); wireCapSetting();
  // Saving: the whole form, whenever anything is committed.
  let clearAfter = s.clear_after_days || 0;
  let quality = s.quality, recordFilter = rf, engine = s.capture_engine === "standard" ? "standard" : "hardware";
  const savedTag = $("#saved");
  const flash = (html, err) => { savedTag.innerHTML = html; savedTag.classList.toggle("err", !!err); savedTag.classList.add("show"); clearTimeout(flash.t); if (!err) flash.t = setTimeout(() => savedTag.classList.remove("show"), 1600); };
  const collect = () => {
    const dev = $("#f-mic-dev"), lang = $("#f-lang")?.value || "en";
    return { ...state.settings, player_name: $("#f-name").value.trim(), quality, import_level: $("#f-level").value, storage_cap_gb: Number($("#f-cap").value) || 40, clear_after_days: clearAfter, recordings_dir: $("#f-dir").value.trim(), record_audio: $("#f-audio").checked, av1: $("#f-av1").checked, record_mic: $("#f-mic").checked, mic_device: dev.value, mic_device_name: dev.value ? dev.selectedOptions[0]?.textContent || "" : "", mic_volume: Number($("#f-mic-vol").value), voice_highlights: $("#f-voice").checked, reel_of_night: $("#f-night").checked, diagnostics: $("#f-diag").checked, close_to_tray: $("#f-tray").checked, start_with_windows: $("#f-startup").checked, check_updates: $("#f-updates").checked, post_match_popup: $("#f-feel-popup").checked, popup_secondary_monitor: $("#f-feel-mon").checked, language: lang || null, top500: $("#f-top500").checked, lead_in_s: Math.max(0, Math.min(30, Number($("#f-lead").value) || 0)), game_process: $("#f-proc").value.trim() || "Discovery*.exe", chunk_seconds: Number($("#f-chunk").value) || 120, capture_engine: engine, record_filter: recordFilter, record_modes: $$("#f-modes input:checked").map((i) => i.value) };
  };
  // Saves run through an explicit state machine: "idle" | "saving" | "dirty" | "disposed".
  let saveState = "idle";
  const save = async () => {
    if (saveState === "disposed") return;
    if (saveState === "saving" || saveState === "dirty") { saveState = "dirty"; return; }
    saveState = "saving";
    try {
      while (saveState === "saving" || saveState === "dirty") {
        if (!document.body.contains(page)) { saveState = "disposed"; return; }
        saveState = "saving";
        try {
          state.settings = state.settingsCache = await invoke("save_settings", { settings: collect() });
          if (saveState !== "disposed") flash(`${SET_ICONS.check}<span>Saved</span>`);
        } catch (e) {
          if (saveState !== "disposed") flash(`<span>${esc(e)}</span>`, true);
        }
        if (saveState === "saving") break;
      }
    } finally {
      if (saveState !== "disposed") saveState = "idle";
    }
  };
  const page = $(".sc");
  nav.onLeave(() => {
    saveState = "disposed";
    micTest.stop();
    clearInterval(state.overheadTimer);
    clearTimeout(flash.t);
  });
  if ($("#test-feel-popup")) $("#test-feel-popup").onclick = () => invoke("test_feel_popup").catch((e) => toast(esc(e?.message || e)));
  $("#f-night").addEventListener("change", (e) => { if (e.target.checked) nightOn(); });
  $("#f-lang").addEventListener("change", async (e) => {
    e.stopPropagation();
    const val = e.target.value;
    await save();
    i18n.set(val, true);
  });
  page.addEventListener("change", (e) => { if (e.target.matches("input, select:not(#f-old):not(#f-lang)") && !e.target.closest(".qlist")) save(); });

  // Section index: follows the scroll; clicking jumps.
  const main = document.querySelector("main"), links = $$("#sidx a"), secs = links.map((a) => $(a.getAttribute("href")));
  const mark = (a) => { links.forEach((x) => x.classList.toggle("on", x === a)); const ind = $("#sidx-ind"); ind.style.width = a.offsetWidth + "px"; ind.style.transform = `translateX(${a.offsetLeft}px)`; };
  const spy = () => {
    if (!document.body.contains(page)) { main.removeEventListener("scroll", spy); window.removeEventListener("resize", spy); return; }
    const top = main.getBoundingClientRect().top + 120;
    let cur = secs[0];
    secs.forEach((x) => { if (x.getBoundingClientRect().top <= top) cur = x; });
    if (main.scrollTop + main.clientHeight >= main.scrollHeight - 4) cur = secs[secs.length - 1];
    mark(links[secs.indexOf(cur)]);
  };
  main.addEventListener("scroll", spy, { passive: true }); window.addEventListener("resize", spy);
  links.forEach((a) => (a.onclick = (e) => { e.preventDefault(); const x = $(a.getAttribute("href")); main.scrollTo({ top: main.scrollTop + x.getBoundingClientRect().top - main.getBoundingClientRect().top - 48, behavior: "smooth" }); }));
  requestAnimationFrame(spy);

  // Recording.
  $$(".qlist input").forEach((i) => (i.onchange = () => { quality = i.value; $("#f-qwarn").hidden = quality !== "max"; usage(); save(); }));
  $$("#f-rf button").forEach((b) => (b.onclick = () => {
    recordFilter = b.dataset.rf;
    $$("#f-rf button").forEach((x) => { x.classList.toggle("active", x === b); x.setAttribute("aria-checked", String(x === b)); });
    $("#f-modes").hidden = recordFilter !== "custom";
    save();
  }));
  $$("#f-engine button").forEach((b) => (b.onclick = () => {
    if (engine === b.dataset.v) return;
    engine = b.dataset.v;
    $$("#f-engine button").forEach((x) => { x.classList.toggle("active", x === b); x.setAttribute("aria-checked", String(x === b)); });
    av1Show(); save();
  }));

  // AV1: only where it works, and only the Hardware engine does it. Without
  // Windows' decoder it says where to get that.
  let av1 = "no";
  const av1Show = () => {
    const needs = av1 === "needs_decoder";
    $("#av1-row").hidden = av1 === "no" || engine !== "hardware";
    $("#av1-get").hidden = !needs; $("#av1-sw").hidden = needs;
    $("#av1-why").textContent = needs ? tr("Your graphics card can, but Windows needs Microsoft's free AV1 Video Extension to play them")
      : tr("About 30% less space. Videos you save are converted so they play anywhere, which takes longer. Your older recordings stay as they are.");
  };
  const av1Ask = () => invoke("av1_support").then((v) => { if (document.body.contains(page)) { av1 = v || "no"; av1Show(); } }).catch(() => {});
  av1Ask();
  $("#av1-get").onclick = () => {
    window.addEventListener("focus", av1Ask, { once: true });
    invoke("open_windows_settings", { page: "av1" }).catch((e) => toast(esc(e)));
  };
  $("#f-av1").addEventListener("change", () => { $$("[data-gb]").forEach((x) => (x.textContent = gbLabel(x.dataset.gb, $("#f-av1").checked))); usage(); });

  const check = $("#run-check");
  if (check) check.onclick = () => { micTest.stop(); showCheck(); };

  // Audio: the mic folds away under game audio; its device, volume and test
  // under the mic. Test plays the mic back at the chosen volume.
  const cv = $("#mic-wave"), ctx = cv.getContext("2d"), hist = [];
  let peak = 0;
  const drawWave = () => {
    const dpr = devicePixelRatio || 1, w = cv.clientWidth, h = cv.clientHeight;
    if (!w) return;
    if (cv.width !== Math.round(w * dpr)) { cv.width = Math.round(w * dpr); cv.height = Math.round(h * dpr); }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0); ctx.clearRect(0, 0, w, h);
    const bw = 3, gap = 2, n = Math.floor(w / (bw + gap));
    while (hist.length > n) hist.shift();
    ctx.fillStyle = "rgba(255,255,255,.06)"; ctx.fillRect(0, h / 2 - 0.5, w, 1);
    hist.forEach((v, i) => {
      const bh = Math.max(2, v * h), x = w - (hist.length - i) * (bw + gap);
      ctx.fillStyle = v > 0.9 ? "#ff5d5d" : v > 0.7 ? "#e9c53b" : "#3fd38a";
      ctx.globalAlpha = 0.35 + 0.65 * (i / hist.length);
      ctx.fillRect(x, (h - bh) / 2, bw, bh);
    });
    ctx.globalAlpha = 1;
  };
  const micTest = {
    on: false, last: 0,
    async start() {
      try { await invoke("mic_test_start", { device: $("#f-mic-dev").value, volume: Number($("#f-mic-vol").value) }); } catch (e) { toast(esc(e)); return; }
      if (!this.on) { hist.length = 0; peak = 0; $("#mic-pk").textContent = "0%"; }
      this.on = true; this.ui(); this.tick();
    },
    stop() {
      if (!this.on) return;
      this.on = false; invoke("mic_test_stop").catch(() => {});
      this.ui();
    },
    ui() {
      const b = $("#mic-test"); if (!b) return;
      b.innerHTML = this.on ? `${SET_ICONS.stop}Stop` : `${SET_ICONS.play}Test`;
      b.classList.toggle("live", this.on); b.setAttribute("aria-expanded", String(this.on));
      $("#mic-mon").classList.toggle("open", this.on);
    },
    async tick() {
      if (!this.on) return;
      // Stops once the Settings page is gone.
      if (!document.body.contains(cv)) { this.stop(); return; }
      const now = performance.now();
      if (now - this.last >= 50) {
        this.last = now;
        const l = await invoke("mic_test_level").catch(() => null);
        if (!this.on) return;
        if (l == null) { this.stop(); return; }
        hist.push(l); peak = Math.max(peak, l);
        $("#mic-pk").textContent = `${Math.round(peak * 100)}%`;
        drawWave();
      }
      requestAnimationFrame(() => this.tick());
    },
  };
  const micSync = () => {
    const a = $("#f-audio").checked, m = $("#f-mic").checked;
    $("#k-audio").classList.toggle("fold", !a);
    $("#k-mic").classList.toggle("fold", !m);
    // Folded controls leave the tab order.
    $("#k-audio").inert = !a; $("#k-mic").inert = !a || !m;
    if (!a || !m) micTest.stop();
  };
  $("#f-audio").addEventListener("change", micSync); $("#f-mic").addEventListener("change", micSync); micSync(); micTest.ui();
  $("#mic-test").onclick = () => (micTest.on ? micTest.stop() : micTest.start());
  const volFill = () => { const v = $("#f-mic-vol"); v.style.setProperty("--v", `${v.value / 2}%`); $("#f-mic-pct").textContent = `${v.value}%`; return Number(v.value); };
  volFill();
  $("#f-mic-vol").oninput = () => { const v = volFill(); if (micTest.on) invoke("mic_test_volume", { volume: v }).catch(() => {}); };
  $("#f-mic-dev").addEventListener("change", () => { if (micTest.on) micTest.start(); });
  invoke("list_mics").then((list) => { const sel = $("#f-mic-dev"); if (sel && list) { const v = sel.value, name = sel.selectedOptions[0]?.textContent || ""; sel.innerHTML = micOptions(list, v, name); } }).catch(() => {});

  // Storage: footage held against the limit, and about how many hours fit.
  const usage = () => {
    if (!document.body.contains(page)) return;
    const cap = Math.max(2, Number($("#f-cap").value) || 0), used = state.status?.footage_gb ?? 0, gb = gbPerHour(quality, $("#f-av1").checked);
    $("#f-ubar").style.width = `${Math.min(100, (used / cap) * 100)}%`;
    $("#f-ulab").textContent = `${used.toFixed(1)} of ${cap} GB used`;
    $("#f-uhrs").textContent = `≈ ${Math.floor(cap / gb)} h at ${QUALITIES.find((x) => x[0] === quality)?.[1] || ""}`;
  };
  $("#f-cap").addEventListener("input", usage); usage();
  // Deleting by age says first what goes now, and asks.
  $("#f-old").onchange = async (e) => {
    const pick = e.target, days = Number(pick.value);
    if (days && (!clearAfter || days < clearAfter)) {
      pick.disabled = true;
      let room = null;
      try { room = await invoke("old_footage", { days }); } catch (err) { toast(esc(err)); }
      pick.disabled = false;
      if (!room || (room.matches && !(await confirmModal({ title: tr("Delete old footage?"), message: tr("This deletes the video of {matches} older than {days} ({size}) now, and of others as they get that old. It can't be undone.\n\nMatches you keep and saved clips stay.", { matches: plural(room.matches, "match", "matches"), days: plural(days, "day"), size: gb(room.bytes) }), confirmLabel: tr("Delete footage"), danger: true })))) { pick.value = String(clearAfter); return; }
    }
    clearAfter = days; save();
  };
  loadSessions().then((list) => { const k = keptRoom(list), el = $("#f-kept"); if (el && k.n) el.textContent = ` You keep ${plural(k.n, "match", "matches")} now (${gb(k.bytes)}).`; });
  $("#open-dir").onclick = () => invoke("open_path", { path: $("#f-dir").value.trim() }).catch((e) => toast(esc(e)));

  // Advanced.
  $("#adv-disc").onclick = () => { const o = $("#adv").hidden; $("#adv").hidden = !o; $("#adv-disc").setAttribute("aria-expanded", String(o)); $("#adv-l").textContent = tr(o ? "Hide" : "Show"); spy(); };
  $("#open-cfg").onclick = () => invoke("open_config_dir").catch((e) => toast(esc(e)));
  // Runs only in the game's menus: matches are recorded as usual.
  let lastOverhead = null;
  invoke("last_overhead_report").then((p) => { lastOverhead = p || null; overheadRow(); }).catch(() => {});
  const overheadRow = () => {
    const c = $("#overhead-c"); if (!c) return clearInterval(state.overheadTimer);
    const on = state.status?.overhead_test || "";
    $("#overhead-why").textContent = on || tr("About 11 min in the game's menus. Pauses for your matches, which are recorded as usual.");
    const key = `${!!on}:${!!lastOverhead}`;
    if (c.dataset.on === key) return;
    c.dataset.on = key;
    c.innerHTML = `${lastOverhead ? `<button class="btn" id="open-overhead">${ico("file-text")}${esc(tr("Open last report"))}</button>` : ""}<button class="btn" id="run-overhead">${on ? `${ico("square", "solid")}${esc(tr("Stop measuring"))}` : `${ico("gauge")}${esc(tr("Measure overhead"))}`}</button>`;
    if ($("#open-overhead")) $("#open-overhead").onclick = () => invoke("open_path", { path: lastOverhead }).catch((err) => toast(esc(err)));
    $("#run-overhead").onclick = async () => {
      try {
        await invoke(on ? "stop_overhead_test" : "start_overhead_test");
        if (state.status) state.status.overhead_test = on ? null : "Goes on in the game's menu";
        toast(on ? "Stopped measuring." : "Measuring while you're in the game's menus. Your matches are recorded as usual.");
      } catch (err) { toast(esc(err)); }
      overheadRow();
    };
  };
  clearInterval(state.overheadTimer); state.overheadTimer = setInterval(overheadRow, 1000);
  overheadRow();

  $("#kofi-full").onclick = () => invoke("open_support").catch(() => {});
  invoke("app_version").then((v) => { $$("#f-version, .sc-head .ver").forEach((e) => (e.textContent = tr("Version {v}", { v }))); }).catch(() => {});
  $("#check-update").onclick = async (e) => {
    const b = e.currentTarget; b.disabled = true;
    try { const u = await invoke("check_update"); setUpdate(u); if (u) showUpdate(); else toast(tr("VSHUB Clips is up to date.")); }
    catch (err) { toast(esc(err)); }
    b.disabled = false;
  };
}

// ------------------------------------------------------------- updates
// A newer release shows as a button in the top bar; it opens the release's
// notes and installs it (the app closes and the new version starts).
function setUpdate(u) {
  state.update = u || null;
  renderUpdateBtn();
}
function renderUpdateBtn() {
  const b = $("#update-btn"); if (!b) return;
  const u = state.update, p = state.updateP;
  b.hidden = !u;
  if (!u) return;
  b.classList.toggle("busy", p != null);
  b.querySelector("span").textContent = p != null ? tr("Updating {pct}%", { pct: Math.round(p * 100) }) : tr("Update {v}", { v: u.version });
  b.title = tr("Update to VSHUB Clips {v}", { v: u.version });
}
function showUpdate() {
  const u = state.update; if (!u || $(".update-dlg")) return;
  const el = document.createElement("div");
  el.className = "setup-back";
  el.innerHTML = `<div class="setup update-dlg" role="dialog" aria-modal="true" aria-labelledby="upd-title">
    <h1 id="upd-title">VSHUB Clips ${esc(u.version)}</h1>
    <div class="sub from">Installed: ${esc(u.current)}</div>
    ${u.notes && u.notes.trim() ? `<div class="update-notes">${esc(u.notes.trim())}</div>` : ""}
    <p class="sub upd-why" id="upd-why" aria-live="polite"></p>
    <div class="row setup-actions"><button class="btn ghost" id="upd-notes">${ico("file-text")}Release notes</button><span class="spacer"></span><button class="btn ghost" id="upd-later">Later</button><button class="btn primary" id="upd-go">Update now</button></div>
  </div>`;
  document.body.appendChild(el);
  const close = () => { el.classList.add("out"); setTimeout(() => el.parentNode && el.parentNode.removeChild(el), 180); };
  const go = $("#upd-go");
  // What it's waiting for (THE FINALS is open, a video is being saved), if anything.
  let why = null;
  const busy = () => { const p = state.updateP; $("#upd-why").textContent = p == null && why || "The app closes, updates and opens again. Your recordings, clips, layouts and settings stay as they are."; go.disabled = p != null || !!why; go.innerHTML = p == null ? `${ico("download")}Update now` : p >= 1 ? "Restarting…" : `Downloading ${Math.round(p * 100)}%`; };
  showUpdate.refresh = () => { if (go.isConnected) busy(); };
  busy();
  const ask = async () => { try { why = await invoke("update_blocked"); } catch { why = null; } if (go.isConnected) busy(); };
  ask();
  const asking = setInterval(() => (go.isConnected ? ask() : clearInterval(asking)), 1000);
  $("#upd-notes").onclick = () => invoke("open_release_notes", { version: u.version }).catch(() => {});
  $("#upd-later").onclick = close;
  el.addEventListener("keydown", (e) => { if (e.key === "Escape") close(); });
  el.addEventListener("click", (e) => { if (e.target === el && state.updateP == null) close(); });
  go.onclick = async () => {
    state.updateP = 0; busy(); renderUpdateBtn();
    try { await invoke("install_update"); state.updateP = 1; }
    catch (err) { state.updateP = null; toast(esc(err)); }
    busy(); renderUpdateBtn();
  };
  setTimeout(() => go.focus(), 50);
}

// ------------------------------------------------------------- first-run setup
// Shown once on a new install. Every choice has a default, so Skip keeps them.
// The recording check (check.js) comes after it.
function showSetup() {
  const s = state.settings;
  const pick = { quality: s.quality || "low", filter: s.record_filter === "ranked" ? "ranked" : "all" };
  const seg = (id, key, opts) => `<div class="seg" id="${id}" role="radiogroup">${opts.map(([v, l, sub]) => `<button type="button" role="radio" data-v="${v}" aria-checked="${pick[key] === v}" class="${pick[key] === v ? "active" : ""}">${l}${sub ? `<small>${sub}</small>` : ""}</button>`).join("")}</div>`;
  const el = document.createElement("div");
  el.className = "setup-back";
  el.innerHTML = `<div class="setup" role="dialog" aria-modal="true" aria-labelledby="setup-title">
    <h1 id="setup-title">${esc(tr("Welcome to VSHUB Clips"))}</h1>
    <div class="form">
      <label class="k" for="su-name">${esc(tr("In-game name"))}</label>
      <div><input id="su-name" type="text" placeholder="e.g. Name#1234" value="${esc(s.player_name || "")}"/></div>
      <label class="k">${esc(tr("Recording quality"))}</label>
      <div>${seg("su-q", "quality", [["low", tr("Low"), "720p30"], ["medium", tr("Medium"), "900p30"], ["high", tr("High"), "1080p60"], ["max", tr("Max"), "1440p120"]])}
        <div class="q-warn" id="su-qwarn" ${pick.quality === "max" ? "" : "hidden"}>${esc(tr("Not recommended: very large files, and it can cost in-game FPS."))}</div></div>
      <label class="k">${esc(tr("Games to record"))}</label>
      <div>${seg("su-rf", "filter", [["all", tr("All")], ["ranked", tr("Ranked only")]])}</div>
      <label class="k" for="su-mic">${esc(tr("Microphone"))}</label>
      <div><label class="switch"><input type="checkbox" id="su-mic" ${s.record_mic ? "checked" : ""}/> <span>${esc(tr("Record my voice too"))}</span></label>
        <div id="su-mic-row" hidden><select id="su-mic-dev" aria-label="${esc(tr("Which microphone"))}">${micOptions([], s.mic_device, s.mic_device_name)}</select></div></div>
      <label class="k" for="su-cap">${esc(tr("Storage limit"))}</label>
      <div><div class="row"><input id="su-cap" type="number" min="2" step="5" value="${s.storage_cap_gb ?? 40}" style="width:110px"/><span class="sub">GB</span><span class="sub" id="su-est"></span></div></div>
      <label class="k">${esc(tr("Startup"))}</label>
      <div><label class="switch"><input type="checkbox" id="su-startup" ${s.start_with_windows !== false ? "checked" : ""}/> <span>${esc(tr("Start with Windows, in the tray"))}</span></label></div>
    </div>
    <div class="row setup-actions"><button class="btn ghost" id="su-skip">${esc(tr("Skip"))}</button><span class="spacer"></span><button class="btn primary" id="su-done">${ico("chevron-right")}${esc(tr("Next: check recording"))}</button></div>
  </div>`;
  document.body.appendChild(el);
  const est = () => { const cap = Number($("#su-cap").value) || 0; $("#su-est").textContent = `≈ ${Math.max(0, Math.floor(cap / gbPerHour(pick.quality, s.av1)))} h of footage`; };
  const wire = (id, key) => $$(`#${id} button`).forEach((b) => (b.onclick = () => {
    pick[key] = b.dataset.v;
    $$(`#${id} button`).forEach((x) => { x.classList.toggle("active", x === b); x.setAttribute("aria-checked", String(x === b)); });
    $("#su-qwarn").hidden = pick.quality !== "max";
    est();
  }));
  wire("su-q", "quality"); wire("su-rf", "filter");
  $("#su-cap").oninput = est; est();
  const mic = $("#su-mic"), dev = $("#su-mic-dev");
  mic.onchange = () => { $("#su-mic-row").hidden = !mic.checked; };
  mic.onchange();
  invoke("list_mics").then((list) => { if (list && dev.isConnected) dev.innerHTML = micOptions(list, dev.value, dev.selectedOptions[0]?.textContent || ""); }).catch(() => {});
  const finish = async (next, check) => {
    try { state.settings = await invoke("save_settings", { settings: { ...s, ...next, setup_done: true } }); state.settingsCache = null; }
    catch (e) { toast(esc(e)); return; }
    el.classList.add("out");
    setTimeout(() => el.parentNode && el.parentNode.removeChild(el), 180);
    route();
    // While Finals Replay records there's nothing of ours to check.
    if (check && state.records) showCheck({ setup: true });
  };
  $("#su-skip").onclick = () => finish({});
  $("#su-done").onclick = () => finish({
    player_name: $("#su-name").value.trim(),
    quality: pick.quality,
    record_filter: pick.filter,
    storage_cap_gb: Math.max(2, Number($("#su-cap").value) || 40),
    start_with_windows: $("#su-startup").checked,
    record_mic: mic.checked,
    mic_device: mic.checked ? dev.value : s.mic_device,
    mic_device_name: !mic.checked ? s.mic_device_name : dev.value ? dev.selectedOptions[0]?.textContent || "" : "",
  }, true);
  el.addEventListener("keydown", (e) => { if (e.key === "Escape") finish({}); });
  setTimeout(() => $("#su-name").focus(), 50);
}

// ------------------------------------------------------------- boot

// Finals Replay was running when this app started, so it records: is it still?
async function checkRecorder() {
  if (state.records) return;
  let on = null; try { on = await invoke("recorder_running"); } catch {}
  if (on === state.recorder) return;
  state.recorder = on; renderPill(); updateDashboardLive();
}
async function boot() {
  try { state.settings = await invoke("get_settings"); } catch {}
  i18n.set(state.settings?.language || "en", false);
  // False while Finals Replay does the recording and this app shows it.
  try { state.records = (await invoke("records")) !== false; } catch { state.records = true; }
  try { state.status = await invoke("get_status"); } catch {}
  try { state.game = await invoke("game_lists"); } catch {}
  invoke("old_now").then(importBar).catch(() => {});
  await checkRecorder();
  if (!state.records) setInterval(() => { if (!document.hidden) checkRecorder(); }, 5000);
  renderPill();
  ytBoot(); copyBoot();
  route();
  if (state.settings && state.settings.setup_done === false) showSetup();
  invoke("take_open_game").then((id) => { if (id) location.hash = `#/game/${encodeURIComponent(id)}`; }).catch(() => {});
  invoke("get_update").then(setUpdate).catch(() => {});
  listen("update-available", (e) => setUpdate(e.payload));
  listen("update-progress", (e) => { if (state.updateP == null) return; state.updateP = e.payload; renderUpdateBtn(); showUpdate.refresh?.(); });
  // While tucked away in the tray, keep the status but draw nothing.
  listen("status", (e) => { state.status = e.payload; nightTick(); if (!document.hidden) { renderPill(); updateDashboardLive(); } });
  document.addEventListener("visibilitychange", () => { if (!document.hidden) { renderPill(); updateDashboardLive(); } });
  // THE FINALS closed while we were in the tray: open its last game.
  listen("open-game", (e) => { location.hash = `#/game/${encodeURIComponent(e.payload)}`; });
  // Exporting a game as one video: progress on its button, then a toast.
  listen("export", (e) => {
    const ev = e.payload, done = ev.path != null || ev.error != null, made = state.exporting;
    state.exporting = done ? null : { ...state.exporting, id: ev.id, clip: ev.clip, p: ev.progress };
    savingPaint();
    if (ev.path && made?.from) clipSaved(ev.path, made.from);
    if (ev.path && ev.clip) {
      videoMade(ev.path, made?.about);
      if ($("#clips-page")) paintMoments.again?.();
    }
    if (done && made?.night && nightEnd(ev, made)) { if (ev.path) loadClips(); }
    else if (ev.path) {
      toast(`${ev.clip && !made?.reel ? "Clip" : "Video"} saved. ${ev.clip ? `<a class="btn small primary" href="#/videos/${esc(encodeURIComponent(clipName(ev.path)))}">${ico("clapperboard")}See it in Videos</a> ` : ""}${ev.clip && state.yt ? `<button class="btn small" id="export-yt">${ico("upload")}Publish to YouTube</button>` : `<button class="btn small ${ev.clip ? "" : "primary"}" id="export-show">${ico("folder-open")}Show in folder</button>`}`, 15000);
      if (ev.clip) loadClips();
      const b = $("#export-show"); if (b) b.onclick = () => invoke("reveal_file", { path: ev.path }).catch((e) => toast(esc(e)));
      const y = $("#export-yt"); if (y) y.onclick = async () => {
        const c = ((await invoke("list_clips").catch(() => null)) || []).find((x) => x.path === ev.path);
        $("#toast").hidden = true; if (c) publishClip(c); else toast("That clip is gone.");
      };
    } else if (ev.error === "cancelled") toast("Stopped. Nothing was saved.");
    else if (ev.error) toast(`Couldn't save the ${ev.clip && !made?.reel ? "clip" : "video"}: ${esc(ev.error)}`, 10000);
  });
  listen("old", (e) => oldNow(e.payload));
  listen("session-saved", (e) => {
    const id = e.payload;
    toast(`Game report ready. <a class="btn small primary" href="#/game/${encodeURIComponent(id)}">View</a>`, 15000);
    refreshLists();
  });
  listen("community-updated", () => {
    if (location.hash.startsWith("#/community") && typeof renderCommunity === "function") {
      const cut = location.hash.split("/")[2] || "";
      renderCommunity(cut);
    }
  });
  // Old matches lost their video, as chosen in Settings.
  listen("footage-cleared", () => refreshLists());
  // Post-match work finished (deaths lined up, map art saved).
  listen("session-updated", async (e) => {
    const id = e.payload;
    refreshLists();
    const r = state.report;
    if (r && r.view.session.id === id && location.hash.includes(encodeURIComponent(id))) {
      let v; try { v = blueVsRed(await invoke("get_session", { id })); } catch { return; }
      const t = footage?.abs(); const playing = footage && !footage.v.paused;
      r.view = v;
      if (!drawReport("edit") && t != null) footage.seek(t, playing);
    }
  });
}

// ------------------------------------------------------------- mock backend (browser-only UI dev)
var MockBackend = (() => {
  const now = Date.now();
  const mockListeners = {};
  let mockMic = null, mockCheck = null, mockCap = new URLSearchParams(location.search).has("cap"), mockFriends = new URLSearchParams(location.search).has("friends");
  const mkEv = (id, t, kind, status, detail, source = "killfeed", extra = {}) => ({ id, t_ms: t, kind, status, detail, source, confidence: 0.8, range_start_ms: null, user_locked: false, ...extra });
  const s0 = now - 3 * 3600e3;
  const st = (e, d, a, r, cal, cash) => ({ elims: e, deaths: d, assists: a, revives: r, combat: cal ? 3120 : null, support: cal ? 900 : null, objective: cal ? 1500 : null, team_cash: cash, calibrated: cal, ocr_elims: e, ocr_deaths: d, scoreboard_reads: cal ? 2 : 0 });
  const session = {
    schema: 1, id: "2026-11-26_11-00-00", started_ms: s0, ended_ms: s0 + 26 * 60e3, mode: "Ranked", tournament: true, result: "out", player_name: "Ranger", footage_deleted: false, notes: [], next_event_id: 20,
    matches: [
      { index: 1, label: "Round 1", started_ms: s0, ended_ms: s0 + 12 * 60e3, end_kind: "advance", events: [mkEv(1, s0 + 60e3, "elim", "confirmed", "VICTIM99", "killfeed", { weapon: "AKM" }), mkEv(2, s0 + 150e3, "death", "confirmed", "BADGUY", "merged", { weapon: "Throwing Knives" }), mkEv(3, s0 + 300e3, "elim", "inferred", "Missed", "scoreboard", { range_start_ms: s0 + 200e3 }), mkEv(4, s0 + 420e3, "elim", "disputed", "GHOST", "popup"), mkEv(5, s0 + 500e3, "assist", "unverified", null, "popup")], scoreboards: [], stats: st(4, 1, 2, 1, true, 18500) },
      { index: 2, label: "Round 2", started_ms: s0 + 13 * 60e3, ended_ms: s0 + 26 * 60e3, end_kind: "out", events: [mkEv(6, s0 + 14 * 60e3, "elim", "unverified", "SOMEONE"), mkEv(7, s0 + 20 * 60e3, "death", "unverified", null, "death_screen"), mkEv(8, s0 + 21 * 60e3, "bookmark", "confirmed", "Manual bookmark", "manual")], scoreboards: [], stats: st(1, 1, 0, 0, false, null) },
    ],
    chunks: [], totals: st(5, 2, 2, 1, true, 18500),
  };
  const rk = (placement, perf, table = [1200, 800, -100, -400], before = 21000) => ({ table, placement, base: table[placement - 1], perf_bonus: perf, total: table[placement - 1] + (perf || 0), rs_before: before, rs_after: perf == null ? null : before + table[placement - 1] + perf });
  const mockStart = Number(new URLSearchParams(location.search).get("rs")) || 27300;
  session.ranked = rk(2, 45, undefined, mockStart);
  // A run of earlier ranked games for the dashboard graph.
  const history = [];
  { let v = mockStart - 2600; const seq = [2, 3, 1, 4, 2, 2, 3, 1, 2, 4, 3, 2, 1, 3, 2, 2, 4, 1];
    seq.forEach((p, i) => { const t = [1200, 800, -100, -400][p - 1] + (p <= 2 ? 30 + (i * 37) % 90 : 0); history.push({ id: "h" + i, started_ms: s0 - (seq.length - i) * 5 * 3600e3, map: ["Monaco", "Kyoto 1568", "Seoul", "Galaxy Estates", "Las Vegas"][i % 5], mode: "Ranked", placement: p, rs_before: v, total: t, base: [1200, 800, -100, -400][p - 1], perf_bonus: p <= 2 ? t - [1200, 800, -100, -400][p - 1] : null, rs_after: v + t, has_report: false }); v += t; });
    const last = history[history.length - 1].rs_after; session.ranked.rs_before = last; session.ranked.rs_after = last + session.ranked.total;
    history.push({ id: session.id, started_ms: s0, map: "Monaco", mode: "Ranked", placement: 2, rs_before: last, total: session.ranked.total, base: 800, perf_bonus: 45, rs_after: last + session.ranked.total, has_report: true }); }
  const mockBoard = !new URLSearchParams(location.search).has("board") ? [] : [
    { at_ms: history[6].started_ms + 3600e3, season: 12, place: 9120, score: history[6].rs_after },
    { at_ms: history[12].started_ms + 4 * 3600e3, season: 12, place: 8655, score: history[12].rs_after + 640 }];
  session.map = "Monaco";
  const summaries = [{ id: session.id, started_ms: s0, ended_ms: session.ended_ms, mode: "Ranked", tournament: true, result: "out", matches: 2, totals: session.totals, footage_deleted: false, footage_bytes: 7.3e8, ranked: session.ranked, map: "Nozomi Citadel" },
    { id: "2026-11-26_10-55-00", started_ms: s0 - 0.6 * 3600e3, ended_ms: s0 - 0.6 * 3600e3 + 24 * 60e3, mode: "Ranked", private: true, tournament: true, result: "victory", matches: 2, totals: st(11, 5, 4, 2, true, 30000), footage_deleted: false, footage_bytes: 6.4e8, map: "Monaco" },
    { id: "2026-11-26_10-10-00", started_ms: s0 - 1 * 3600e3, ended_ms: s0 - 1 * 3600e3 + 14 * 60e3, mode: "Quick Cash", tournament: false, result: "defeat", matches: 1, totals: st(10, 13, 2, 1, true, 12000), footage_deleted: false, footage_bytes: 4.1e8, map: "Fangwai City" },
    { id: "2026-11-26_10-40-00", started_ms: s0 - 1.5 * 3600e3, ended_ms: s0 - 1.5 * 3600e3 + 16 * 60e3, mode: "Quick Cash", tournament: false, result: "victory", matches: 1, totals: st(12, 8, 5, 3, true, 20000), footage_deleted: false, footage_bytes: 4.9e8, map: "Galaxy Estates" },
    { id: "2026-11-26_09-30-00", started_ms: s0 - 2 * 3600e3, ended_ms: s0 - 2 * 3600e3 + 31 * 60e3, mode: "Ranked", tournament: true, result: "victory", matches: 3, totals: st(14, 6, 5, 3, true, 41000), footage_deleted: false, footage_bytes: 9.1e8, ranked: rk(1, 120), map: "Kyoto 1568" },
    { id: "2026-11-26_08-50-00", started_ms: s0 - 3 * 3600e3, ended_ms: s0 - 3 * 3600e3 + 18 * 60e3, mode: "Ranked", tournament: true, result: "out", matches: 2, totals: st(6, 7, 1, 0, true, 9000), footage_deleted: false, footage_bytes: 5.2e8, ranked: rk(3, null), map: "Seoul" },
    { id: "2026-11-25_20-00-00", started_ms: now - 30 * 3600e3, ended_ms: now - 30 * 3600e3 + 14 * 60e3, mode: "Quick Cash", tournament: false, result: "victory", matches: 1, totals: st(9, 3, 4, 2, true, 7000), footage_deleted: true, footage_bytes: 0 }];
  let settings = { player_name: "", quality: "low", record_audio: true, record_mic: false, mic_device: "", mic_device_name: "", mic_volume: 100, voice_highlights: true, captions: false, captions_friends: false, share_data: false, language: null, recordings_dir: "C:\\Users\\you\\Videos\\Finals Replay", storage_cap_gb: 40, game_process: "Discovery*.exe", diagnostics: true, diagnostics_cap_gb: 3, chunk_seconds: 120, close_to_tray: true, start_with_windows: true, check_updates: true, setup_done: !new URLSearchParams(location.search).has("setup") };
  const status = { game_running: true, capturing: true, recording: true, phase: "in_match", errors: [], footage_gb: 3.4, cap_gb: 40, frames_encoded: 1000, perf: { engine: "hardware", frames: 3600, cb_avg_us: 210, cb_max_us: 1900, wait_avg_us: 0, wait_max_us: 0, queue_avg: 0.4, queue_max: 3, duplicated: 0, dropped: 0 }, engine_fallback: false, ocr_ms: 22, ocr_ok: true, player_name_missing: true, diagnostics: true, last_frame_age_ms: 30, profile_warning: null,
    live: { id: "live", started_ms: now - 9 * 60e3, mode: "World Tour", tournament: true, matches: [{ label: "Round 1", ended: true, stats: st(3, 1, 1, 0, true, 12000) }, { label: "Round 2", ended: false, stats: st(1, 0, 0, 1, false, null) }], totals: st(4, 1, 1, 1, true, 12000), recent: [[now - 60e3, "elim", "VICTIM99"], [now - 200e3, "death", "BADGUY"]] } };
  if (new URLSearchParams(location.search).has("idle")) Object.assign(status, { live: null, recording: false, phase: "idle", game_running: new URLSearchParams(location.search).get("check") === "game" });
  // Dev hook: ?songs=/app/music = the songs that come with the app
  const songsAt = new URLSearchParams(location.search).get("songs"), mockSongs = [];
  if (songsAt) fetch(`${songsAt}/moods.json`).then((r) => r.json()).then((all) => all.forEach((m) => m.songs.forEach((f) => mockSongs.push({ path: `${songsAt}/${encodeURIComponent(f)}`, name: f.replace(/\.\w+$/, ""), mood: m.mood }))));
  const mockYt = new URLSearchParams(location.search).has("yt") ? { connected: new URLSearchParams(location.search).has("on"), test: false } : null;
  const mockClips = [["Double elim at the vault", "Monaco", s0 + 60e3, 33e3], ["Clip", "Seoul", now - 28 * 3600e3, 12e3], ["Last second steal with a very long title that has to wrap somewhere", "Kyoto 1568", now - 50 * 3600e3, 71e3], ["Named by hand", null, now - 90 * 3600e3, null]]
    .map(([title, map, at_ms, length_ms], i) => ({ title, map, at_ms, length_ms, dated: !!map, bytes: 4.18e7, path: `/devtest/recordings/chunks/c${i % 3 + 1}.webm?${i}`, made_ms: at_ms + 6e5, ...(length_ms && { width: i % 2 ? 1080 : 1920, height: i % 2 ? 1920 : 1080 }) }));
  // Teammates and opponents, and older matches for the graphs. ?few = only a few matches.
  summaries.forEach((s, i) => (s.company = { build: "LMLLHLM"[i % 7], mates: [["Moss", "Juno"], ["Moss", "Okapi"], ["Juno", "Lantern"]][i % 3], foes: [{ name: "BADGUY", elims: i % 3, deaths: 2 }, { name: "VICTIM99", elims: 3, deaths: i % 2 }], weapons: [{ AKM: 3, Mine: 1 }, { Sword: 5, "Throwing Knives": 2 }, {}][i % 3] }));
  if (!new URLSearchParams(location.search).has("few")) for (let i = 0; i < 46; i++) {
    const at = now - (2 + Math.floor(i / 3) * 1.7) * 86400e3 - (i % 3) * 1500e3, k = (i * 7) % 11;
    summaries.push({ ...summaries[1 + (i % 2)], private: false, id: `older-${i}`, started_ms: at, ended_ms: at + 9e5, map: ["Monaco", "Kyoto 1568", "Seoul", "Fangwai City", "Galaxy Estates"][k % 5], mode: i % 4 === 3 ? "Ranked" : ["Quick Cash", "Point Break", "Quick Cash", "Team Deathmatch"][k % 4], result: k % 3 ? "defeat" : "victory", totals: st(4 + k, 5 + ((i * 5) % 7), k % 6, k % 5, true, 9000), footage_deleted: true, footage_bytes: 0,
      company: { build: "LMLH"[k % 4], mates: [["Moss", "Juno"], ["Moss", "Okapi"], ["Lantern", "A_very_long_teammate_name_here"]][k % 3], foes: [{ name: ["BADGUY", "VICTIM99", "Harrow", "Pike"][k % 4], elims: k % 3, deaths: (k + 1) % 3 }], weapons: k % 2 ? { AKM: 2 + (k % 4), "Frag Grenade": 1 } : { Sword: 1 + (k % 3) } } });
  }
  // What went wrong, for the recap. ?nocosts = nothing stood out
  if (!new URLSearchParams(location.search).has("nocosts")) summaries.forEach((s, i) => {
    const at = s.started_ms + 5 * 60e3, one = (kind, times, more = {}) => ({ kind, times, worst: { kind, round: 0, count: 3, all: true, elims: 0, span_ms: 9e3, who: [], by: null, late: false, at: [at], from_ms: at - 8000, score: 60 + i, ...more }, still: i < 6 ? [`/devtest/recordings/chunks/c${i % 3 + 1}.webm`, 4e3] : null });
    s.troubles = i < 6 ? [one("wiped", 1 + (i % 3)), ...(s.result === "victory" ? [] : [one("late", 1)])] : i % 4 ? [] : [one("wiped", 1), ...(s.result === "victory" ? [] : [one("late", 1)])];
  });
  // Dev hook: ?nomoments = none found
  if (!new URLSearchParams(location.search).has("nomoments")) {
    const mo = (kind, count, at, span, score, i, more = {}) => ({ kind, count, wipes: kind === "team_wipe" ? 1 : 0, span_ms: span, who: null, also: [], from_ms: at - span - 8000, to_ms: at + 4000, big_ms: ["laugh", "shout", "revives"].includes(kind) ? null : at, elims_ms: ["laugh", "shout", "revives"].includes(kind) ? [] : count > 1 ? [at - span, at] : [at], score, path: `/devtest/recordings/chunks/c${i}.webm`, still_ms: 1000 * i, ...more });
    summaries[0].moments = [mo("team_wipe", 3, s0 + 5e5, 13e3, 120, 1, { also: ["elims", "winner", "shout"], weapons: ["AKM", "AKM", "AKM"] }), mo("elims", 2, s0 + 9e5, 6e3, 40, 2, { weapons: ["AKM", null] }), mo("payback", 1, s0 + 2e5, 19e3, 30, 3, { who: "BADGUY" }), mo("laugh", 1, s0 + 11e5, 4e3, 31, 1), mo("shout", 1, s0 + 7e5, 2e3, 26, 2)];
    summaries[1].moments = [mo("elims", 4, s0 - 0.5 * 3600e3, 21e3, 90, 2, { weapons: ["Sword", "Sword", "Throwing Knives", "Sword"] }), mo("winner", 1, s0 - 0.4 * 3600e3, 0, 50, 3), mo("revives", 2, s0 - 0.45 * 3600e3, 7e3, 35, 1)];
    summaries[6].moments = [mo("elims", 3, now - 29.9 * 3600e3, 11e3, 70, 1)];
  }
  const oldAt = new Date(2025, 5, 7, 21, 30).getTime(), oldSample = { folders: ["D:\\Videos\\Captures\\THE FINALS - TO EDIT"], paused: false, names: [], maybe: [["Marigold", 9]], now: { id: "v9", progress: 0.4, at_once: 1, waiting: 2, held: null, level: "balanced", left_ms: 27 * 60e3 }, videos: [
    ...[["RED CANISTER", "clip", 0, []], ["MINIGUN", "elims", 3, ["M134 Minigun", "M134 Minigun", "M134 Minigun"]], ["MINIGUN", "elim", 1, ["M134 Minigun"]], ["Full Matches / QC", "team_wipe", 3, ["ARN-220", "ARN-220", null]], ["Full Matches / QC", "elim", 1, ["ARN-220"], 5], ["", "winner", 1, ["FCAR"]]].map(([group, kind, count, weapons, score = 40 + count], i) => ({
      id: `v${i}`, name: `clip_2073850_2025060${i + 1}_213045`, group: group || "THE FINALS - TO EDIT", at_ms: oldAt + i * 86400e3, length_ms: 30e3, clip: true, state: "done", error: null,
      found: [{ id: `old_${i}_1`, started_ms: oldAt + i * 86400e3, mode: null, map: i % 2 ? "Monaco" : null, moments: [{ kind, count, wipes: 0, span_ms: 6e3, who: null, also: [], weapons, from_ms: oldAt + i * 86400e3, to_ms: oldAt + i * 86400e3 + 30e3, score, path: `/devtest/recordings/chunks/c${i % 3 + 1}.webm`, still_ms: 4e3 }], elims: weapons.map((weapon, k) => ({ at_ms: oldAt + i * 86400e3 + 4e3 + k * 5e3, weapon, who: null, sure: k < 2, gone: false })) }] })),
    { id: "v8", name: "broken", group: "MINIGUN", at_ms: oldAt, length_ms: 3e4, clip: true, state: "failed", error: "no video", found: [] },
    ...["v9", "v10"].map((id) => ({ id, name: `The Finals - 2024-12-07 1-23-45 AM ${id}`, group: "Full Matches / QC", at_ms: oldAt, length_ms: 9e5, clip: false, state: "waiting", error: null, found: [] }))] };
  // Dev hook: ?import = as ?old, with full matches, and the waiting ones read one after another (&still = they stay)
  const mockMatch = (i, map, mode, result, e, d, more = {}, said = {}) => {
    const at = oldAt - i * 5 * 86400e3, id = `old_m${i}_1`;
    return { id: `m${i}`, name: `The Finals - match ${i}`, path: "/devtest/recordings/chunks/c1.webm", folder: oldSample.folders[0], group: "Full Matches / QC", at_ms: at, length_ms: 8e5, clip: false, state: "done", error: null, bucket: "match", signs: ["result", "scoreboard", "clock"].slice(result ? 0 : 1), moved: false,
      found: [{ id, started_ms: at, mode, map, moments: [], elims: [], is_match: true, twin: null, summary: { id, started_ms: at, ended_ms: at + 78e4, mode, map, tournament: mode === "Cashout", private: false, result, matches: 1, totals: st(e, d, 4, 2, true, 9000), footage_deleted: false, footage_bytes: 0, ranked: null, moments: [], company: { build: "L", mates: [], foes: [], weapons: { SH1900: e } }, video: { id: `m${i}`, name: `The Finals - match ${i}`, counts: !!result, said } }, ...more }] };
  };
  const mockVideoMatches = () => mockOld.videos.filter((v) => v.bucket === "match").flatMap((v) => v.found.filter((f) => f.is_match && !f.twin).map((f) => f.summary));
  if (new URLSearchParams(location.search).has("import")) {
    oldSample.videos.forEach((v) => { v.path = "/devtest/recordings/chunks/c2.webm"; v.folder = oldSample.folders[0]; v.moved = false; v.signs = ["short"]; if (v.state === "done") v.bucket = "clip"; v.found.forEach((f) => (f.summary = { ...mockMatch(99, null, null, null, 1, 0).found[0].summary, id: f.id, started_ms: v.at_ms, ended_ms: v.at_ms + v.length_ms })); });
    oldSample.videos.push(mockMatch(1, "Seoul", "Quick Cash", "victory", 21, 8), mockMatch(2, "SYS$HORIZON", "Power Shift", "victory", 19, 2), mockMatch(3, "Skyway Stadium", null, null, 35, 14), mockMatch(4, "Monaco", "Quick Cash", null, 15, 7), mockMatch(5, "Bernal", null, "victory", 14, 1), mockMatch(6, "Kyoto 1568", "Cashout", "advance", 11, 1, { twin: "recorded" }));
    oldSample.now = { ...oldSample.now, reading: [["v9", 0.4], ["v10", 0.1]], at_once: 2 };
    if (!new URLSearchParams(location.search).has("still")) setInterval(() => {
      const now = mockOld.now, go = now.reading?.[0]; if (!go || mockOld.paused) return;
      go[1] += 0.1;
      if (go[1] >= 1) { const k = mockOld.videos.findIndex((v) => v.id === go[0]); mockOld.videos[k] = { ...mockMatch(7 + k, "Las Vegas", "Quick Cash", "victory", 23, 9), id: go[0] }; now.reading.shift(); now.waiting--; now.at_once = now.reading.length; }
      now.progress = now.reading.reduce((n, r) => n + r[1], 0);
      (mockListeners.old || []).forEach((cb) => cb({ payload: structuredClone(now) }));
    }, 400);
  }
  const mockOld = { folders: [], paused: false, names: [], videos: [], now: { id: null, progress: 0, waiting: 0, total: 0, held: null, level: "balanced", left_ms: null } };
  oldSample.now.total = oldSample.videos.length;
  if (["old", "import"].some((k) => new URLSearchParams(location.search).has(k))) Object.assign(mockOld, oldSample);
  // Dev hook: ?night = THE FINALS just closed, with the reel of the night on. __game(true) opens it again.
  if (new URLSearchParams(location.search).has("night")) {
    settings.reel_of_night = true; Object.assign(status, { game_running: false, capturing: false, recording: false, phase: "idle", live: null, tidying: false });
    window.__game = (on, more) => Object.assign(status, { game_running: on }, more);
    setInterval(() => (mockListeners.status || []).forEach((cb) => cb({ payload: { ...status } })), 1000);
  }
  return {
    invoke: async (cmd, args, options) => {
      switch (cmd) {
        case "get_settings": return settings;
        // Dev hook: ?av1 = this PC can, ?av1=needs_decoder = without the decoder
        case "av1_support": { const v = new URLSearchParams(location.search).get("av1"); return v === null ? "no" : v || "yes"; }
        case "save_settings": settings = args.settings; status.player_name_missing = !settings.player_name; return settings;
        case "get_status": return status;
        case "keep_match": summaries.find((x) => x.id === args.id).kept = args.on; if (window.__mockView) window.__mockView.kept = args.on; return null;
        case "old_footage": { const l = summaries.filter((x) => !x.kept && !x.footage_deleted && x.ended_ms < Date.now() - args.days * 864e5); return { matches: l.length, bytes: l.reduce((n, x) => n + x.footage_bytes, 0) }; }
        case "start_overhead_test": status.overhead_test = "Measuring: recording only (no OCR) (9:12 left)"; status.overhead_measuring = true; return null;
        case "stop_overhead_test": status.overhead_test = null; status.overhead_measuring = false; return null;
        case "last_overhead_report": return null;
        case "set_session_feeling": {
          const x = summaries.find((s) => s.id === args.id); if (x) x.feeling = args.feeling;
          if (window.__mockView?.session?.id === args.id) window.__mockView.session.feeling = args.feeling;
          return args.feeling;
        }
        case "community_patches":
          return {
            generated_at: new Date().toISOString(),
            seasons: [12, 11, 10],
            patches: [{ version: "12.7.0", season: 12, title: "Update 12.7.0", released_at: "2026-12-10T12:00:00Z", ended_at: "2026-12-17T12:00:00Z", url: "https://www.reachthefinals.com/patchnotes/12-70", is_hotfix: false, is_major: false, change_count: 1 }],
            changes: [{ patch_version: "12.7.0", season: 12, released_at: "2026-12-10T12:00:00Z", entity_type: "weapon", entity_name: "LH1", build: "L", change_kind: "buff", summary: "Increased damage from 40 to 42", dev_note: null }],
          };
        case "community_preview": {
          const allPub = summaries.filter((x) => !x.private && x.ended_ms != null);
          const tiers = ["Bronze", "Silver", "Gold", "Platinum", "Diamond"];
          const bName = { L: "Light", M: "Medium", H: "Heavy" };
          const rankOf = (s) => { const rs = s.ranked?.rs_after ?? s.ranked?.rs_before; return rs != null ? tiers[Math.min(4, Math.max(0, Math.floor(rs / 10000)))] : null; };
          const available_modes = [...new Set(allPub.map((s) => s.mode).filter(Boolean))].sort();
          const available_ranks = tiers.filter((t) => allPub.some((s) => rankOf(s) === t));
          const f = args?.filter || {};
          const pub = allPub.filter((s) => {
            if (f.days && s.started_ms < Date.now() - f.days * 86400e3) return false;
            if (f.mode && s.mode !== f.mode) return false;
            if (f.build && s.company?.build !== f.build) return false;
            if (f.rank_tier && rankOf(s) !== f.rank_tier) return false;
            return true;
          });
          const mkBucket = () => new Map();
          const addB = (mp, key, s) => {
            if (!key) return;
            const cur = mp.get(key) || { key, matches: 0, decided: 0, wins: 0, elims: 0, deaths: 0, feeling_sum: 0, feeling_n: 0 };
            cur.matches++;
            if (s.result === "victory" || s.result === "out" || s.result === "defeat") cur.decided++;
            if (s.result === "victory") cur.wins++;
            cur.elims += s.totals.elims || 0;
            cur.deaths += s.totals.deaths || 0;
            if (s.feeling >= 1 && s.feeling <= 5) { cur.feeling_sum += s.feeling; cur.feeling_n++; }
            mp.set(key, cur);
          };
          const sortB = (mp) => [...mp.values()].sort((a, b) => b.matches - a.matches || a.key.localeCompare(b.key));
          const maps = mkBucket(), modes = mkBucket(), builds = mkBucket(), weapons = mkBucket(), ranks = mkBucket();
          const feeling_counts = [0, 0, 0, 0, 0];
          const wBuilds = new Map();
          let total_wins = 0, total_decided = 0, total_elims = 0, total_deaths = 0, total_assists = 0, total_revives = 0, fSum = 0, fN = 0;
          pub.forEach((s, idx) => {
            if (s.feeling == null) s.feeling = [4, 5, 3, 2, 4, 5, 4, 3][idx % 8];
            if (s.result === "victory" || s.result === "out" || s.result === "defeat") total_decided++;
            if (s.result === "victory") total_wins++;
            total_elims += s.totals.elims || 0;
            total_deaths += s.totals.deaths || 0;
            total_assists += s.totals.assists || 0;
            total_revives += s.totals.revives || 0;
            if (s.feeling >= 1 && s.feeling <= 5) { fSum += s.feeling; fN++; feeling_counts[s.feeling - 1]++; }
            addB(maps, s.map, s);
            addB(modes, s.mode, s);
            addB(builds, bName[s.company?.build], s);
            Object.keys(s.company?.weapons || {}).forEach((w) => {
              addB(weapons, w, s);
              if (s.company?.build && !wBuilds.has(w)) wBuilds.set(w, s.company.build);
            });
            const rk = rankOf(s);
            if (rk) addB(ranks, rk, s);
          });
          const wRows = sortB(weapons);
          const weapon_meta = wRows.map((w, i) => {
            const af = w.feeling_n ? w.feeling_sum / w.feeling_n : 3.0;
            const epm = w.elims / Math.max(1, w.matches);
            const unfair = Math.max(12, Math.min(92, Math.round(((5 - af) / 4) * 55 + Math.min(1, epm / 12) * 35 + ((i % 3) * 6))));
            const p = w.decided ? w.wins / w.decided : 0;
            return {
              weapon_id: w.key,
              build: wBuilds.get(w.key) || ["L", "M", "H"][i % 3],
              matches: w.matches,
              decided: w.decided,
              wins: w.wins,
              wr_lo: Math.max(0, p - 0.12),
              wr_hi: Math.min(1, p + 0.12),
              pick_share: w.matches / Math.max(1, pub.length),
              elims_per_match: epm,
              deaths_to_weapon: Math.max(1, Math.round(w.deaths * 0.4)),
              frustrated_reports: i % 3 === 0 ? 2 : 0,
              avg_enemy_feeling: af,
              unfairness_score: unfair,
              unfairness_has_feel: w.feeling_n > 0,
            };
          });
          const s0 = pub[0];
          const sample = s0 ? { schema_version: 2, app_version: "0.27.0-dev", mode: s0.mode, result: s0.result, feeling: s0.feeling || null } : null;
          return {
            endpoint_ready: true,
            live: false,
            live_ready: false,
            live_baseline: { ready: false, min_contributors: 25, min_matches: 500, contributors: 1, matches: pub.length },
            active_scope: f.scope === "self" ? "self" : "lobbies",
            cohort_set: false,
            available_modes,
            available_ranks,
            available_seasons: [12, 11, 10],
            available_patches: [{ version: "12.9.0", season: 12, title: "Update 12.9.0", released_at: "2026-12-24T12:00:00Z", ended_at: null, url: "https://www.reachthefinals.com/patchnotes/12-90", is_hotfix: false, is_major: false, change_count: 5 }],
            count: pub.length,
            sample,
            rollup: {
              total_matches: pub.length,
              total_wins,
              total_decided,
              total_elims,
              total_deaths,
              total_assists,
              total_revives,
              rated_matches: fN,
              avg_feeling: fN ? fSum / fN : null,
              feeling_counts,
              maps: sortB(maps),
              modes: sortB(modes),
              builds: sortB(builds),
              weapons: wRows,
              ranks: sortB(ranks),
              weapon_meta,
              team_comps: [
                { comp: "HLM", team_size: 3, rounds: 18, decided: 18, wins: 7, avg_cash: 22000, avg_wipes: 0.9 },
                { comp: "HMM", team_size: 3, rounds: 12, decided: 12, wins: 5, avg_cash: 20500, avg_wipes: 0.8 },
              ],
              comp_matchups: [
                { team_size: 3, comp: "HLM", vs_comp: "HLL", matches: 9, wins: 6, wr: 0.67 },
              ],
              loadout_synergies: [
                { anchor: "AKM", build: "M", partner_kind: "gadget", partner: "Defibrillator", matches: 14, decided: 14, wins: 8, wr_lift: 0.08 },
                { anchor: "AKM", build: "M", partner_kind: "specialization", partner: "Healing Beam", matches: 11, decided: 11, wins: 6, wr_lift: 0.05 },
                { anchor: "AKM", build: "M", partner_kind: "teammate_weapon", partner: "Flamethrower", matches: 6, decided: 6, wins: 4, wr_lift: 0.11 },
              ],
              patch_impacts: [],
              specialist_vs_flex: wRows.slice(0, 6).map((w, i) => ({
                weapon_id: w.key,
                specialist_matches: Math.max(2, w.matches),
                specialist_wins: Math.min(Math.max(2, w.matches), w.wins + (i % 2)),
                flex_matches: Math.max(2, Math.round(w.matches * 0.6)),
                flex_wins: Math.max(0, Math.round(w.wins * 0.5)),
              })),
              opportunity_cost: wRows.slice(0, 6).map((w, i) => ({
                weapon_id: w.key,
                teammate_rounds: Math.max(2, w.matches * 2),
                avg_mate_deaths: 3.4 + (i % 4) * 0.9,
                avg_team_wipes: 0.8 + (i % 3) * 0.4,
                avg_lost_fights: 1.5,
              })),
              matchups: [
                { weapon_id: "AKM", killer_build: "M", victim_build: "L", kills: 18, headshot_kills: 6, quick_revived: 2 },
                { weapon_id: "LH1", killer_build: "L", victim_build: "M", kills: 14, headshot_kills: 7, quick_revived: 1 },
                { weapon_id: "SA1216", killer_build: "H", victim_build: "M", kills: 12, headshot_kills: 1, quick_revived: 3 },
                { weapon_id: "FCAR", killer_build: "M", victim_build: "H", kills: 10, headshot_kills: 4, quick_revived: 1 },
                { weapon_id: "Flamethrower", killer_build: "H", victim_build: "L", kills: 9, headshot_kills: 0, quick_revived: 0 },
              ],
            },
          };
        }
        case "export_open_data": return `C:\\Users\\you\\Videos\\Finals Replay\\vshub-open-data.${args.format === "csv" ? "csv" : "json"}`;
        case "records": return !new URLSearchParams(location.search).has("viewer"); // Dev hook: ?viewer = Finals Replay records
        case "recorder_running": return !new URLSearchParams(location.search).has("off"); // Dev hook: ?viewer&off = it isn't running
        case "take_open_game": return null;
        case "app_version": return "0.26.0-dev";
        case "mic_test_start": mockMic = { volume: args.volume, t0: performance.now() }; return null;
        case "mic_test_stop": mockMic = null; return null;
        case "mic_test_volume": if (mockMic) mockMic.volume = args.volume; return null;
        case "mic_test_level": { if (!mockMic) return null; const t = (performance.now() - mockMic.t0) / 1000, talk = Math.max(0, Math.sin(t * 2.3)) * (0.6 + 0.4 * Math.sin(t * 17)); return Math.min(1, talk * mockMic.volume / 100 * 0.85); }
        case "list_mics": return [{ id: "{0.0.1.00000000}.{mic-array}", name: "Microphone Array (Realtek Audio)" }, { id: "{0.0.1.00000000}.{headset}", name: "Headset Microphone (USB Audio)" }];
        // Dev hooks: ?check=problems = what can go wrong, &check=game = with the game open, ?idle = no match on
        case "check_start": mockCheck = performance.now(); return null;
        case "check_stop": mockCheck = null; return null;
        case "open_windows_settings": window.__lastSettingsPage = args.page; return null;
        case "check_progress": {
          if (mockCheck == null) return null;
          const q = new URLSearchParams(location.search).get("check"), t = (performance.now() - mockCheck) / 1000, game = q === "game" || q === "problems";
          const f = (grade, code, detail = null) => ({ grade, code, detail }), wave = Math.abs(Math.sin(t * 3)) * 0.7, mic = settings.record_mic;
          const report = q === "problems" ? { path: null, picture: f("bad", "encoder", "could not start encoder: 0xC00D36B4"), sound: f("look", "silent"), mic: f("bad", "not_opened"), reading: f("look", "not_english") }
            : { path: "/devtest/recordings/chunks/c1.webm", picture: f("good", "ok"), sound: f("good", "ok"), mic: mic ? f("good", "ok") : f("off", "off"), reading: f("good", game ? "menu" : "app") };
          return { step: t < 2.5 ? "recording" : t < 3.2 ? "looking" : "done", game, sound: wave, mic: mic ? wave * 0.8 : 0, report: t < 3.2 ? null : report };
        }
        case "get_update": case "check_update":
          return new URLSearchParams(location.search).has("update") ? { version: "0.3.0", current: "0.2.0", notes: "- Update from inside the app\n- Faster exports" } : null;
        case "update_blocked": return new URLSearchParams(location.search).get("update") === "wait" ? "Close THE FINALS first, so no match is cut off." : null; // Dev hook: ?update=wait
        case "install_update": {
          let p = 0;
          await new Promise((done) => { const t = setInterval(() => { p = Math.min(1, p + 0.25); (mockListeners["update-progress"] || []).forEach((cb) => cb({ payload: p })); if (p >= 1) { clearInterval(t); done(); } }, 300); });
          return null;
        }
        case "cancel_export": window.__stopExport = true; return null;
        case "export_game": case "export_clip": case "render_clip": case "render_reel": {
          window.__lastExport = args;
          const clip = cmd !== "export_game", id = cmd === "render_reel" ? "reel" : args.id || args.path;
          window.__stopExport = false;
          let p = 0;
          const emit = (payload) => (mockListeners.export || []).forEach((cb) => cb({ payload }));
          const t = setInterval(() => {
            p = Math.min(1, p + 0.2);
            if (window.__stopExport) { clearInterval(t); emit({ id, clip, progress: 0, path: null, error: "cancelled" }); }
            else if (p < 1) emit({ id, clip, progress: p, path: null, error: null });
            else {
              clearInterval(t);
              const path = clip ? `/devtest/recordings/chunks/c1.webm?new${mockClips.length}` : `C:\\Users\\you\\Videos\\Finals Replay\\exports\\${args.id}.mp4`, frame = args.scene || args.scenes?.[0] || { width: 1920, height: 1080 };
              if (clip) mockClips.push({ title: args.title || "Clip", map: null, at_ms: Date.now(), made_ms: Date.now(), length_ms: 12e3, dated: true, bytes: 3.1e7, path, width: frame.width, height: frame.height });
              emit({ id, clip, progress: 1, path, error: null });
            }
          }, 300);
          return null;
        }
        // Dev hooks: ?copy=rough = a long clip, busy = the clipboard is taken, fail = it can't be made
        case "copy_clip": {
          window.__lastCopy = args; window.__stopExport = false;
          const q = new URLSearchParams(location.search).get("copy"), emit = (more) => (mockListeners.copy || []).forEach((cb) => cb({ payload: { key: args.key, progress: p, done: null, error: null, ...more } }));
          let p = 0;
          const t = setInterval(() => {
            p = Math.min(1, p + 0.2);
            if (window.__stopExport) { clearInterval(t); emit({ error: "cancelled" }); }
            else if (p < 1) emit({});
            else { clearInterval(t); emit(q === "fail" ? { error: "it's too long to fit in 20 MB. Clips of up to 5 minutes do" } : { done: { path: "C:\\Users\\you\\AppData\\Local\\Temp\\VSHUB Clips\\a.mp4", bytes: 18.7e6, rough: q === "rough", pasteable: q !== "busy" } }); }
          }, 300);
          return null;
        }
        // Dev hook: ?card=busy = the clipboard is taken
        case "copy_card": window.__lastCard = args; if (new URLSearchParams(location.search).get("card") === "busy") throw "another program is using the clipboard"; return null;
        case "save_card": window.__lastCard = args; return `C:\\Users\\you\\Videos\\Finals Replay\\cards\\${decodeURIComponent(options.headers.name)}.png`;
        // Dev hooks: ?yt = can publish, &on = connected, &drop = the connection drops, &ytfail = YouTube refuses
        case "youtube_status": return mockYt ? { ...mockYt } : null;
        case "youtube_connect": await new Promise((ok, no) => { window.__stopYt = () => no("cancelled"); setTimeout(ok, 1500); }); mockYt.connected = true; return null;
        case "youtube_disconnect": mockYt.connected = false; return true;
        case "youtube_open": window.__lastOpen = args; return null;
        case "youtube_stop": window.__stopYt?.(); return null;
        case "youtube_publish": {
          window.__lastPublish = args;
          const q = new URLSearchParams(location.search), emit = (more) => (mockListeners.youtube || []).forEach((cb) => cb({ payload: { path: args.path, progress: p, waiting: false, video: null, error: null, ...more } }));
          let p = 0, n = 0;
          const t = setInterval(() => {
            n++;
            if (q.has("drop") && n > 2 && n < 8) return emit({ waiting: true });
            p = Math.min(1, p + 0.13);
            if (q.has("ytfail") && p > 0.5) { clearInterval(t); emit({ error: "Your channel has reached YouTube's limit for uploads. Try again tomorrow." }); }
            else if (n > 10 + (q.has("drop") ? 5 : 0)) { clearInterval(t); emit({ progress: 1, video: { id: "abcDEF123-_", channel: "Ranger", visibility: args.post.visibility } }); }
            else emit({});
          }, 300);
          window.__stopYt = () => { clearInterval(t); emit({ error: "cancelled" }); };
          return null;
        }
        // Dev hooks: ?cap = captions are downloaded already, &mixed = without the voice by itself, &quiet = nobody talks, &friends = friends talk too
        case "captions_status": return { ready: mockCap, bytes: 190085487, languages: ["en", "pt", "es", "fr", "ja"], friends_ready: mockFriends, friends_bytes: 42570157 };
        case "get_captions_model": for (let p = 0; p <= 1; p += 0.1) { await new Promise((ok) => setTimeout(ok, 200)); if (window.__stopCap) { window.__stopCap = false; throw "cancelled"; } (mockListeners["captions-model"] || []).forEach((cb) => cb({ payload: p })); } if (args?.friends) mockFriends = true; else mockCap = true; return null;
        case "stop_captions_model": window.__stopCap = true; return null;
        case "remove_captions_model": mockCap = false; return null;
        case "hear_clip": {
          (window.__heard ||= []).push(args); await new Promise((ok) => setTimeout(ok, 700));
          const q = new URLSearchParams(location.search), say = ["Two on the roof, two on the roof!", "Eu vou por trás, segura aí", "Nice, got him.", "One more, he's one shot"];
          return { lines: q.has("quiet") ? [] : say.map((text, i) => ({ from: args.clip.from_ms + 3200 + i * (q.has("friends") ? 1500 : 2600), to: args.clip.from_ms + 5400 + i * (q.has("friends") ? 1500 : 2600), text, ...(q.has("mixed") ? {} : { who: q.has("friends") ? [0, 1, 2, 1][i] : 0 }) })), language: "en", alone: !q.has("mixed") };
        }
        case "same_voices": return args.clips.map((c, n) => c.lines.map((_, i) => (n % 2 ? [1, 0, 1] : [0, 1, 0])[i % 3])); // Friends swap places every other clip
        case "list_music": return mockSongs;
        case "add_music": { const name = decodeURIComponent(options.headers.name); if (!/\.(mp3|m4a|aac|wav|flac|ogg)$/i.test(name)) throw "That kind of file can't be used. Pick an MP3, M4A, AAC, WAV, FLAC or OGG file."; const s = { path: URL.createObjectURL(new Blob([args])), name: name.replace(/\.\w+$/, "") }; mockSongs.push(s); return s; }
        case "open_music_folder": return null;
        // Dev hook: ?noclips = an empty clips folder
        case "list_clips": return new URLSearchParams(location.search).has("noclips") ? [] : mockClips.map((c) => ({ ...c }));
        case "rename_clip": { const c = mockClips.find((x) => x.path === args.path); c.title = args.title; return c.path; }
        case "delete_clip": mockClips.splice(mockClips.findIndex((x) => x.path === args.path), 1); return null;
        case "list_sessions": return [...summaries, ...mockVideoMatches()].sort((a, b) => b.started_ms - a.started_ms);
        // Dev hook: ?board = scores saved from the leaderboard
        case "leaderboard_points": return mockBoard;
        case "save_leaderboard_point": mockBoard.push({ at_ms: Date.now(), season: args.season, place: args.place, score: args.score }); return mockBoard;
        case "ranked_history": return new URLSearchParams(location.search).has("norank") ? [] : history;
        // Dev hook: ?old = a folder of old recordings, being read
        case "old_recordings": return structuredClone(mockOld);
        case "old_now": return structuredClone(mockOld.now);
        case "add_old_folder": Object.assign(mockOld, oldSample); return mockOld.videos.length;
        case "remove_old_folder": Object.assign(mockOld, { folders: [], videos: [] }); return structuredClone(mockOld);
        case "say_old_name": mockOld.maybe = []; if (args.mine) mockOld.names.push(args.name); return structuredClone(mockOld);
        case "set_old_names": mockOld.names = args.names.map((n) => n.trim()).filter(Boolean); return structuredClone(mockOld);
        case "fix_old_elim": {
          const f = mockOld.videos.flatMap((v) => v.found).find((x) => x.id === args.id), e = f.elims.find((x) => Math.abs(x.at_ms - args.atMs) < 1200);
          if (!e) f.elims.push({ at_ms: args.atMs, weapon: null, who: null, sure: true, gone: false });
          else Object.assign(e, { gone: args.real === false, sure: true });
          f.elims.sort((a, b) => a.at_ms - b.at_ms); const m = f.moments[0], left = f.elims.filter((x) => !x.gone); m.count = left.length; m.weapons = left.map((x) => x.weapon); m.kind = ["clip", "elim"][m.count] || "elims";
          return structuredClone(mockOld);
        }
        case "set_old_level": mockOld.now.level = settings.import_level = args.level; mockOld.now.left_ms = mockOld.now.waiting ? { light: 52, balanced: 27, full: 14 }[args.level] * 60e3 : null; return structuredClone(mockOld.now);
        case "game_lists": return { modes: [["Core modes", ["Ranked", "Cashout"]], ["Quickplay", ["Quick Cash", "Point Break", "Power Shift", "Team Deathmatch"]], ["Limited-time and past modes", ["Bank It", "Blast Off", "Heavy Hitters"]]], maps: [["Maps", Object.keys(MAP_PICTURE)], ["Event maps", ["Final Stage", "Pop Drop Stadium"]]], sides: ["Point Break", "Power Shift", "Team Deathmatch", "Blast Off", "Heavy Hitters"] };
        case "place_old_video": { const v = mockOld.videos.find((x) => x.id === args.id); v.bucket = args.to; v.moved = !v.moved; v.found.forEach((f) => (f.is_match = args.to === "match")); return structuredClone(mockOld); }
        case "say_old_match": {
          const f = mockOld.videos.flatMap((v) => v.found).find((x) => x.id === args.id), s = f.summary; Object.assign(s.video.said, args.said);
          for (const k of ["map", "mode"]) if (args.said[k]) f[k] = s[k] = args.said[k];
          if (args.said.end) { s.result = { won: "victory", lost: "out", cut: null }[args.said.end]; s.video.counts = !!s.result; }
          return structuredClone(mockOld);
        }
        case "pause_old": mockOld.paused = args.on; mockOld.now.held = args.on ? "paused" : null; return structuredClone(mockOld);
        case "map_art": return ({ "Fangwai City": { images: [], colour: [186, 23, 68] }, "Galaxy Estates": { images: [], colour: [214, 127, 35] } });
        case "get_session": {
          const oldOne = mockOld.videos.flatMap((v) => v.found.map((f) => [f, v])).find(([f]) => f.id === args.id);
          if (oldOne && oldOne[0].moments.length) return { session: { id: args.id }, chunks: [{ path: oldOne[0].moments[0].path, start_ms: oldOne[1].at_ms, end_ms: oldOne[1].at_ms + oldOne[1].length_ms, exists: true }] };
          // Dev hook: ?real=<served recordings dir> loads a real report + chunks over HTTP.
          const real = new URLSearchParams(location.search).get("real");
          if (real) {
            const s = await fetch(`${real}/sessions/${args.id}.json`).then((r) => r.json());
            window.__mockView = { session: s, chunks: s.chunks.map((c) => ({ ...c, path: `${real}/chunks/${c.file}`, exists: true })), live: false, costs: s.costs || [] };
            return window.__mockView;
          }
          const cost = (kind, round, at, score, more = {}) => ({ kind, round, count: at.length, all: false, elims: 0, span_ms: at[at.length - 1] - at[0], who: [], by: null, late: false, at, from_ms: at[0] - 8000, score, ...more });
          const r2 = s0 + 13 * 60e3;
          // Dev hook: ?nocosts = nothing stood out
          const costs = new URLSearchParams(location.search).has("nocosts") ? [] : [
            cost("wiped", 1, [r2 + 742e3, r2 + 747e3, r2 + 751e3], 95, { all: true, late: true }), cost("wiped", 0, [s0 + 420e3], 60),
            cost("lost_fight", 0, [s0 + 143e3, s0 + 150e3], 45, { elims: 1, who: ["Moss"] }), cost("late", 1, [r2 + 770e3], 50, { who: ["BADGUY"], late: true }),
            cost("same_player", 1, [r2 + 90e3, r2 + 420e3, r2 + 560e3], 38, { who: ["A_very_long_opponent_name"] }), cost("again", 0, [s0 + 300e3, s0 + 331e3], 30)].sort((a, b) => b.score - a.score);
          const icon = btoa(Array.from({ length: 38 * 32 }, (_, i) => { const x = (i % 38) - 19, y = Math.floor(i / 38) - 16; return String.fromCharCode(Math.abs(x + y) < 4 || Math.abs(x - y) < 3 ? 240 : 0); }).join(""));
          const ask = (id, ask, t_ms, guesses, more = {}) => ({ id, ask, round: 1, t_ms, yours: true, event: null, rows: [], read: null, team: null, guesses: guesses.map((name) => ({ name, team: null })), picture: null, icon: null, ...more });
          const questions = new URLSearchParams(location.search).has("sure") ? [] : [ask("e7", "death", r2 + 420e3, ["BADGUY", "Harrow"], { event: 7, read: "B4DCUY" }), ask("k1", "weapon", r2 + 60e3, ["Sword", "FCAR"], { icon, rows: [0, 1, 2] }), ask("k2", "weapon", r2 + 90e3, [], { icon })];
          if (oldOne) { const { id, mode, map, result } = oldOne[0].summary; return { session: { ...structuredClone(session), id, mode, map, result, ranked: null }, chunks: [], live: false, costs: [], questions: [], skipped: [], answered: [] }; }
          return (window.__mockView = { session, chunks: [], kept: !!summaries.find((x) => x.id === args.id)?.kept, live: false, costs, questions, skipped: [], answered: [] });
        }
        // Names and weapons to confirm. Dev hook: ?sure = nothing to ask
        case "answer_question": case "skip_question": case "undo_answer": case "ask_skipped": {
          const v = window.__mockView, i = v.questions.findIndex((q) => q.id === args.id);
          if (cmd === "ask_skipped") v.questions.push(...v.skipped.splice(0));
          else if (cmd === "undo_answer") v.questions.push(v.answered.splice(v.answered.findIndex((a) => a.id === args.id), 1)[0].q);
          else if (cmd === "skip_question") v.skipped.push(...v.questions.splice(i, 1));
          else { const [q] = v.questions.splice(i, 1); v.answered.push({ id: q.id, ask: q.ask, round: q.round, t_ms: q.t_ms, answer: args.answer, rows: q.rows.length || 1, q }); }
          return { ...v };
        }
        case "list_weapons": return ["AKM", "FCAR", "Frag Grenade", "Mine", "Sword", "Throwing Knives"];
        case "taught_count": return [2, 1];
        case "forget_taught": return null;
        case "update_event": {
          const v = window.__mockView;
          for (const m of v.session.matches) for (const e of m.events) if (e.id === args.eventId) e.status = args.action === "remove" ? "removed" : "unverified";
          return v;
        }
        case "add_event": {
          const v = window.__mockView, m = [...v.session.matches].reverse().find((x) => x.started_ms <= args.tMs) || v.session.matches[0];
          m.events.push({ id: Date.now() % 1e9, t_ms: args.tMs, kind: args.kind, detail: "Added manually", source: "manual", confidence: 1, status: "unverified", range_start_ms: null, user_locked: true });
          m.events.sort((a, b) => a.t_ms - b.t_ms);
          return v;
        }
        case "set_event_who": {
          const v = window.__mockView;
          for (const m of v.session.matches) for (const e of m.events) if (e.id === args.eventId) {
            e.user_who = args.who || undefined;
            if (args.who) { e.detail = args.who; e.team = m.lobby?.players?.find((p) => p.name === args.who)?.team || null; }
          }
          return v;
        }
        case "set_ranked_rs": {
          const v = window.__mockView, r = (v.session.ranked ||= {});
          r.rs_before_manual = args.before; r.rs_after_manual = args.after;
          const st = r.rs_before_manual ?? r.rs_start ?? r.rs_before, en = r.rs_after_manual ?? r.rs_after;
          r.rs_start = st; r.rs_after = en; if (st != null && en != null) r.total = en - st;
          return v;
        }
        default: return null;
      }
    },
    listen: (ev, cb) => { (mockListeners[ev] ||= []).push(cb); },
  };
})();

// Native-feeling window: our top bar is the title bar (drag to move,
// double-click to maximise), with our own window buttons. No browser
// context menu or browser shortcuts.
(() => {
  const win = T?.window?.getCurrentWindow?.();
  const b = (id, f) => { const el = document.getElementById(id); if (el) el.onclick = f; };
  b("w-min", () => win?.minimize());
  b("w-max", () => win?.toggleMaximize());
  b("w-close", () => invoke("close_window").catch(() => win?.close()));
  b("update-btn", () => { if (state.updateP == null) showUpdate(); });
  // Tauri moves the window from the empty parts of the top bar. Its links and
  // buttons move it too, once the mouse travels while held; a plain click
  // still opens them.
  const bar = $(".topbar");
  let from = null, moved = false;
  bar.addEventListener("dragstart", (e) => e.preventDefault());
  document.addEventListener("mousedown", (e) => {
    moved = false;
    from = e.button === 0 && e.target.closest(".topbar a, .topside button") ? [e.clientX, e.clientY] : null;
  }, true);
  document.addEventListener("mousemove", (e) => {
    if (!from) return;
    if (!(e.buttons & 1)) { from = null; return; }
    if (Math.hypot(e.clientX - from[0], e.clientY - from[1]) < 5) return;
    from = null; moved = true;
    win?.startDragging().catch(() => {});
  });
  // Letting go over the same link isn't a click on it. Keyboard clicks have no detail.
  bar.addEventListener("click", (e) => { if (moved && e.detail) { e.preventDefault(); e.stopPropagation(); } moved = false; }, true);
  document.addEventListener("contextmenu", (e) => { if (!e.target.closest("input, textarea, [contenteditable]")) e.preventDefault(); });
  document.addEventListener("keydown", (e) => {
    const k = e.key.toLowerCase();
    if (e.key === "F5" || e.key === "F7" || ((e.ctrlKey || e.metaKey) && ["r", "p", "f", "g", "j", "u", "s"].includes(k))) e.preventDefault();
  }, true);
})();

boot();

// ------------------------------------------------------- RS entered by hand
// Where the RS going in can be seen in the footage: your row on the first
// scoreboard read that showed it (any scoreboard read otherwise).
function rsMoments(s) {
  const reads = s.matches.flatMap((m) => m.roster_reads || []);
  const withRs = reads.filter((r) => r.rows.some((x) => x.own && x.rs != null)).map((r) => r.t_ms);
  const boards = [...reads.map((r) => r.t_ms), ...s.matches.flatMap((m) => (m.scoreboards || []).map((x) => x.t_ms))].sort((a, b) => a - b);
  const before = withRs[0] ?? boards[0] ?? (s.matches[0] ? s.matches[0].started_ms + 30000 : null);
  return { before };
}
function rsEditor(s) {
  const r = s.ranked;
  const start = r.rs_start ?? r.rs_before ?? r.rs_before_chained;
  // Only the RS going in is on screen during the game (your scoreboard row).
  const field = (id, label, manual, shown, find) => `<label>${label}
      <input type="number" id="${id}" min="0" max="200000" step="1" value="${manual ?? ""}" placeholder="${shown != null ? shown : "?"}">
      ${find ? `<button class="btn small" data-find="${id}" title="Show it in the video" aria-label="Show it in the video">${ico("play", "solid")}</button>` : ""}</label>`;
  return `<div class="rs-pop panel" id="rs-pop" hidden>
    ${field("rs-b", "RS before", r.rs_before_manual, start, true)}
    ${field("rs-a", "RS after", r.rs_after_manual, r.rs_after, false)}
    <button class="btn small primary" id="rs-save">${ico("check")}Save</button>
    <button class="btn small ghost" id="rs-cancel">Cancel</button>
  </div>`;
}
function wireRsEditor(s) {
  const pop = $("#rs-pop"), btn = $("#rs-edit"); if (!pop || !btn) return;
  btn.onclick = () => { pop.hidden = !pop.hidden; if (!pop.hidden) $("#rs-b").focus(); };
  $("#rs-cancel").onclick = () => (pop.hidden = true);
  const at = rsMoments(s);
  $$("[data-find]", pop).forEach((b) => {
    b.onclick = (ev) => {
      ev.preventDefault();
      const t = at.before;
      if (t == null) { toast("No footage for this game."); return; }
      const go = () => { footage?.seek(t, false); };
      if (state.report.tab !== "replay") { state.report.tab = "replay"; drawReport(); $("#rs-pop").hidden = false; setTimeout(go, 50); } else go();
    };
  });
  const num = (id) => { const v = $(id).value.trim(); return v === "" ? null : Math.round(Number(v)); };
  $("#rs-save").onclick = async () => {
    const before = num("#rs-b"), after = num("#rs-a");
    if ([before, after].some((v) => v != null && (isNaN(v) || v < 0 || v > 200000))) { toast("RS must be a number from 0 to 200,000."); return; }
    try { state.report.view = blueVsRed(await invoke("set_ranked_rs", { sessionId: s.id, before, after })); } catch (err) { toast(esc(err)); return; }
    state.ranked = null;
    const t = footage?.abs?.();
    if (!drawReport("edit") && t != null) footage?.seek(t, false);
  };
  for (const id of ["#rs-b", "#rs-a"]) $(id).onkeydown = (e) => { e.stopPropagation(); if (e.key === "Enter") $("#rs-save").click(); if (e.key === "Escape") pop.hidden = true; };
}
