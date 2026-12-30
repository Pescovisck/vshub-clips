// The Rank page: your rank now, and your rank score over time.

async function renderRanked() {
  const slow = setTimeout(() => setPage(`<div class="page stack"><div class="empty">${esc(tr("Loading…"))}</div></div>`), 400);
  await loadRanked();
  clearTimeout(slow);
  if (!location.hash.startsWith("#/stats/rank") && !location.hash.startsWith("#/ranked")) return;
  const rs = currentRs();
  if (rs == null) {
    setPage(`<div class="page wide">${statCuts("rank")}<h1>${esc(tr("Your rank"))}</h1><div class="empty">${esc(tr("No ranked matches yet. Your rank shows here after the first one."))}</div></div>`);
    return;
  }
  let top = null;
  const draw = () => {
    const app = $("#app"), first = !$(".ranked-page");
    const pageCap = first && app.firstElementChild ? Motion.capture(app) : null;
    const inPeriod = (ms) => !statPick.days || ms >= Date.now() - statPick.days * DAY_MS;
    const hist = state.ranked.filter((e) => inPeriod(e.started_ms)), all = rankPoints(), pts = all.filter((p) => inPeriod(p.at));
    if (first) teardownReport();
    app.innerHTML = `<div class="page wide stack ranked-page">${statCuts("rank")}
      <h1>${esc(tr("Your rank"))}</h1>
      <div class="panel rank-hero">${rankWidget(currentRs(), { top, size: "big" })}</div>
      <div>${periodPick()}</div>
      ${rankTiles(hist, pts, all)}
      <div class="panel"><div class="row rchart-head"><h2>${esc(tr("Rank score"))}</h2><span class="spacer"></span>
        <div class="seg small" id="rs-scale" role="radiogroup" aria-label="${esc(tr("Graph scale"))}">${[["fit", "Fit"], ["full", "Full ladder"]].map(([k, l]) => `<button type="button" data-k="${k}" role="radio" aria-checked="${(k === "full") === viewPrefs.get("rsFull")}" class="${(k === "full") === viewPrefs.get("rsFull") ? "active" : ""}">${esc(tr(l))}</button>`).join("")}</div></div>
        <div class="rchart" id="rchart"></div>${pts.some((p) => !p.e) ? `<p class="note">${esc(tr("Squares are scores from the public leaderboard, with no recorded match behind them."))}</p>` : ""}</div>
      ${hist.length ? `<div class="panel"><h2>${esc(tr("Ranked matches"))}</h2>
        <table class="stats rtable"><thead><tr><th>${esc(tr("When"))}</th><th>${esc(tr("Map"))}</th><th>${esc(tr("Placement"))}</th><th>${esc(tr("Change"))}</th><th>${esc(tr("Rank score"))}</th></tr></thead><tbody>
        ${[...hist].reverse().map((e) => { const w = when(e.started_ms); const a = rsAfter(e); const cls = (e.total ?? 0) >= 0 ? "up" : "down";
          return `<tr class="${e.has_report ? "link" : ""}" data-id="${esc(e.id)}"><td>${w.day}, ${w.time}</td><td>${esc(e.map || tr("Unknown map"))}</td><td>${e.placement ? `<span class="badge place ${e.placement === 1 ? "first" : ""}">${placeShort(e.placement)}</span>` : "—"}</td>
            <td>${e.total != null ? `<span class="rs ${cls}" title="${e.base != null ? esc(tr("Base {v}", { v: signed(e.base) })) : ""}${e.perf_bonus != null ? ` · ${esc(tr("Performance {v}", { v: signed(e.perf_bonus) }))}` : ""}">${signed(e.total)}</span>` : "—"}</td>
            <td>${a != null ? `${fmt(a)} <span class="note">${esc(rankNameAt(a, top))}</span>` : "—"}</td></tr>`; }).join("")}
        </tbody></table></div>` : ""}</div>`;
    if (first) { document.querySelector("main").scrollTop = 0; if (pageCap) Motion.crossfade(pageCap, { opaque: true }); else Motion.enter(app.firstElementChild); }
    wirePeriod(draw);
    $$(".rtable tr.link").forEach((tr) => (tr.onclick = () => (location.hash = "#/game/" + encodeURIComponent(tr.dataset.id))));
    drawRankChart($("#rchart"), pts, top);
    $$("#rs-scale button").forEach((b) => (b.onclick = () => {
      viewPrefs.set("rsFull", b.dataset.k === "full");
      $$("#rs-scale button").forEach((x) => { x.classList.toggle("active", x === b); x.setAttribute("aria-checked", String(x === b)); });
      { const cap = Motion.capture("#rchart"); drawRankChart($("#rchart"), pts, top); Motion.crossfade(cap); }
    }));
  };
  draw();
  // The leaderboard can also bring a score of yours to the graph.
  if (rs >= 19 * DIV) { top = await top500(rs); if (top && $(".ranked-page")) draw(); }
}

// What the period did: from the score you came in with to the last one.
function rankTiles(hist, pts, all) {
  if (!pts.length) return "";
  const first = pts[0], i = all.indexOf(first);
  const from = first.e?.rs_before ?? (i > 0 ? all[i - 1].v : first.v), to = pts.at(-1).v;
  const high = pts.reduce((a, p) => (p.v > a.v ? p : a)), changes = hist.map((e) => e.total).filter((v) => v != null);
  const placed = hist.filter((e) => e.placement), wins = placed.filter((e) => e.placement === 1).length;
  const tile = (name, value, note) => `<div class="stile"><span>${esc(tr(name))}</span><b>${value}</b><small>${esc(note)}</small></div>`;
  return `<div class="stiles">
    ${tile("Change", signed(to - from), tr("{from} to {to} RS", { from: fmt(from), to: fmt(to) }))}
    ${tile("Highest", fmt(high.v), `${rankNameAt(high.v)}, ${when(high.at).day}`)}
    ${changes.length ? tile("Average a match", signed(Math.round(changes.reduce((a, v) => a + v, 0) / changes.length)), tr("Over {n}", { n: plural(changes.length, "match", "matches") })) : ""}
    ${placed.length ? tile("First places", fmt(wins), tr("Of {n}", { n: plural(placed.length, "ranked match", "ranked matches") })) : ""}</div>`;
}

// RS over ranked games: one series, so no legend. Left axis: rank score on
// round steps; right edge: division boundaries. "Fit" zooms to the games,
// "Full" shows the whole ladder from 0. Solid line where one game led
// straight into the next; dotted where RS changed between recorded games;
// hollow points where the RS after a game was worked out, not read; squares
// where a score comes from the public leaderboard and no recorded game.
function drawRankChart(el, pts, top = null) {
  if (!el) return;
  if (pts.length < 2) { el.innerHTML = `<div class="empty" style="border:0">${esc(tr(pts.length ? "One ranked match so far in this period. The graph needs two." : "No ranked matches in this period."))}</div>`; return; }
  const full = viewPrefs.get("rsFull");
  const W = Math.max(480, el.clientWidth), H = 300, L = 58, R = 84, T = 14, B = 30;
  const vs = pts.map((p) => p.v);
  const dataLo = Math.min(...vs), dataHi = Math.max(...vs);
  // Round steps for the left axis, about five of them.
  const niceStep = (span) => [100, 250, 500, 1000, 2500, 5000, 10000].find((s) => span / s <= 6) || 10000;
  let lo, hi, step;
  if (full) {
    lo = 0; hi = Math.max(20 * DIV, Math.ceil(dataHi / DIV) * DIV); step = 5000;
  } else {
    const pad = Math.max(150, (dataHi - dataLo) * 0.12);
    step = niceStep(dataHi - dataLo + 2 * pad);
    lo = Math.max(0, Math.floor((dataLo - pad) / step) * step);
    hi = Math.ceil((dataHi + pad) / step) * step;
  }
  const x = (i) => L + (i * (W - L - R)) / (pts.length - 1);
  const y = (v) => T + (1 - (v - lo) / (hi - lo)) * (H - T - B);
  const px = (n) => n.toFixed(1);

  // Tier bands (Bronze, Silver, ...) as faint alternating backgrounds.
  let bands = "";
  for (let t = 0; t < 5; t++) {
    const a = t * 4 * DIV, b = (t + 1) * 4 * DIV;
    if (b <= lo || a >= hi || t % 2 === 0) continue;
    bands += `<rect x="${L}" width="${W - L - R}" y="${px(y(Math.min(b, hi)))}" height="${px(y(Math.max(a, lo)) - y(Math.min(b, hi)))}" class="band"/>`;
  }
  // Left axis: round rank-score steps.
  let axis = "";
  for (let v = lo; v <= hi + 1; v += step) {
    axis += `<line x1="${L}" x2="${W - R}" y1="${px(y(v))}" y2="${px(y(v))}" class="g"/><text x="${L - 8}" y="${px(y(v) + 4)}" class="gl" text-anchor="end">${fmt(v)}</text>`;
  }
  // Right edge: division boundaries, labelled where there's room.
  let divs = "";
  const room = (H - T - B) / ((hi - lo) / DIV);
  // Diamond 1 has no upper division: above it only the live Ruby cutoff.
  for (let d = Math.ceil(lo / DIV) * DIV; d < hi && d <= 19 * DIV; d += DIV) {
    const r = rankAt(d), tierStart = r.div === 4;
    if (!tierStart && room < 14) continue;
    divs += `<line x1="${W - R}" x2="${W - R + 6}" y1="${px(y(d))}" y2="${px(y(d))}" class="tick"/><line x1="${L}" x2="${W - R}" y1="${px(y(d))}" y2="${px(y(d))}" class="${tierStart ? "dv major" : "dv"}"/><text x="${W - R + 10}" y="${px(y(d) + 4)}" class="gl dl">${esc(r.name)}</text>`;
  }
  if (top?.cutoff != null && top.cutoff > lo && top.cutoff < hi) {
    const c = top.cutoff;
    divs += `<line x1="${W - R}" x2="${W - R + 6}" y1="${px(y(c))}" y2="${px(y(c))}" class="tick"/><line x1="${L}" x2="${W - R}" y1="${px(y(c))}" y2="${px(y(c))}" class="dv major"/><text x="${W - R + 10}" y="${px(y(c) + 4)}" class="gl dl"><title>${esc(tr("Top 500 cutoff, {n} RS", { n: fmt(c) }))}</title>Ruby</text>`;
  }
  // The line: one segment per pair of games.
  const before = (p) => p.e?.rs_before;
  let segs = "";
  for (let i = 1; i < pts.length; i++) {
    const a = pts[i - 1], b = pts[i];
    const joined = b.e && (before(b) == null || Math.abs(before(b) - a.v) <= 1);
    const cls = b.v >= a.v ? "up" : "down";
    segs += `<line x1="${px(x(i - 1))}" y1="${px(y(a.v))}" x2="${px(x(i))}" y2="${px(y(b.v))}" class="ln ${cls} ${joined ? "" : "gap"}"/>`;
  }
  // Filled area under the line (fades out, so a zoomed axis doesn't read as magnitude).
  const area = `M${px(x(0))},${px(y(pts[0].v))}` + pts.slice(1).map((p, i) => `L${px(x(i + 1))},${px(y(p.v))}`).join("") + `L${px(x(pts.length - 1))},${px(H - B)}L${px(x(0))},${px(H - B)}Z`;
  // Where you are now.
  const now = pts[pts.length - 1].v;
  const nowLine = `<line x1="${L}" x2="${W - R}" y1="${px(y(now))}" y2="${px(y(now))}" class="now"/>`;
  const dots = pts.map((p, i) => {
    if (!p.e) return `<rect x="${px(x(i) - 4)}" y="${px(y(p.v) - 4)}" width="8" height="8" class="pt"/>`;
    const gain = (p.e.total ?? 0) >= 0;
    const read = p.e.rs_after != null;
    return `<circle cx="${px(x(i))}" cy="${px(y(p.v))}" r="4" class="pt ${gain ? "up" : "down"} ${read ? "" : "est"}"/>`;
  }).join("");
  // Bottom axis: dates, first, last and a few between.
  const every = Math.max(1, Math.ceil(pts.length / 6));
  let xl = `<line x1="${L}" x2="${W - R}" y1="${H - B}" y2="${H - B}" class="axis"/>`;
  let lastLbl = "";
  const year = yearsApart(pts.map((p) => p.at));
  pts.forEach((p, i) => {
    if (i % every === 0 || i === pts.length - 1) {
      const lbl = shortDay(p.at, year);
      xl += `<line x1="${px(x(i))}" x2="${px(x(i))}" y1="${H - B}" y2="${H - B + 4}" class="tick"/>`;
      if (lbl !== lastLbl && (i === pts.length - 1 || !i || x(pts.length - 1) - x(i) > (year ? 100 : 70))) xl += `<text x="${px(x(i))}" y="${H - 9}" class="gl" text-anchor="${i === pts.length - 1 ? "end" : i === 0 ? "start" : "middle"}">${lbl}</text>`;
      lastLbl = lbl;
    }
  });
  el.innerHTML = `<svg viewBox="0 0 ${W} ${H}" width="100%" height="${H}" class="rsvg" role="img" aria-label="${esc(tr("Rank score after each ranked game"))}">
    <defs><linearGradient id="rsfill" x1="0" x2="0" y1="0" y2="1"><stop offset="0" stop-color="var(--rs-gain)" stop-opacity="${full ? 0.22 : 0.16}"/><stop offset="1" stop-color="var(--rs-gain)" stop-opacity="0"/></linearGradient></defs>
    ${bands}${axis}${divs}<path d="${area}" fill="url(#rsfill)"/>${nowLine}${segs}${dots}${xl}
    <line class="xh" y1="${T}" y2="${H - B}" x1="0" x2="0" visibility="hidden"/><circle class="hp" r="6" visibility="hidden"/></svg><div class="rtip" hidden></div>`;
  const svg = el.querySelector("svg"), tip = el.querySelector(".rtip"), xh = svg.querySelector(".xh"), hp = svg.querySelector(".hp");
  let at = null;
  svg.onmousemove = (ev) => {
    const bx = svg.getBoundingClientRect(); const mx = ((ev.clientX - bx.left) / bx.width) * W;
    let best = 0; pts.forEach((p, i) => { if (Math.abs(x(i) - mx) < Math.abs(x(best) - mx)) best = i; });
    const p = (at = pts[best]), cx = x(best), cy = y(p.v);
    xh.setAttribute("x1", cx); xh.setAttribute("x2", cx); xh.setAttribute("visibility", "visible");
    hp.setAttribute("cx", cx); hp.setAttribute("cy", cy); hp.setAttribute("visibility", "visible");
    const w = when(p.at);
    const prev = best > 0 ? pts[best - 1].v : null, from = p.e ? before(p) : p.v;
    const between = prev != null && from != null && Math.abs(from - prev) > 1 ? `<br><span class="note">${signed(from - prev)} ${esc(tr(p.e ? "between games" : "since the last point"))}</span>` : "";
    const how = !p.e ? esc(tr("On the public leaderboard")) : `${esc(p.e.map || tr("Unknown map"))}${p.e.placement ? ` · ${placeShort(p.e.placement)}` : ""}${p.e.total != null ? ` · <span class="rs ${p.e.total >= 0 ? "up" : "down"}">${signed(p.e.total)}</span>` : ""}`;
    tip.innerHTML = `<b>${fmt(p.v)} RS</b> <span class="note">${esc(rankNameAt(p.v, top))}${p.e && p.e.rs_after == null ? ` · ${esc(tr("worked out"))}` : ""}</span><br>${w.day}, ${w.time}<br>${how}${p.place ? `<br><span class="note">${esc(tr("#{n} on the leaderboard", { n: fmt(p.place) }))}</span>` : ""}${between}`;
    tip.hidden = false;
    const left = (cx / W) * bx.width;
    tip.style.left = Math.min(bx.width - tip.offsetWidth - 4, Math.max(4, left + 12)) + "px";
    tip.style.top = Math.max(4, (cy / H) * bx.height - tip.offsetHeight - 10) + "px";
  };
  svg.onmouseleave = () => { tip.hidden = true; xh.setAttribute("visibility", "hidden"); hp.setAttribute("visibility", "hidden"); };
  svg.onclick = () => { const e = !tip.hidden && at?.e; if (e?.has_report) location.hash = "#/game/" + encodeURIComponent(e.id); };
  clearTimeout(drawRankChart._t);
  window.onresize = () => { clearTimeout(drawRankChart._t); drawRankChart._t = setTimeout(() => { if (document.body.contains(el)) drawRankChart(el, pts, top); }, 150); };
}
