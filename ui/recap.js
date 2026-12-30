"use strict";
// How a session compares with your usual, on the Tonight page, and one thing to
// work on. Your usual is your own earlier matches in the same modes, weighed by
// how often you played each mode this session: an evening of Ranked isn't held
// against your Quick Cash. Matches from videos are left out on both sides: they
// are read differently.

const USUAL_LAST = 30, USUAL_DAYS = 90; // at most this many matches of a mode, and no older
const RECAP_LEAST = 3; // fewer matches than this aren't a session to compare
// Something stands out when it happened this often, in this many matches, and
// your usual would give that many only once in fifty sessions.
const OUT_TIMES = 3, OUT_MATCHES = 2, OUT_CHANCE = 0.02;

// The chance of `times` or more when `usual` is what's expected.
function chanceOf(times, usual) {
  let p = Math.exp(-usual), below = 0;
  for (let i = 0; i < times; i++) { below += p; p *= usual / (i + 1); }
  return Math.max(0, 1 - below);
}

// `g`: the session's matches. `all`: every finished match. Null without enough
// to compare.
function recapOf(g, all) {
  const mine = (s) => !s.video && s.ended_ms != null && !!statMode(s);
  const start = g[g.length - 1].started_ms, usual = new Map();
  for (const s of all.filter((s) => mine(s) && s.started_ms < start && s.started_ms > start - USUAL_DAYS * DAY_MS).sort((a, b) => b.started_ms - a.started_ms)) {
    const m = usual.get(statMode(s)) || [];
    if (m.length < USUAL_LAST) m.push(s);
    usual.set(statMode(s), m);
  }
  for (const [m, l] of usual) if (l.length < FEW) usual.delete(m);
  const now = g.filter((s) => mine(s) && usual.has(statMode(s)));
  if (now.length < RECAP_LEAST) return null;
  // What this many matches of these modes usually come to.
  const sums = new Map([...usual].map(([m, l]) => [m, sumUp(l)]));
  const expect = (of) => now.reduce((n, s) => n + of(statMode(s)), 0);
  const was = { n: now.length };
  for (const k of ["elims", "deaths", "assists", "revives"]) was[k] = expect((m) => sums.get(m)[k] / sums.get(m).n);
  // Only the matches whose end was read, on both sides.
  const ended = now.filter((s) => won(s) != null).map((s) => sums.get(statMode(s)));
  was.decided = ended.length && ended.every((t) => t.decided >= FEW) ? ended.length : 0;
  was.won = was.decided ? ended.reduce((n, t) => n + t.won / t.decided, 0) : 0;
  const modes = [...new Set(now.map(statMode))].map((m) => ({ m, n: usual.get(m).length }));
  const left = g.filter((s) => !now.includes(s));
  return { t: sumUp(now), was, modes, now, left, of: g.length, tip: tipOf(now, usual) };
}

// The one thing that went wrong clearly more often than usual, with the worst
// time it did that can still be watched. Null when nothing stands out.
function tipOf(now, usual) {
  const times = (s, kind) => (s.troubles || []).find((t) => t.kind === kind)?.times || 0;
  let best = null;
  for (const kind of Object.keys(TIPS)) {
    // Some things can only happen in some matches: those are compared then.
    const fits = TIPS[kind].only || (() => true), here = now.filter(fits), before = new Map([...usual].map(([m, l]) => [m, l.filter(fits)]));
    const n = here.reduce((a, s) => a + times(s, kind), 0), hit = here.filter((s) => times(s, kind)).length;
    if (n < OUT_TIMES || hit < OUT_MATCHES || here.some((s) => before.get(statMode(s)).length < FEW)) continue;
    const seen = (more) => here.reduce((a, s) => { const l = before.get(statMode(s)); return a + (l.reduce((b, x) => b + times(x, kind), 0) + more) / l.length; }, 0);
    // The half a time more: never having seen it doesn't make it impossible.
    const p = chanceOf(n, seen(0.5));
    if (p > OUT_CHANCE || (best && best.p <= p)) continue;
    const shown = here.flatMap((s) => (s.troubles || []).filter((t) => t.kind === kind && t.still && !s.footage_deleted).map((t) => ({ s, ...t }))).sort((a, b) => b.worst.score - a.worst.score)[0];
    if (shown) best = { kind, n, p, of: here.length, was: seen(0), shown };
  }
  return best;
}
const TIPS = {
  wiped: { name: "Getting wiped less", what: (n) => plural(n, "team wipe"), do: "When two of you are down, get out and let them come back before you fight again." },
  lost_fight: { name: "Fights that cost two of you", what: (n) => tr("{n} where you and a teammate went down for fewer elims", { n: plural(n, "fight") }), do: "Go in together. When the first one falls, back off or get them up before you go on." },
  late: { only: (s) => won(s) === false, over: "you lost", name: "Staying up in the last minute", what: (n) => tr("{n} in the last minute", { n: plural(n, "death") }), do: "Late in a match, staying alive with your team is worth more than one more elim." },
  same_player: { name: "Players who keep getting you", what: (n) => tr("{n} who got you three times or more in one match", { n: plural(n, "player") }), do: "When a name keeps coming back, take that fight with a teammate or from another side." },
  again: { name: "Going down again right away", what: (n) => tr("Down again soon after coming back {n} times, with no elim in between", { n }), do: "After you come back, wait for your team before you go in again." },
};

// ------------------------------------------------------------- on the page
function recapPart(r, fresh) {
  const tile = (k) => {
    const m = METRICS[k], v = m.of(r.t), was = m.of(r.was), win = k === "win";
    const d = v == null || was == null ? null : win ? Math.round(v * 100) - Math.round(was * 100) : +(+m.show(v) - +m.show(was)).toFixed(2);
    const amt = win ? tr("{n} points", { n: Math.abs(d) }) : String(Math.abs(d));
    const than = d == null ? "" : !d ? esc(tr("Same as usual")) : `<b style="color:${rsInk(d)}">${esc(tr(d > 0 ? "Up" : "Down"))} ${esc(amt)}</b> ${esc(tr("on your usual {v}", { v: m.show(was) }))}`;
    return `<div class="stile"><span>${esc(tr(m.name))}</span><b>${v == null ? "–" : m.show(v)}</b>${than ? `<small>${than}</small>` : ""}</div>`;
  };
  const too = [...new Set(r.left.filter((s) => !s.video && statMode(s)).map(statMode))];
  // Not all of them: that's said first, since the numbers are of these only.
  const head = r.left.length
    ? tr("{now} of the session's {total} matches against your usual", { now: r.now.length, total: r.of })
    : tr("This session against your usual");
  const modeList = listed(r.modes.map(({ m, n }) => `${n} ${tr(m)}`));
  const part = too.length ? " " + tr(too.length > 1 ? "{modes} aren't compared yet: that takes {n} earlier matches." : "{modes} isn't compared yet: that takes {n} earlier matches.", { modes: listed(too.map((m) => tr(m))), n: FEW }) : "";
  return `<section class="recap"><h2 class="sect">${esc(head)}</h2>
    <p class="sub lead">${esc(tr(fresh ? "Your usual is from your last {modes} matches before this session." : "Your usual is from your last {modes} matches before it.", { modes: modeList }))}${esc(part)}</p>
    <div class="stiles">${Object.keys(METRICS).map(tile).join("")}</div>
    ${r.tip ? tipPart(r.tip) : ""}</section>`;
}
function tipPart({ kind, n, of, was, shown }) {
  const t = TIPS[kind], s = shown.s, about = Math.round(was);
  return `<div class="rc-tip"><span class="cc-v">${stillTag(...shown.still)}</span><div class="rc-t">
      <small>${esc(tr("One thing to work on"))}</small><h2>${esc(tr(t.name))}</h2>
      <p>${esc(t.what(n))}, ${esc(tr(t.over ? "over {n} you lost." : "over {n}.", { n: plural(of, "match", "matches") }))} ${esc(about ? tr("Usually it's about {n}.", { n: about }) : tr("Usually it's hardly any."))}</p><p>${esc(tr(t.do))}</p>
      <button class="btn" id="rc-watch">${ico("play")}${esc(tr("Watch the worst one"))}</button>
      <small>${esc(mapLook(s.map, s.id)?.title || tr("Unknown map"))}, ${hhmm(shown.worst.at[0])}</small></div></div>`;
}
function wireRecap(el, r) {
  const b = $("#rc-watch", el); if (!b) return;
  loadStills($(".rc-tip", el));
  b.onclick = () => { const { s, worst } = r.tip.shown; state.pick = { id: s.id, play: worst.from_ms }; location.hash = `#/game/${encodeURIComponent(s.id)}`; };
}
