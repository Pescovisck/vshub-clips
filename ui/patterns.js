"use strict";
// What repeats over many matches, on the Stats side: what your wins have in
// common, what keeps going wrong, and whether a map, weapon, build or teammate
// makes a difference. Something is only called a pattern when luck alone would
// hardly give it, also after looking at this many things at once.
//
// Matches from videos are left out: people keep the ones they won.

const PT_LEAST = 8;    // matches on each side of a comparison
const PT_START = 16;   // matches with a known end before anything is compared
const PT_LUCK = 0.1;   // of the patterns shown, at most about one in ten is luck
const PT_SHOWN = 3, PT_ROWS = 8;

// The chance of being at least this far out, either way.
function luckOf(z) {
  const x = Math.abs(z) / Math.SQRT2, t = 1 / (1 + 0.3275911 * x);
  return Math.min(1, t * (0.254829592 + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429)))) * Math.exp(-x * x));
}
function byMode(list) {
  const m = new Map();
  for (const s of list) m.set(statMode(s), [...(m.get(statMode(s)) || []), s]);
  return [...m.values()];
}
// How far `x` is from what it would be if it had nothing to do with being
// `inside`, comparing each match only with others of its mode: Quick Cash and
// Power Shift aren't won equally often. Null when there's nothing to compare.
function apart(list, inside, x) {
  let off = 0, spread = 0;
  for (const l of byMode(list)) {
    const n = l.filter(inside).length, all = l.length;
    if (!n || n === all) continue;
    const v = l.map((s) => x(s, l)), mean = v.reduce((a, b) => a + b, 0) / all;
    l.forEach((s, i) => { if (inside(s)) off += v[i] - mean; });
    spread += (v.reduce((a, b) => a + (b - mean) ** 2, 0) / (all - 1)) * n * (all - n) / all;
  }
  return spread > 1e-9 ? off / Math.sqrt(spread) : null;
}
// The ones that hold with this many looked at (Benjamini and Hochberg).
function holds(found) {
  const s = [...found].sort((a, b) => a.p - b.p);
  let k = 0;
  s.forEach((f, i) => { if (f.p <= (PT_LUCK * (i + 1)) / s.length) k = i + 1; });
  return s.slice(0, k);
}

// ---- what you do in the matches you win and the ones you lose
const troubleOf = (s, kind) => (s.troubles || []).find((t) => t.kind === kind);
const HABITS = {
  wiped: { of: (s) => troubleOf(s, "wiped")?.times || 0, name: "Team wipes", one: "team wipe", less: "You win more when your team isn't wiped as often" },
  lost_fight: { of: (s) => troubleOf(s, "lost_fight")?.times || 0, name: "Fights that cost two of you", one: "lost fight", less: "You win more when you lose fewer fights together" },
  deaths: { of: (s) => s.totals.deaths, name: "Deaths", one: "death", less: "You win more when you go down less", do: "Before you go in, check that a teammate is close enough to pick you up." },
  elims: { of: (s) => s.totals.elims, name: "Elims", one: "elim", more: "You win more when you get more elims" },
  assists: { of: (s) => s.totals.assists, name: "Assists", one: "assist", more: "You win more when you get more assists", do: "Shoot what your teammates are shooting at." },
  revives: { of: (s) => s.totals.revives, name: "Revives", one: "revive", more: "You win more when you pick teammates up", do: "A teammate back on their feet is worth the few seconds." },
};
function habitsOf(list) {
  const known = list.filter((s) => won(s) != null), long = (s) => Math.max(3, ((s.ended_ms ?? s.started_ms) - s.started_ms) / 60e3);
  const out = Object.entries(HABITS).map(([k, h]) => {
    // Modes where it never differs say nothing: there are no team wipes in Point Break.
    const l = byMode(known).filter((g) => new Set(g.map(h.of)).size > 1 && new Set(g.map(won)).size > 1).flat();
    const w = l.filter(won), o = l.filter((s) => !won(s)), avg = (g) => (g.length ? g.reduce((n, s) => n + h.of(s), 0) / g.length : null);
    // A longer match has more of everything, so it has to hold per minute too.
    const z = apart(l, won, h.of), zm = apart(l, won, (s) => h.of(s) / long(s));
    const enough = w.length >= PT_LEAST && o.length >= PT_LEAST && z != null && zm != null;
    return { k, l, win: avg(w), lose: avg(o), z, p: !enough ? null : z * zm <= 0 ? 1 : Math.max(luckOf(z), luckOf(zm)), split: splitOf(l, h.of) };
  });
  // Only in the direction that makes sense: more deaths don't win matches.
  const sure = holds(out.filter((f) => f.p != null)).filter((f) => f.split && (f.z < 0 ? HABITS[f.k].less && f.split.few.p > f.split.many.p : HABITS[f.k].more && f.split.many.p > f.split.few.p));
  return { all: out, sure };
}
// The matches in two halves as even as they get, never the cut that looks best.
function splitOf(l, of) {
  const half = (g) => ({ g, n: g.length, won: g.filter(won).length, p: g.filter(won).length / g.length });
  let best = null;
  for (const at of new Set(l.map(of))) {
    const few = l.filter((s) => of(s) < at), many = l.filter((s) => of(s) >= at), off = Math.abs(few.length - many.length);
    if (few.length >= PT_LEAST && many.length >= PT_LEAST && (!best || off < best.off)) best = { at, off, few: half(few), many: half(many) };
  }
  return best;
}

// ---- where, with what and with whom
// The weapon that got you the most elims in a match. Only having used one isn't
// enough: you're more likely to have in a match with more elims.
function mainWeapon(s) {
  const w = Object.entries(s.company?.weapons || {}).sort((a, b) => b[1] - a[1]);
  return w.length && w[0][1] >= 2 && w[0][1] > (w[1]?.[1] || 0) ? w[0][0] : null;
}
const THINGS = {
  maps: { of: (s) => [s.map && mapLook(s.map).title], say: (n) => tr("on {name}", { name: n }), many: "maps" },
  weapons: { of: (s) => [mainWeapon(s)], say: (n) => tr("when {name} is your main weapon", { name: n }), many: "weapons" },
  builds: { of: (s) => [BUILDS[s.company?.build]], say: (n) => tr("as {name}", { name: tr(n) }), many: "builds" },
  teammates: { of: (s) => s.company?.mates || [], say: (n) => tr("with {name}", { name: n }), many: "teammates" },
  session: { of: (s, spot) => spot.get(s.id) || [], say: (n) => tr(n) },
};
// Where in a session each match was, and whether it came right after a loss.
function spotsOf(all) {
  const out = new Map();
  for (const g of playSessions(all)) {
    const l = [...g].reverse();
    l.forEach((s, i) => out.set(s.id, [i === 0 && "in the first match of a session", i >= 3 && "from the fourth match of a session on", i > 0 && won(l[i - 1]) === false && "right after a loss"].filter(Boolean)));
  }
  return out;
}
function thingsOf(list, all) {
  const spot = spotsOf(all), out = [];
  for (const [k, t] of Object.entries(THINGS)) {
    // Not the ones where it couldn't be read: those are no "other" to compare with.
    const l = k === "session" || k === "teammates" ? list : list.filter((s) => t.of(s, spot).some(Boolean)), groups = new Map();
    for (const s of l) for (const n of t.of(s, spot)) if (n) groups.set(n, new Set([...(groups.get(n) || []), s]));
    for (const [n, g] of groups) {
      const inside = (s) => g.has(s);
      for (const by of ["win", "kd"]) {
        // Only modes with matches on both sides can be compared.
        const fair = byMode(by === "win" ? l.filter((s) => won(s) != null) : l).filter((m) => m.some(inside) && !m.every(inside)), here = fair.flatMap((m) => m.filter(inside)), rest = fair.flatMap((m) => m.filter((s) => !inside(s)));
        if (here.length < PT_LEAST || rest.length < PT_LEAST) continue;
        const ratio = (m) => { const a = sumUp(m); return a.elims / Math.max(a.deaths, 1); };
        const rates = new Map(fair.map((m) => [m, ratio(m)]));
        const z = by === "win" ? apart(fair.flat(), inside, (s) => +won(s)) : apart(fair.flat(), inside, (s, m) => s.totals.elims - rates.get(fair.find((f) => f[0] === m[0])) * s.totals.deaths);
        if (z == null) continue;
        // What the other matches come to, in the modes these were in.
        const usual = fair.reduce((a, m) => { const o = m.filter((s) => !inside(s)), c = m.length - o.length; return a + c * (by === "win" ? o.filter(won).length / o.length : ratio(o)); }, 0) / here.length;
        const v = by === "win" ? here.filter(won).length / here.length : ratio(here);
        // Mixed modes can turn the plain numbers around: then there's nothing clear to show.
        if ((v - usual) * z <= 0) continue;
        out.push({ k, n, by, z, p: luckOf(z), v, usual, g: here });
      }
    }
  }
  return { all: out, sure: oneEach(holds(out)), near: oneEach([...out].sort((a, b) => a.p - b.p)) };
}
// Winning more and a better K/D on the same map is one thing: the clearer one.
const oneEach = (l) => l.filter((f, i) => l.findIndex((x) => x.k === f.k && x.n === f.n) === i);

// ------------------------------------------------------------- on the page
let ptOpened = null; // the map, weapon... whose matches are shown
const ptThing = (f) => { ptOpened = f; return behind(f.g, ptTitle(f)); };
const ptShow = (f, v) => (f.by === "win" ? pct(v) : v.toFixed(2));
const ptTitle = (f) => {
  const where = THINGS[f.k].say(f.n);
  return f.by === "win"
    ? tr(f.z > 0 ? "You win more {where}" : "You win less {where}", { where })
    : tr(f.z > 0 ? "Your K/D is better {where}" : "Your K/D is worse {where}", { where });
};
const ptBar = (name, v, of, text, good) => `<div class="pt-bar"><span title="${esc(name)}">${esc(name)}</span><span class="rec-bar"><i class="${good ? "" : "low"}" style="width:${Math.min(100, (v / of) * 100)}%"></i></span><b>${text}</b></div>`;
const ptOpen = (key, label) => `<button class="btn small" data-pt="${esc(key)}" aria-expanded="${statPick.open === key}">${esc(label)}</button>`;

function patternsPage(list, all) {
  const known = list.filter((s) => won(s) != null).length;
  if (known < PT_START) return `<h1>${esc(tr("Your patterns"))}</h1><div class="empty">${esc(tr("Patterns take at least {min} recorded matches with a known result, and there are {n} here.", { min: PT_START, n: known }))} ${esc(tr(statPick.days || statPick.mode ? "Pick a longer period or every mode, or play some more." : "Play some more and look again."))}</div>`;
  const h = habitsOf(list), t = thingsOf(list, all), first = h.sure[0], top = first ? tr(HABITS[first.k][first.z < 0 ? "less" : "more"]) : t.sure[0] ? ptTitle(t.sure[0]) : tr("Your patterns");
  return `<h1>${esc(top)}</h1><p class="sub lead">${esc(tr("From {n} recorded by VSHUB Clips.", { n: plural(list.length, "match", "matches") }))}${anyVideo(state.sessions) ? " " + esc(tr("Matches from videos aren't in here: people keep the ones they won, so they can't show what wins.")) : ""}</p>
    ${habitPart(h, top)}${thingPart(t, top)}${troublePart(list)}`;
}
// `top` is already the page's title: not again over its own bars.
const ptHead = (title, top) => (title === top ? "" : `<h2>${esc(title)}</h2>`);
function habitPart(h, top) {
  const cards = h.sure.map((f) => {
    const c = HABITS[f.k], { at, few, many } = f.split, bad = f.z < 0 ? many : few;
    const fewer = at === 1 ? tr("None") : tr("Under {n}", { n: at }), more = tr("{n} or more", { n: plural(at, c.one) });
    const bar = (name, s) => ptBar(name, s.p, 1, `${pct(s.p)}<small>${esc(tr("{w} of {d} won", { w: s.won, d: s.n }))}</small>`, s !== bad);
    const title = tr(c[f.z < 0 ? "less" : "more"]);
    return `<div class="panel pt">${ptHead(title, top)}${bar(fewer, few)}${bar(more, many)}
      <p>${esc(tr(c.do || TIPS[f.k]?.do || ""))}</p>${ptOpen(`habit:${f.k}`, tr("The matches behind it"))}
      ${statPick.open === `habit:${f.k}` ? ptBehind(bad.g, f.k) : ""}</div>`;
  });
  const rows = h.all.filter((f) => f.p != null);
  if (!rows.length) return `<h2 class="sect">${esc(tr("What your wins have in common"))}</h2><div class="empty">${esc(tr("This takes {n} wins and {n} losses in the same modes.", { n: PT_LEAST }))}</div>`;
  const clear = (f) => h.sure.includes(f);
  return `<h2 class="sect">${esc(tr("What your wins have in common"))}</h2>${cards.join("") || `<p class="sub lead">${esc(tr("Nothing you do is clearly different in the matches you win."))}</p>`}
    <div class="panel recs pt-avg"><div class="rec rec-h"><span>${esc(tr("In a match, on average"))}</span><span>${esc(tr("When you win"))}</span><span>${esc(tr("When you lose"))}</span><span></span></div>
    ${rows.map((f) => `<div class="rec"><b>${esc(tr(HABITS[f.k].name))}</b><span>${f.win.toFixed(1)}</span><span>${f.lose.toFixed(1)}</span><span class="${clear(f) ? "" : "sub"}">${esc(tr(clear(f) ? "Clear difference" : "Could be luck"))}</span></div>`).join("")}</div>`;
}
function thingPart(t, top) {
  const of = (f) => Math.max(f.v, f.usual, f.by === "win" ? 1 : 0), card = (f) => `<div class="panel pt">${ptHead(ptTitle(f), top)}
      ${ptBar(f.k === "session" ? tr("These matches") : f.k === "builds" ? tr(f.n) : f.n, f.v, of(f), `${ptShow(f, f.v)}<small>${esc(f.by === "win" ? tr("{w} of {d} won", { w: f.g.filter(won).length, d: f.g.length }) : plural(f.g.length, "match", "matches"))}</small>`, f.z > 0)}
      ${ptBar(tr("Your others, same modes"), f.usual, of(f), `${ptShow(f, f.usual)}<small></small>`, f.z < 0)}
      ${ptOpen(`thing:${f.k}:${f.by}:${f.n}`, tr("The matches behind it"))}${statPick.open === `thing:${f.k}:${f.by}:${f.n}` ? ptThing(f) : ""}</div>`;
  const kinds = Object.entries(THINGS).filter(([k, x]) => x.many && t.all.some((f) => f.k === k)).map(([k, x]) => [new Set(t.all.filter((f) => f.k === k).map((f) => f.n)).size, x.many]);
  const looked = listed([...kinds.map(([n, many]) => `${n} ${tr(n === 1 ? many.slice(0, -1) : many)}`), ...(t.all.some((f) => f.k === "session") ? [tr("when in a session you play")] : [])]);
  const head = `<h2 class="sect">${esc(tr("Maps, weapons, builds and teammates"))}</h2>`;
  if (!t.all.length) return `${head}<div class="empty">${esc(tr("Nothing to compare yet. Each map, weapon, build or teammate needs {n} matches, and as many without it.", { n: PT_LEAST }))}</div>`;
  if (t.sure.length) return `${head}${t.sure.slice(0, 2 * PT_SHOWN).map(card).join("")}<p class="note">${esc(tr("Compared, with {n} matches or more each: {list}.", { n: PT_LEAST, list: looked }))}</p>`;
  return `${head}<div class="panel recs pt-near"><p>${esc(tr("Nothing here clearly helps or hurts you yet. Compared so far, with {n} matches or more each: {list}. These come closest, but could still be luck:", { n: PT_LEAST, list: looked }))}</p>
    ${t.near.slice(0, PT_SHOWN).map((f) => { const key = `thing:${f.k}:${f.by}:${f.n}`; const lbl = f.k === "session" ? tr(f.n) : f.k === "builds" ? tr(f.n) : f.n; return `<button class="rec" data-pt="${esc(key)}" aria-expanded="${statPick.open === key}"><b>${esc(lbl)}</b><span>${esc(f.by === "win" ? tr("{w} of {d} won, usually {usual}", { w: f.g.filter(won).length, d: f.g.length, usual: pct(f.usual) }) : tr("{v} K/D in {n}, usually {usual}", { v: ptShow(f, f.v), n: plural(f.g.length, "match", "matches"), usual: ptShow(f, f.usual) }))}</span></button>${statPick.open === key ? ptThing(f) : ""}`; }).join("")}</div>`;
}
// What went wrong in the most matches.
const PT_WRONG = { wiped: "Team wiped", lost_fight: "Fights that cost two of you", late: "Down in the last minute of a loss", same_player: "Same player, three times or more", again: "Down again right away" };
function wrongRows(list) {
  return Object.keys(PT_WRONG).map((k) => { const of = list.filter(TIPS[k].only || (() => true)), g = of.filter((s) => troubleOf(s, k)); return { k, g, of: of.length, times: g.reduce((n, s) => n + troubleOf(s, k).times, 0) }; })
    .filter((r) => r.g.length > 1).sort((a, b) => b.g.length / b.of - a.g.length / a.of);
}
function troublePart(list) {
  const rows = wrongRows(list);
  if (!rows.length) return "";
  return `<h2 class="sect">${esc(tr("What keeps going wrong"))}</h2><div class="panel recs pt-wrong"><div class="rec rec-h"><span>${esc(tr("What"))}</span><span>${esc(tr("Share of your matches"))}</span><span></span><span>${esc(tr("Times"))}</span><span>${esc(tr("Matches"))}</span></div>
    ${rows.map((r) => `<button class="rec" data-pt="wrong:${r.k}" aria-expanded="${statPick.open === `wrong:${r.k}`}"><b title="${esc(tr(PT_WRONG[r.k]))}">${esc(tr(PT_WRONG[r.k]))}</b><span class="rec-bar"><i class="low" style="width:${(r.g.length / r.of) * 100}%"></i></span><b>${pct(r.g.length / r.of)}</b><span>${r.times}</span><span>${r.g.length}</span></button>${statPick.open === `wrong:${r.k}` ? ptBehind(r.g, r.k) : ""}`).join("")}
    <p class="note">${rows.some((r) => r.k === "late") ? esc(tr("The last minute counts only matches you lost.")) + " " : ""}${esc(tr("Click one for the moments."))}</p></div>`;
}
// The matches behind it, the ones with the most of it first. With its video, a
// match opens at the worst moment.
function ptBehind(list, kind) {
  const h = HABITS[kind], n = (s) => (h ? h.of(s) : troubleOf(s, kind)?.times || 0), less = h?.more ? -1 : 1;
  const g = [...list].sort((a, b) => less * (n(b) - n(a)) || b.started_ms - a.started_ms).slice(0, PT_ROWS);
  return `<div class="behind">${g.map((s) => { const at = s.footage_deleted ? null : troubleOf(s, kind)?.worst.from_ms; return `<button class="bh" data-watch="${esc(s.id)}" ${at == null ? "" : `data-at="${at}"`}><b>${esc(mapLook(s.map, s.id)?.title || tr("Unknown map"))}</b><span>${esc(tr(statMode(s) || "Unknown mode"))}</span>${resultBadge(s)}<span>${esc(h ? plural(n(s), h.one) : n(s) === 1 ? tr("Once") : tr("{n} times", { n: n(s) }))}${at == null ? "" : `, ${esc(tr("watch the worst"))}`}</span><span>${when(s.started_ms).day}, ${hhmm(s.started_ms)}</span></button>`; }).join("")}
    ${list.length > PT_ROWS ? `<p class="note">${esc(tr("{shown} of {total}, the most first.", { shown: PT_ROWS, total: list.length }))}</p>` : ""}</div>`;
}
function wirePatterns(draw) {
  const el = $("#stats");
  $$("[data-pt]", el).forEach((b) => (b.onclick = () => {
    statPick.open = statPick.open === b.dataset.pt ? null : b.dataset.pt;
    draw();
    $$("[data-pt]").find((x) => x.dataset.pt === b.dataset.pt)?.focus();
  }));
  $$("[data-watch]", el).forEach((b) => (b.onclick = () => {
    if (b.dataset.at) state.pick = { id: b.dataset.watch, play: +b.dataset.at };
    location.hash = `#/game/${encodeURIComponent(b.dataset.watch)}`;
  }));
  const box = $("[data-reel]", el)?.closest(".behind");
  if (box && ptOpened) wireBehind(box, ptOpened.g, ptTitle(ptOpened));
}
