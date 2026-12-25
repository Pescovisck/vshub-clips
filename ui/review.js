"use strict";
// What cost you a match, as the app worked it out, beside the video: the
// worst first, each one a click away from watching it.

const TIMES = { 3: "three", 4: "four", 5: "five", 6: "six" };
const timesOf = (n) => `${TIMES[n] || n} times`;
const listed = (names) => (names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`);

function costName(c) {
  switch (c.kind) {
    case "wiped": return "Team wiped";
    case "lost_fight": return "Lost fight";
    case "late": return "Down when it mattered";
    case "same_player": return `Same player, ${timesOf(c.count)}`;
    case "again": return c.count > 2 ? `Down ${timesOf(c.count)} in a row` : "Down back to back";
    default: return "No trade";
  }
}
function costWhy(c) {
  const secs = plural(Math.max(1, Math.round(c.span_ms / 1000)), "second"), who = listed(c.who);
  const got = c.elims ? `for ${plural(c.elims, "elim")}` : "without an elim";
  const why = {
    wiped: () => (c.all ? `${c.count === 2 ? "Both" : `All ${c.count}`} of you went down within ${secs}` : "Your whole team was down at once"),
    lost_fight: () => `You and ${who} went down within ${secs}, ${got}`,
    late: () => `${who || "Someone"} got you in the last minute`,
    same_player: () => `${who} got you ${timesOf(c.count)} this match`,
    again: () => `${c.count} deaths in ${secs}, with no elim in between`,
    alone: () => `${who} got you, and your team got nobody in the next 10 seconds`,
  }[c.kind]();
  return c.late && c.kind !== "late" ? `${why}, in the last minute` : why;
}

// The costs of the round on screen, or of the whole game.
function costsShown({ view, matchIdx }) {
  const all = view.costs || [];
  return matchIdx >= 0 ? all.filter((c) => c.round === matchIdx) : all.slice(0, 6);
}
function drawCosts(r, origin) {
  const el = $("#costs"), s = r.view.session, m = s.matches[r.matchIdx];
  const list = costsShown(r), rounds = r.matchIdx < 0 && s.matches.length > 1;
  const through = m ? ["victory", "advance"].includes(m.end_kind) : won(s);
  const head = through ? "You won, but these could have gone the other way." : "The moments that hurt most. Watch them back.";
  if (!list.length) { el.innerHTML = `<div class="empty">Nothing stood out.</div>`; return; }
  el.innerHTML = `<p>${head}</p>${list.map((c, i) => `<div class="cost">
      <button class="co-go" data-i="${i}"><span><b>${esc(costName(c))}</b><i>${clock(c.at[0] - origin)}</i></span><small>${rounds ? `${esc(s.matches[c.round].label)}. ` : ""}${esc(costWhy(c))}</small></button>
      ${c.kind === "same_player" ? `<div class="co-at">${c.at.map((t) => `<button class="chip" data-t="${t}">${clock(t - origin)}</button>`).join("")}</div>` : ""}</div>`).join("")}`;
  const on = (b) => $$(".cost", el).forEach((x) => x.classList.toggle("on", x.contains(b)));
  $$(".co-go", el).forEach((b) => (b.onclick = () => { on(b); footage.seek(list[+b.dataset.i].from_ms, true); }));
  $$("[data-t]", el).forEach((b) => (b.onclick = () => { on(b); footage.seek(Number(b.dataset.t) - LEAD(), true); }));
}
