"use strict";
// The match card: one picture of a match to share, with the result, your
// numbers, the score and your best weapon. It's drawn here, on a canvas that
// is also its preview. Nothing is made or saved until the player asks, and
// names of other players are only on it when they're added.

const CARD_W = 1600, CARD_H = 900;
// Embark's number behind a name (Ranger#1234) is nobody else's business.
const bareName = (n) => String(n || "").replace(/#\d+$/, "").trim();

// What the card says. `s` is a match's report, `sum` its line in the list of matches.
function cardFacts(s, sum) {
  const t = s.totals, last = s.matches[s.matches.length - 1], place = s.ranked?.placement;
  const result = place ? placeLabel(place) : { victory: "Won", out: s.tournament ? "Out" : "Lost", defeat: "Lost", advance: "Advanced" }[s.result] || null;
  const mode = s.private ? "Private Match" : s.mode === "Ranked" ? "Ranked Cashout" : s.mode;
  // The score, only when every team's was read: a missing one would look like a zero.
  const teams = [...(last?.lobby?.teams || [])].sort((a, b) => b.cash - a.cash || b.own - a.own);
  const known = teams.length > 1 && teams.every((x) => x.cash != null);
  const arms = Object.entries(sum?.company?.weapons || {}), most = Math.max(0, ...arms.map(([, n]) => n)), best = arms.filter(([, n]) => n === most).map(([n]) => n);
  return {
    result, mode, map: s.map, round: result === "Out" ? last?.label : null, day: new Date(s.started_ms).toLocaleDateString(undefined, { day: "numeric", month: "long", year: "numeric" }),
    numbers: [["Elims", fmt(t.elims)], ["Deaths", fmt(t.deaths)], ["Assists", fmt(t.assists)], ["Revives", fmt(t.revives)], ["K/D", kd(t.elims, t.deaths)], ...(s.ranked?.total != null ? [["Rank score", signed(s.ranked.total)]] : [])],
    score: known ? teams.map((x) => ({ name: x.name || teamLabel(last, x.slot), cash: money(x.cash), colour: (BOARD[x.slot] || ["#6B6B6B"])[0], own: x.own })) : [],
    scoreOf: s.matches.length > 1 ? last.label : "Final score",
    // With more than two used as often, none of them is the best one.
    weapon: most && best.length < 3 ? { names: best, elims: `${plural(most, "elim")}${best.length > 1 ? " each" : ""}` } : null,
    you: bareName(s.matches.map((m) => m.lobby?.players?.find((p) => p.is_player)?.name).find(Boolean) || s.player_name),
    mates: [...new Set((sum?.company?.mates || []).map(bareName))].filter(Boolean),
  };
}

// The map's picture: the player's own, or else the one that comes with the
// app. Null when there's none, and the card has the map's colour.
async function cardPicture(s) {
  const own = mapLook(s.map, s.id)?.img, ours = MAP_PICTURE[s.map];
  for (const src of new Set([own, ours].filter(Boolean))) {
    const img = new Image(); img.crossOrigin = "anonymous"; img.src = src; // without it the canvas can't be saved
    try { await img.decode(); return { img, embark: src === ours }; } catch {}
  }
  return null;
}

const TITLE_FONT = '"Gasoek One"', TEXT_FONT = 'Geist, "Segoe UI", sans-serif';
const cardFonts = () => Promise.all([`400 20px ${TITLE_FONT}`, `500 20px Geist`, `700 20px Geist`].map((f) => document.fonts.load(f, "Aą"))).catch(() => {});

function drawCard(cv, f, pic, show) {
  cv.width = CARD_W; cv.height = CARD_H;
  const x = cv.getContext("2d"), css = getComputedStyle(document.documentElement), v = (n) => css.getPropertyValue(n).trim();
  const accent = v("--fin"), ink = v("--on-fin"), P = 64, FOOT = 236;
  const box = (c, l, t, w, h) => { x.fillStyle = c; x.fillRect(l, t, w, h); };
  // Text that gets smaller, and in the end shorter, to fit. Returns its width.
  const text = (str, l, base, { size, weight = 500, font = TEXT_FONT, colour = "#FFFFFF", max = 9999, least = 0.6, align = "left" }) => {
    let px = size; const set = () => (x.font = `${weight} ${px}px ${font}`); set();
    while (px > size * least && x.measureText(str).width > max) { px -= 1; set(); }
    if (x.measureText(str).width > max) { const all = [...str]; while (all.length > 1 && x.measureText(all.join("").trimEnd() + "…").width > max) all.pop(); str = all.join("").trimEnd() + "…"; }
    x.fillStyle = colour; x.textAlign = align; x.fillText(str, l, base);
    return x.measureText(str).width;
  };
  const shade = (x0, y0, x1, y1, stops) => { const g = x.createLinearGradient(x0, y0, x1, y1); stops.forEach(([at, a]) => g.addColorStop(at, `rgba(13,13,13,${a})`)); box(g, 0, 0, CARD_W, CARD_H); };

  if (pic) {
    const { naturalWidth: w, naturalHeight: h } = pic.img, k = Math.max(CARD_W / w, CARD_H / h);
    x.drawImage(pic.img, (CARD_W - w * k) / 2, (CARD_H - h * k) / 2, w * k, h * k);
  } else box(`rgb(${(mapLook(f.map)?.rgb || BLUE).join(",")})`, 0, 0, CARD_W, CARD_H);
  shade(0, 0, CARD_W * 0.8, 0, [[0, 0.82], [0.55, 0.5], [1, 0]]);
  shade(0, CARD_H * 0.35, 0, CARD_H - FOOT, [[0, 0], [1, 0.6]]);

  // The app's name, on the highlight colour.
  const logo = $(".brand svg"), k = 40 / 15;
  x.fillStyle = accent; x.beginPath(); x.moveTo(0, 0); x.lineTo(372, 0); x.lineTo(348, 92); x.lineTo(0, 92); x.fill();
  x.save(); x.translate(P, 26); x.scale(k, k); x.fillStyle = ink; $$("path", logo).forEach((p) => x.fill(new Path2D(p.getAttribute("d")), p.getAttribute("fill-rule") || "nonzero")); x.restore();
  x.save(); x.translate(P + 51 * k + 18, 26); x.transform(1, 0, -0.25, 1, 0, 0); box(ink, 0, 0, 3, 40); x.restore();
  text("Clips", P + 51 * k + 30, 59, { size: 36, weight: 400, font: TITLE_FONT, colour: ink });

  // Result, map, mode and day; the names above them.
  const score = f.score.length > 0, wide = score ? 880 : CARD_W - 2 * P;
  const map = f.map ? mapLook(f.map).title : null, title = f.result || map || f.mode || "Match", under = title === map ? null : map;
  let y = CARD_H - FOOT - 52;
  text([f.mode === title ? null : f.mode, f.round, f.day].filter(Boolean).join(", "), P, y, { size: 32, max: wide }); y -= 50;
  if (under) { text(under, P, y, { size: 52, weight: 700, max: wide }); y -= 72; } else y -= 12;
  text(title, P, y, { size: 150, weight: 400, font: TITLE_FONT, max: wide, least: 0.45 }); y -= 156;
  const mates = show.mates ? f.mates : [], you = show.you ? f.you : "";
  const names = you && mates.length ? `${you} with ${listed(mates)}` : you || (mates.length ? `With ${listed(mates)}` : "");
  if (names) text(names, P, y, { size: 36, weight: 700, max: wide });

  // The score, in the teams' own colours.
  if (score) {
    const W = 500, H = 62, l = CARD_W - P - W, rows = f.score.slice(0, 5); let t = CARD_H - FOOT - 48 - rows.length * (H + 6) + 6;
    box("#0D0D0D", l, t - 50, W, 44); text(f.scoreOf, l + 30, t - 19, { size: 24, weight: 700, max: W - 60 });
    for (const r of rows) {
      box("rgba(13,13,13,.86)", l, t, W, H); box(r.colour, l, t, r.own ? W : 12, H);
      x.font = `700 32px ${TEXT_FONT}`; const cash = x.measureText(r.cash).width;
      text(r.name, l + 30, t + 42, { size: 28, weight: r.own ? 700 : 500, max: W - 30 - 20 - cash - 24, least: 0.75 });
      text(r.cash, l + W - 20, t + 42, { size: 32, weight: 700, align: "right" });
      t += H + 6;
    }
  }

  // Your numbers, and the best weapon beside them.
  const top = CARD_H - FOOT, armW = f.weapon ? 420 : 0, credit = pic?.embark ? "THE FINALS. Map picture by Embark Studios" : "THE FINALS";
  box("#0D0D0D", 0, top, CARD_W, FOOT); box(accent, 0, top, CARD_W, 6);
  // All of them as big, each as wide as it needs, and what's left goes between them.
  const room = CARD_W - P - armW - (f.weapon ? 48 : P), width = (str, px, weight) => { x.font = `${weight} ${px}px ${TEXT_FONT}`; return x.measureText(str).width; };
  const widths = (px) => f.numbers.map(([name, n]) => Math.max(width(n, px, 700), width(name, 26, 500))), sum = (l) => l.reduce((a, b) => a + b, 0);
  let px = 88; while (px > 40 && sum(widths(px)) + 36 * (f.numbers.length - 1) > room) px -= 2;
  const each = widths(px), gap = Math.min(120, (room - sum(each)) / (f.numbers.length - 1)); let l = P;
  f.numbers.forEach(([name, n], i) => {
    text(n, l, top + 112, { size: px, weight: 700 });
    text(name, l, top + 154, { size: 26, colour: "#B8B8B8" });
    l += each[i] + gap;
  });
  text(credit, P, CARD_H - 24, { size: 18, colour: "#8F8F8F" });
  if (f.weapon) {
    const l = CARD_W - armW; box(accent, l, top, armW, FOOT);
    const two = f.weapon.names.length > 1;
    text(two ? "Best weapons" : "Best weapon", l + 36, top + (two ? 50 : 64), { size: 26, weight: 700, colour: ink });
    f.weapon.names.forEach((n, i) => text(n, l + 36, top + (two ? 96 + i * 44 : 128), { size: two ? 40 : 56, weight: 700, colour: ink, max: armW - 72, least: 0.45 }));
    text(f.weapon.elims, l + 36, top + (two ? 188 : 176), { size: 30, colour: ink });
  }
}

const cardAlt = (f) => [f.result, f.map && mapLook(f.map).title, f.mode, ...f.numbers.map(([n, v]) => `${n} ${v}`), f.weapon && `Best weapon ${listed(f.weapon.names)}`].filter(Boolean).join(", ");

async function showCard(s) {
  if ($("#card-dlg")) return;
  const box = document.createElement("dialog"); box.id = "card-dlg"; box.className = "clip-now card-dlg"; box.setAttribute("aria-labelledby", "card-h");
  document.body.appendChild(box);
  box.addEventListener("close", () => box.remove());
  // Weapons and teammates as they are now: some may just have been confirmed.
  const [, pic] = await Promise.all([loadSessions(), cardPicture(s), cardFonts()]);
  const f = cardFacts(s, state.sessions.find((x) => x.id === s.id));
  // Your own name is remembered. Other people's have to be added to each card.
  const show = { you: !viewPrefs.get("card.nameless"), mates: false };
  const tick = (id, on, label) => `<label class="switch"><input type="checkbox" id="${id}" ${on ? "checked" : ""}><span>${label}</span></label>`;
  box.innerHTML = `<canvas id="card-pic" role="img" aria-label="${esc(cardAlt(f))}"></canvas>
    <div class="cn-b"><h2 id="card-h">Match card</h2><p>A picture of this match to share.</p>
      ${f.you ? tick("card-you", show.you, "Your name") : ""}${f.mates.length ? tick("card-mates", false, "Your teammates' names") : ""}
      <div class="row"><button class="btn primary" id="card-copy">${ico("copy")}Copy</button><button class="btn" id="card-save">${ico("save")}Save</button><button class="btn" id="card-close">Close</button></div>
      <p id="card-said" role="status"></p></div>`;
  const cv = $("#card-pic", box), said = $("#card-said", box), paint = () => { drawCard(cv, f, pic, show); said.textContent = ""; };
  for (const k of ["you", "mates"]) { const t = $(`#card-${k}`, box); if (t) t.onchange = () => { show[k] = t.checked; if (k === "you") viewPrefs.set("card.nameless", !t.checked); paint(); }; }
  const png = async () => new Uint8Array(await (await new Promise((ok, no) => cv.toBlob((b) => (b ? ok(b) : no("the picture couldn't be made")), "image/png"))).arrayBuffer());
  const act = (id, go) => { const b = $(id, box); b.onclick = async () => { b.disabled = true; try { await go(); } catch (e) { said.textContent = `That didn't work: ${e?.message || e}`; } b.disabled = false; b.focus(); }; };
  act("#card-copy", async () => { await invoke("copy_card", await png()); said.innerHTML = "<b>Copied.</b> Press Ctrl+V in a chat or a post."; });
  act("#card-save", async () => {
    const d = new Date(s.started_ms), at = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}-${pad(d.getMinutes())}-${pad(d.getSeconds())}`;
    const name = [f.result || "Match", f.map && mapLook(f.map).title, at].filter(Boolean).join(" - ");
    const path = await invoke("save_card", await png(), { headers: { name: encodeURIComponent(name) } });
    said.innerHTML = `<b>Saved.</b> <button class="btn small" id="card-show">${ico("folder-open")}Show in folder</button>`;
    $("#card-show", box).onclick = () => invoke("reveal_file", { path }).catch((e) => toast(esc(e)));
  });
  $("#card-close", box).onclick = () => box.close();
  box.onclick = (e) => { if (e.target === box) box.close(); };
  paint(); box.showModal(); $("#card-copy", box).focus();
}
