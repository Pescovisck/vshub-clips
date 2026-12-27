// Does Stats > Patterns stay quiet when there's nothing, and speak when there is?
// Plays made-up seasons through ui/patterns.js: some where nothing matters, some
// where one map or getting wiped does. `node devtest/patterns_check.mjs [seasons]`
// With a second argument, a file of match summaries, it says what those give.
import { readFileSync } from "node:fs";
import vm from "node:vm";

const ui = new URL("../ui/", import.meta.url), src = (f) => readFileSync(new URL(f, ui), "utf8");
const app = src("app.js"), cut = (from, to) => app.slice(app.indexOf(from), app.indexOf(to, app.indexOf(from)));
const ctx = vm.createContext({ console, state: { sessions: [] }, mapLook: (m) => ({ title: m }), fmt: String, esc: String });
vm.runInContext([cut("const BREAK_MS", "const hhmm"), cut("function playSessions", "// \"Tonight\" while"), src("import.js").match(/^const uncounted.*$/m)[0], src("review.js").match(/^const listed.*$/m)[0], src("stats.js"), src("recap.js").replace('"use strict";', ""), src("patterns.js").replace('"use strict";', ""), "this.habitsOf = habitsOf; this.thingsOf = thingsOf; this.ptTitle = ptTitle; this.HABITS = HABITS;"].join("\n"), ctx);

let seed = 7;
const rnd = () => { seed = (seed + 0x6d2b79f5) | 0; let t = Math.imul(seed ^ (seed >>> 15), 1 | seed); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
const pick = (l) => l[Math.floor(rnd() * l.length)], count = (mean) => { let n = 0, p = Math.exp(-mean), u = rnd(), c = p; while (u > c && n < 60) { p *= mean / ++n; c += p; } return n; };
const MAPS = "ABCDEFGHIJ".split(""), ARMS = ["Spear", "AKM", "Sword", "Mine", "FCAR"], MATES = ["Moss", "Juno", "Okapi", "Pike", "Lark"];
function season(n, { map = 0, wipes = 0 } = {}) {
  let at = 0;
  return Array.from({ length: n }, (_, i) => {
    at += i % 6 ? 15 * 60e3 : 24 * 3600e3;
    const mode = rnd() < 0.75 ? "Quick Cash" : "Power Shift", m = pick(MAPS), form = 0.6 + 0.8 * rnd(), mins = 8 + 8 * rnd(), w = count(2.3 * mins / 12);
    const p = Math.min(0.95, Math.max(0.03, (mode === "Quick Cash" ? 0.35 : 0.5) + (m === "A" ? map : 0) - wipes * (w - 2.3)));
    const elims = count(9 * form), arm = pick(ARMS);
    return { id: `${i}`, started_ms: at, ended_ms: at + mins * 60e3, mode, map: m, result: rnd() < p ? "victory" : "out", totals: { elims, deaths: count(6 * mins / 12), assists: count(3), revives: count(2) }, company: { build: rnd() < 0.7 ? "H" : "M", mates: MATES.filter(() => rnd() < 0.3), foes: [], weapons: elims > 1 ? { [arm]: elims } : {} }, troubles: w ? [{ kind: "wiped", times: w }] : [] };
  });
}
const runs = +process.argv[2] || 300;
const say = (name, n, with_, right) => {
  let any = 0, hit = 0, wrong = 0;
  for (let i = 0; i < runs; i++) {
    const l = season(n, with_), found = [...ctx.habitsOf(l).sure.map((f) => f.k), ...ctx.thingsOf(l, l).sure.map((f) => f.n)];
    any += found.length > 0; hit += found.includes(right); wrong += found.some((f) => f !== right);
  }
  console.log(`${name}, ${n} matches: ${right ? `found in ${Math.round(100 * hit / runs)}%, ` : ""}something that isn't there in ${Math.round(100 * wrong / runs)}% of seasons`);
};
if (process.argv[3]) {
  const l = JSON.parse(readFileSync(process.argv[3], "utf8")).filter((s) => !s.video && s.ended_ms != null), t = ctx.thingsOf(l, l), h = ctx.habitsOf(l);
  console.log(l.length, "matches; habits:", h.all.map((f) => `${f.k} ${f.win?.toFixed(1)}/${f.lose?.toFixed(1)} p ${f.p?.toFixed(3)} n ${f.l.length}`).join("; "));
  for (const f of h.sure) console.log("SURE", f.k, f.split.at, f.split.few.won, f.split.few.n, f.split.many.won, f.split.many.n);
  console.log(t.all.length, "comparisons; sure:", t.sure.map(ctx.ptTitle), "closest:", t.near.slice(0, 4).map((f) => `${ctx.ptTitle(f)} ${f.v.toFixed(2)} usually ${f.usual.toFixed(2)} n ${f.g.length} p ${f.p.toFixed(3)}`));
} else {
  for (const n of [40, 70, 200, 500]) say("Nothing matters", n);
  for (const n of [70, 200, 500]) say("Winning 30 points more on one map", n, { map: 0.3 }, "A");
  for (const n of [40, 70, 200]) say("Each wipe costs 10 points", n, { wipes: 0.1 }, "wiped");
}
