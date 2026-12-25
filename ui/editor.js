"use strict";
// The clip editor: shapes a clip into a vertical or wide video, with parts of
// the game's own display cut out and placed by hand, a title, a banner and
// your own images. What the canvas shows is what `render_clip` saves: both
// come from the same list of pieces.

// ------------------------------------------------------------- the game's display
// THE FINALS on a 16:9 screen, as fractions of it. `pin` is the side a part
// sticks to on wider screens.
const HUD_PARTS = {
  score: { name: "Scores", crop: [0.022, 0.036, 0.135, 0.145], pin: 0 },
  bar: { name: "Objectives", crop: [0.383, 0.05, 0.235, 0.04], pin: 0.5 },
  feed: { name: "Kill feed", crop: [0.715, 0.014, 0.265, 0.156], pin: 1 },
  hp: { name: "Health", crop: [0.03, 0.852, 0.212, 0.108], pin: 0 },
  team: { name: "Team", crop: [0.032, 0.684, 0.208, 0.16], pin: 0 },
  gear: { name: "Loadout", crop: [0.783, 0.792, 0.187, 0.168], pin: 1 },
  timer: { name: "Clock", crop: [0.48, 0.043, 0.04, 0.034], pin: 0.5 },
};
// How a mode lays its display out: "sides" is one team against another, with
// a bar at the top in place of scores and clock; "four" has four teams' scores.
function hudOf(mode) {
  if (["Point Break", "Power Shift", "Team Deathmatch", "Terminal Attack", "Head 2 Head"].includes(mode)) return "sides";
  return ["Ranked", "Cashout", "Cashout (Bots)", "World Tour"].includes(mode) ? "four" : "three";
}
const hudHas = (hud, id) => (hud === "sides" ? id !== "score" && id !== "timer" : id !== "bar");
function hudCrop(id, aspect, hud) {
  const part = HUD_PARTS[id], pin = part.pin;
  const [x, y, w, h] = id === "score" && hud === "four" ? [0.022, 0.036, 0.135, 0.222] : id === "team" && hud === "sides" ? [0.032, 0.705, 0.145, 0.139] : part.crop, k = Math.min(1, 16 / 9 / aspect);
  return { x: pin + (x - pin) * k, y, w: w * k, h };
}

// ------------------------------------------------------------- shapes and layouts
const ED_SHAPES = { tall: { name: "Vertical 9:16", w: 1080, h: 1920 }, wide: { name: "Wide 16:9", w: 1920, h: 1080 }, square: { name: "Square 1:1", w: 1080, h: 1080 }, post: { name: "Portrait 4:5", w: 1080, h: 1350 } };
const ED_SIDES = [256, 3840], ED_MOST = 3840 * 2160; // what a side can measure and the whole can hold, in pixels: more, and graphics cards refuse it
// What each layout does with the game and the cut-outs. "own" is what the
// player made of one of them.
const ED_LAYOUTS = {
  mid: { name: "Tight grid" }, fill: { name: "Fill the screen" }, whole: { name: "Wider view" }, side: { name: "Cut-outs at the side" }, own: { name: "Your own" },
};
const ED_COLOURS = ["#3822FF", "#22FF98", "#FFE600", "#FF5722", "#FFFFFF"], ED_DARK = "#0D0D0D";
const ED_MIN = 0.03;
const ED_TOP = ["score", "bar", "timer", "feed"]; // the rest go under the game

const hexNums = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
// White or black, whichever reads on the colour.
function inkOn(hex) {
  const [r, g, b] = hexNums(hex);
  return 0.299 * r + 0.587 * g + 0.114 * b > 140 ? "#0D0D0D" : "#FFFFFF";
}

// ------------------------------------------------------------- the edit itself
// What the editor remembers: how the last clip looked, the layouts the player
// saved and which of them new clips start with. Images are kept inside, as
// copies, so moving or deleting the file changes nothing. That's more than
// localStorage holds, so it's in a small database.
const edStore = { look: null, layouts: [], first: null };
let edBase = null;
const edOpened = new Promise((ok) => {
  let q; try { q = indexedDB.open("vshub-clips", 1); } catch { return ok(); }
  q.onupgradeneeded = () => q.result.createObjectStore("editor");
  q.onerror = () => ok();
  q.onsuccess = () => {
    edBase = q.result;
    const all = edBase.transaction("editor").objectStore("editor"), keys = Object.keys(edStore), got = keys.map((k) => all.get(k));
    all.transaction.oncomplete = () => { keys.forEach((k, i) => { if (got[i].result != null) edStore[k] = got[i].result; }); ok(); };
    all.transaction.onerror = all.transaction.onabort = () => ok();
  };
});
// Resolves to whether it was kept.
function edKeep(k, value) {
  edStore[k] = structuredClone(value);
  return new Promise((ok) => {
    if (!edBase) return ok(false);
    try { const t = edBase.transaction("editor", "readwrite"); t.objectStore("editor").put(edStore[k], k); t.oncomplete = () => ok(true); t.onerror = t.onabort = () => ok(false); } catch { ok(false); }
  });
}
const edSaved = (name) => edStore.layouts.find((x) => x.name === name);

// A new clip starts with the layout the player chose for that, or else like
// the last one. The title is always its own.
function newLook(name = edStore.first) {
  const look = { shape: "tall", size: [1080, 1920], layouts: {}, own: {}, pan: 50, colour: ED_COLOURS[0], showTitle: true, banner: false, bannerText: "",
    off: { tall: ["score", "team", "timer"], wide: Object.keys(HUD_PARTS) }, crops: {}, extra: [], images: [], back: { colour: ED_DARK, image: null }, name: "" };
  const kept = (name && edSaved(name)?.look) || edStore.look;
  if (kept) return Object.assign(look, structuredClone(kept));
  // From before layers: everything but where the pieces were.
  try { const old = JSON.parse(localStorage.getItem("vs.editor") || "{}"); for (const k of ["pan", "colour", "showTitle", "banner", "bannerText", "crops", "extra", "images"]) if (old[k] != null) look[k] = old[k]; } catch {}
  return look;
}
let edKeeping = 0;
function keepLook(ed) { clearTimeout(edKeeping); edKeeping = setTimeout(() => edKeep("look", ed.look), 250); }
const edSize = (look) => (look.shape === "custom" ? look.size : [ED_SHAPES[look.shape].w, ED_SHAPES[look.shape].h]);
const edSide = (look) => { const [w, h] = edSize(look); return w / h < 1.2 ? "tall" : "wide"; };
const edKey = (look) => edSize(look).join("x");
const edLayouts = (look) => (edSide(look) === "tall" ? ["mid", "fill", "whole"] : ["fill", "side"]).concat(look.own[edKey(look)] ? ["own"] : []);
function edLayout(look) { const l = look.layouts[edKey(look)], all = edLayouts(look); return all.includes(l) ? l : all[0]; }

// Opens the editor on part of a match, or on a saved clip.
// src: { id | path, title, mode, chunks, in, out, back }
function openEditor(src) {
  state.edit = { ...src, look: newLook(), sel: null, cutting: null };
  location.hash = "#/edit";
}

// The part of the footage that fills a box of this shape (width by height, in
// pixels) without stretching: more of what's around it, less only at the edges
// of the screen.
function fitCrop(c, box, aspect) {
  let { x, y, w, h } = c;
  const now = (w * aspect) / h;
  if (now < box) { const n = (h * box) / aspect; x -= (n - w) / 2; w = n; if (w > 1) { const k = 1 / w; y += (h * (1 - k)) / 2; h *= k; w = 1; } }
  else { const n = (w * aspect) / box; y -= (n - h) / 2; h = n; if (h > 1) { const k = 1 / h; x += (w * (1 - k)) / 2; w *= k; h = 1; } }
  return { x: Math.max(0, Math.min(1 - w, x)), y: Math.max(0, Math.min(1 - h, y)), w, h };
}

// Splits two lists of pieces (over and under the game) into rows that are as
// wide as the video, to come as near as possible to a height in all.
function packRows(lists, width, gap, target, tallest) {
  const splits = (list) => {
    if (!list.length) return [[]];
    if (list.length > 8) return [list.reduce((r, p, i) => (i % 3 ? r[r.length - 1].push(p) : r.push([p]), r), [])];
    return [...Array(1 << (list.length - 1)).keys()].map((m) => list.reduce((r, p, i) => (i && !(m & (1 << (i - 1))) ? r[r.length - 1].push(p) : r.push([p]), r), []));
  };
  const rowOf = (row) => ({ row, h: (width - gap * (row.length - 1)) / row.reduce((n, p) => n + p.ar, 0) });
  let best = null;
  for (const a of splits(lists[0])) for (const b of splits(lists[1])) {
    const rows = [a.map(rowOf), b.map(rowOf)], hs = rows.flat().map((r) => r.h), sum = hs.reduce((n, h) => n + h, 0), mean = sum / hs.length;
    if (!hs.length) return { rows: [[], []], sum: 0 };
    const cost = Math.abs(Math.log(sum / target)) + 0.2 * hs.reduce((n, h) => n + Math.abs(Math.log(h / mean)), 0) + 2 * hs.reduce((n, h) => n + Math.max(0, Math.log(h / tallest)), 0)
      // A row that shares its width has to stay big enough to read.
      + 3 * rows.flat().reduce((n, r) => n + (r.row.length > 1 ? Math.max(0, Math.log(tallest / 2 / r.h)) : 0), 0);
    if (!best || cost < best.cost) best = { rows, sum, cost };
  }
  return best;
}

// Where everything goes in one of the ready layouts, in pixels.
function edPlaces(lay, W, H, items, look, aspect) {
  const at = {}, set = (id, x, y, w, h) => (at[id] = { x: x / W, y: y / H, w: w / W, h: h / H });
  const tall = edSide(look) === "tall", unit = Math.min(W, H) / 1080, framed = look.back.image && lay !== "fill";
  const gap = Math.round((framed ? 20 : 6) * unit), edge = framed ? gap : 0, band = Math.round((tall ? 0.125 * W : 0.09 * H));
  const has = (id) => items.some((i) => i.id === id), cuts = items.filter((i) => i.kind === "cut");
  let top = edge, bottom = H - edge;
  if (has("banner")) { set("banner", 0, H - band, W, band); bottom = H - band - gap; }
  const label = lay === "fill"; // the title floats over the game instead of having a row
  if (has("title")) {
    if (label) { const w = tall ? 0.62 * W : 0.33 * W, h = w * 0.2; set("title", (W - w) / 2, tall ? 0.024 * H : bottom - h - 0.05 * H, w, h); if (tall) top = 0.024 * H + h + 12 * unit; }
    else { set("title", 0, 0, W, band); top = band + gap; }
  }
  const lists = [cuts.filter((c) => ED_TOP.includes(c.id)), cuts.filter((c) => !ED_TOP.includes(c.id))];
  const lay1 = (rows, x0, y0, width, f, cap) => {
    let y = y0;
    for (const { row, h } of rows) {
      const hh = Math.min(cap || Infinity, h * f), k = cap && h * f > cap ? hh / h : 1;
      let x = x0;
      for (const p of row) { const w = p.ar * h * k; set(p.id, x, y, w, hh); x += w + gap; }
      y += hh + gap;
    }
    return y;
  };
  let game;
  if (lay === "side") {
    // The cut-outs get what's left of a very wide video once the whole view fits.
    const col = cuts.length ? Math.round(Math.max(W * 0.27, Math.min(W * 0.4, W - 2 * edge - gap - (bottom - top) * aspect))) : 0, gw = W - 2 * edge - (col ? col + gap : 0), hh = (bottom - top - gap * (cuts.length - 1)) , sum = cuts.reduce((n, c) => n + 1 / c.ar, 0);
    game = [edge, top, gw, bottom - top];
    let y = top;
    for (const c of [...lists[0], ...lists[1]]) { const h = (hh / c.ar) / sum; set(c.id, edge + gw + gap, y, col, h); y += h + gap; }
  } else if (lay === "fill") {
    const m = Math.round(14 * unit), width = W - 2 * m, room = H * 0.2, cap = H * 0.16;
    const p = packRows(lists, width, gap, room, cap), used = p.rows[1].reduce((n, r) => n + Math.min(cap, r.h) + gap, 0);
    game = [0, 0, W, H];
    // In a wide video the title is low, so it goes over the cut-outs there.
    if (!tall && at.title && p.rows[1].length) at.title.y = (bottom - used - 2 * m) / H - at.title.h;
    lay1(p.rows[0], m, Math.max(top, m), width, 1, cap);
    lay1(p.rows[1], m, bottom - used + gap - (has("banner") ? 0 : m), width, 1, cap);
  } else {
    const width = W - 2 * edge, room = bottom - top, full = width / aspect;
    const n = (rows) => rows[0].length + rows[1].length;
    const want = lay === "whole" ? Math.max(room - full, room * 0.2) : room * 0.31;
    const p = packRows(lists, width, gap, want, H * 0.12), gaps = gap * n(p.rows);
    let f = 1;
    if (lay === "whole" && p.sum) f = Math.min(1.45, Math.max(0.6, (room - full - gaps) / p.sum), (room * 0.6 - gaps) / p.sum);
    else if (p.sum + gaps > room * 0.5) f = (room * 0.5 - gaps) / p.sum;
    // What the rows leave is the game's, so nothing stays empty. "Wider view"
    // stops at a point when there's a background to see, or nothing but the game.
    let gh = room - p.sum * f - gaps, spare = 0;
    if (lay === "whole" && gh > full * 1.3 && (framed || !p.sum)) { spare = gh - full * (p.sum ? 1.3 : 1); gh -= spare; }
    const y = lay1(p.rows[0], edge, top + spare / 2, width, f);
    game = [edge, y, width, gh];
    lay1(p.rows[1], edge, y + gh + gap, width, f);
  }
  set("game", ...game);
  // Images start as a logo in the corner of the game.
  items.filter((i) => i.kind === "image").forEach((i, n) => { const w = Math.min(0.17 * W, 0.16 * H) * Math.min(1, Math.sqrt(i.ar)), m = 20 * unit; set(i.id, game[0] + game[2] - w - m - n * (w + m), Math.max(game[1], lay === "fill" ? lists[0].reduce((y, c) => Math.max(y, (at[c.id].y + at[c.id].h) * H), top) : 0) + m, w, w / i.ar); });
  return at;
}

// The video as numbers: size, and every layer from back to front. x and w are
// fractions of the width, y and h of the height.
function edFrame(ed, vw, vh) {
  const { look } = ed, [W, H] = edSize(look), aspect = vw / vh, lay = edLayout(look), off = look.off[edSide(look)], hud = hudOf(ed.mode);
  const shows = (id) => !off.includes(id), items = [{ id: "game", name: "The game", kind: "cut0", base: { x: 0, y: 0, w: 1, h: 1 } }];
  const cut = (id, name, base) => items.push({ id, name, kind: "cut", base, ar: (base.w * vw) / (base.h * vh) });
  // A video that was made vertical already has no display to cut out.
  if (aspect > 1.2) for (const id in HUD_PARTS) if (hudHas(hud, id) && shows(id)) cut(id, HUD_PARTS[id].name, look.crops[`${hud}.${id}`] || hudCrop(id, aspect, hud));
  for (const e of look.extra) if (shows(e.id)) cut(e.id, e.name, e.crop);
  for (const m of look.images) if (shows(m.id)) items.push({ id: m.id, name: m.name, kind: "image", src: m.src, ar: m.w / m.h });
  if (look.showTitle && ed.title.trim()) items.push({ id: "title", name: "Title", kind: "title" });
  if (look.banner) items.push({ id: "banner", name: "Banner", kind: "banner" });
  if (!shows("game")) items.shift();
  let pieces;
  if (lay === "own") {
    const own = look.own[edKey(look)], twin = { score: "bar", bar: "score" };
    const spot = (i) => { const n = own.findIndex((o) => o.id === i.id); return n >= 0 || !twin[i.id] ? n : own.findIndex((o) => o.id === twin[i.id]); };
    pieces = items.map((i) => {
      const n = spot(i), o = own[n], w = i.kind === "image" ? 0.2 : i.kind === "banner" || i.kind === "game" ? 1 : 0.5, tall = i.ar ? 1 / i.ar : i.kind === "title" ? 0.2 : 0.125;
      const p = o || { x: (1 - w) / 2, y: 0.4, w, h: i.id === "game" ? 1 : (w * W * tall) / H };
      return { ...i, x: p.x, y: p.y, w: p.w, h: i.kind === "image" ? (p.w * W) / i.ar / H : p.h, n: n < 0 ? 1e3 : n };
    }).sort((a, b) => a.n - b.n);
  } else {
    const at = edPlaces(lay, W, H, items, look, aspect);
    pieces = items.map((i) => ({ ...i, ...at[i.id] }));
  }
  for (const p of pieces) if (p.base) {
    const box = (p.w * W) / (p.h * H);
    p.crop = fitCrop(p.base, box, aspect);
    if (p.id === "game") { p.crop.x = (1 - p.crop.w) * (look.pan / 100); p.kind = "cut"; }
  }
  const game = pieces.find((p) => p.id === "game");
  return { W, H, lay, pieces, canPan: !!game && game.crop.w < 0.995 };
}

const VSHUB_MARK = () => $(".brand svg path") && $$(".brand svg path").map((p) => new Path2D(p.getAttribute("d")));

// Draws a title or a banner w by h pixels big at the canvas's origin. A title
// is slanted, unless it goes from side to side.
function edDrawText(g, kind, ed, w, h, across) {
  const { colour } = ed.look, ink = inkOn(colour), text = kind === "title" ? ed.title.trim() : ed.look.bannerText.trim();
  const slant = kind === "title" && !across ? h * 0.14 : 0;
  g.fillStyle = colour;
  g.beginPath(); g.moveTo(slant, 0); g.lineTo(w, 0); g.lineTo(w - slant, h); g.lineTo(0, h); g.fill();
  const mark = kind === "banner" ? VSHUB_MARK() : null, markH = h * 0.36, markW = (markH * 51) / 15, side = kind === "banner" ? h * 0.35 : h * 0.3;
  const room = w - 2 * side - (mark ? markW + side : 0);
  let size = h * (kind === "title" ? 0.62 : 0.44);
  g.fillStyle = ink; g.textBaseline = "alphabetic";
  g.font = `400 ${size}px "Gasoek One", "Malgun Gothic", sans-serif`;
  const wide = g.measureText(text).width;
  if (wide > room) { size *= room / wide; g.font = `400 ${size}px "Gasoek One", "Malgun Gothic", sans-serif`; }
  const m = g.measureText(text), base = h / 2 + (m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) / 2;
  g.textAlign = kind === "title" ? "center" : "left";
  g.fillText(text, kind === "title" ? w / 2 : side, base);
  if (mark) {
    g.save(); g.translate(w - side - markW, (h - markH) / 2); g.scale(markH / 15, markH / 15);
    mark.forEach((p) => g.fill(p, "evenodd"));
    g.restore();
  }
}
const edPictures = new Map(); // images by their address, once loaded
function edPicture(src) {
  let i = edPictures.get(src);
  if (!i) { i = new Image(); i.src = src; edPictures.set(src, i); }
  return i;
}

// An image over the whole video, cut to its shape.
function edBack(g, src, w, h) {
  const i = edPicture(src); if (!i.complete || !i.naturalWidth) return;
  const k = Math.max(w / i.naturalWidth, h / i.naturalHeight), iw = i.naturalWidth * k, ih = i.naturalHeight * k;
  g.drawImage(i, (w - iw) / 2, (h - ih) / 2, iw, ih);
}
function edDraw(g, v, ed, f, w, h) {
  const { back } = ed.look;
  g.fillStyle = back.colour; g.fillRect(0, 0, w, h);
  if (back.image) edBack(g, back.image.src, w, h);
  for (const p of f.pieces) {
    if (p.kind === "cut") { const c = p.crop; g.drawImage(v, c.x * v.videoWidth, c.y * v.videoHeight, c.w * v.videoWidth, c.h * v.videoHeight, p.x * w, p.y * h, p.w * w, p.h * h); }
    else if (p.kind === "image") { const i = edPicture(p.src); if (i.complete && i.naturalWidth) g.drawImage(i, p.x * w, p.y * h, p.w * w, p.h * h); }
    else { g.save(); g.translate(p.x * w, p.y * h); edDrawText(g, p.kind, ed, p.w * w, p.h * h, p.w > 0.99); g.restore(); }
  }
}

const base64 = (blob) => new Promise((ok, no) => { const r = new FileReader(); r.onload = () => ok(r.result.split(",")[1]); r.onerror = no; r.readAsDataURL(blob); });

// The same picture for the app to draw: layers from back to front, with the
// title, banner and images as pictures at their final size.
async function edScene(ed, f) {
  const box = ({ x, y, w, h }) => ({ x, y, w, h });
  const layers = [], pictures = [], { back } = ed.look;
  const picture = async (c, place) => { layers.push({ kind: "picture", index: pictures.length, place }); pictures.push(await base64(await new Promise((ok) => c.toBlob(ok, "image/png")))); };
  if (back.image) {
    const c = document.createElement("canvas"); c.width = f.W; c.height = f.H;
    await edPicture(back.image.src).decode(); const g = c.getContext("2d"); g.imageSmoothingQuality = "high"; edBack(g, back.image.src, f.W, f.H);
    await picture(c, { x: 0, y: 0, w: 1, h: 1 });
  }
  for (const p of f.pieces) {
    if (p.kind === "cut") { layers.push({ kind: "video", crop: p.crop, place: box(p) }); continue; }
    const c = document.createElement("canvas"), g = c.getContext("2d");
    c.width = Math.max(1, Math.round(p.w * f.W)); c.height = Math.max(1, Math.round(p.h * f.H));
    if (p.kind === "image") { const i = edPicture(p.src); await i.decode(); g.imageSmoothingQuality = "high"; g.drawImage(i, 0, 0, c.width, c.height); }
    else edDrawText(g, p.kind, ed, c.width, c.height, p.w > 0.99);
    await picture(c, box(p));
  }
  return { scene: { width: f.W, height: f.H, background: hexNums(back.colour), layers }, pictures };
}

// ------------------------------------------------------------- the page
function edSaveLabel() {
  const x = state.exporting;
  return x?.edit ? `Saving ${Math.round(x.p * 100)}%` : "Save video";
}
function edSaving() {
  const b = $("#ed-save"); if (!b) return;
  b.textContent = edSaveLabel(); b.disabled = !!state.exporting;
  $("#ed-stop").hidden = !state.exporting?.edit;
}

function renderEditor() {
  const ed = state.edit;
  if (!ed) { location.hash = "#/highlights"; return; }
  const chunks = ed.chunks.filter((c) => c.exists !== false).sort((a, b) => a.start_ms - b.start_ms);
  const span = [chunks[0].start_ms, chunks[chunks.length - 1].end_ms], clampT = (t) => Math.max(span[0], Math.min(span[1], t));
  setPage(`<div class="page wide" id="editor">
    <div class="ed-h"><div><h1>Edit clip</h1><p>${esc(ed.where || "")}</p></div>
      <a class="btn" href="${esc(ed.back)}">Back</a><button class="btn" id="ed-stop" hidden>Stop saving</button><button class="btn primary" id="ed-save"></button></div>
    <div class="ed">
      <section class="ed-main" aria-label="Preview">
        <div class="ed-stage" id="ed-stage"><video id="ed-v" playsinline aria-hidden="true" tabindex="-1"></video><canvas id="ed-c"></canvas><div id="ed-over"></div><div id="ed-gap" hidden></div></div>
        <div class="ed-time">
          <button class="btn small" id="ed-play">Play</button>
          <div class="ed-track"><i id="ed-sel"></i><input type="range" id="ed-pos" step="1" aria-label="Position in the footage"></div>
          <span class="ct-time" id="ed-clock"></span>
        </div>
        <div class="ed-time"><button class="btn small" id="ed-in" title="Start the clip at the playhead (I)">Start here</button><button class="btn small" id="ed-out" title="End the clip at the playhead (O)">End here</button><span class="sub" id="ed-len"></span></div>
      </section>
      <aside class="ed-side" id="ed-side"></aside>
    </div></div>`);

  const v = $("#ed-v"), canvas = $("#ed-c"), g = canvas.getContext("2d"), over = $("#ed-over"), stage = $("#ed-stage");
  const hud = hudOf(ed.mode);
  let win = null, playing = false, frame = null, box = null;

  // ---- time
  const span0 = () => { const pad = Math.max(10000, ed.out - ed.in); win = [clampT(ed.in - pad), clampT(ed.out + pad)]; const p = $("#ed-pos"); p.min = Math.round(win[0]); p.max = Math.round(win[1]); marks(); };
  const marks = () => {
    const at = (t) => ((t - win[0]) / (win[1] - win[0])) * 100, s = $("#ed-sel");
    s.style.left = at(ed.in) + "%"; s.style.width = at(ed.out) - at(ed.in) + "%";
    $("#ed-len").textContent = `${seconds(footageMs(chunks.map((c) => ({ ...c, exists: true })), ed.in, ed.out))} long`;
  };
  const showTime = (t) => { if (t == null || !$("#ed-pos")) return; if (document.activeElement !== $("#ed-pos") || playing) $("#ed-pos").value = t; $("#ed-clock").textContent = `${clock(Math.max(0, t - ed.in))} / ${clock(ed.out - ed.in)}`; };
  const onTime = (t) => {
    if (!$("#ed-play") || t == null) return;
    if (playing && !footage.v.seeking && t >= ed.out) { footage.v.pause(); footage.seek(ed.in, false); }
    showTime(t);
  };
  footage = new Footage(v, chunks.map((c) => ({ ...c, exists: true })), onTime, (why) => { const b = $("#ed-gap"); if (b) { b.hidden = !why; b.textContent = why || ""; } });
  v.addEventListener("play", () => { playing = true; $("#ed-play").textContent = "Pause"; });
  v.addEventListener("pause", () => { if (v.ended || v.seeking) return; playing = false; const b = $("#ed-play"); if (b) b.textContent = "Play"; });
  const toggle = () => { if (!v.paused) { v.pause(); return; } const t = footage.abs(); footage.seek(t == null || t < ed.in || t >= ed.out - 100 ? ed.in : t, true); };
  const setEnd = (end) => {
    const t = clampT(footage.abs() ?? ed.in), len = ed.out - ed.in;
    if (end === "in") { if (t > ed.out - CLIP_MIN) ed.out = clampT(t + len); ed.in = Math.min(t, ed.out - CLIP_MIN); }
    else { if (t < ed.in + CLIP_MIN) ed.in = clampT(t - len); ed.out = Math.max(t, ed.in + CLIP_MIN); }
    span0(); showTime(footage.abs());
  };
  $("#ed-play").onclick = toggle;
  $("#ed-pos").oninput = (e) => { v.pause(); if (!v.seeking) footage.seek(+e.target.value, false); showTime(+e.target.value); };
  $("#ed-pos").onchange = (e) => footage.seek(+e.target.value, false);
  $("#ed-in").onclick = () => setEnd("in"); $("#ed-out").onclick = () => setEnd("out");

  // ---- the picture
  const changed = () => { keepLook(ed); layout(); };
  function layout() {
    if (!v.videoWidth) return;
    frame = edFrame(ed, v.videoWidth, v.videoHeight);
    const cut = ed.cutting, [w, h] = cut ? [v.videoWidth, v.videoHeight] : [frame.W, frame.H];
    stage.style.setProperty("--ar", w / h); stage.classList.toggle("cutting", !!cut);
    box = stage.getBoundingClientRect();
    const px = Math.min(2, devicePixelRatio || 1);
    canvas.width = Math.round(box.width * px); canvas.height = Math.round(box.height * px);
    handles(); paint();
  }
  function paint() {
    if (!frame || v.readyState < 2) return;
    if (ed.cutting) g.drawImage(v, 0, 0, canvas.width, canvas.height); else edDraw(g, v, ed, frame, canvas.width, canvas.height);
  }
  const put = (el, p) => { el.style.left = p.x * 100 + "%"; el.style.top = p.y * 100 + "%"; el.style.width = p.w * 100 + "%"; el.style.height = p.h * 100 + "%"; };
  const pieceNow = () => frame?.pieces.find((p) => p.id === ed.sel);
  // Once something is moved by hand, everything stays where it is now.
  function own() {
    const l = ed.look, k = edKey(l);
    if (frame.lay !== "own") { l.own[k] = frame.pieces.map(({ id, x, y, w, h }) => ({ id, x, y, w, h })); l.layouts[k] = "own"; frame = edFrame(ed, v.videoWidth, v.videoHeight); side(); }
    // Pieces switched on later get their place here too.
    for (const { id, x, y, w, h } of frame.pieces) if (!l.own[k].some((o) => o.id === id)) l.own[k].push({ id, x, y, w, h });
    return l.own[k];
  }
  // Moves or resizes a piece. It stays partly in the picture.
  function move(p, to) {
    const all = own(), n = { x: to.x ?? p.x, y: to.y ?? p.y, w: Math.max(ED_MIN, Math.min(3, to.w ?? p.w)), h: Math.max(ED_MIN, Math.min(3, to.h ?? p.h)) };
    if (p.kind === "image") n.h = (n.w * p.h) / p.w;
    n.x = Math.max(0.03 - n.w, Math.min(0.97, n.x)); n.y = Math.max(0.03 - n.h, Math.min(0.97, n.y));
    Object.assign(all.find((o) => o.id === p.id), n);
    frame = edFrame(ed, v.videoWidth, v.videoHeight);
    const el = $(`[data-piece="${p.id}"]`, over), now = pieceNow();
    if (el && now) put(el, now);
    const size = $("#ed-size"); if (size && now) size.value = Math.round(now.w * 100);
    paint();
  }
  // The nearest edge or middle of another piece or of the video, if it's close.
  function snap(p, axis, ats) {
    const [a, b, px] = axis === "x" ? ["x", "w", box.width] : ["y", "h", box.height], lines = [0, 0.5, 1];
    for (const q of frame.pieces) if (q.id !== p.id) lines.push(q[a], q[a] + q[b]);
    let best = 0, near = 7 / px;
    for (const at of ats) for (const l of lines) if (Math.abs(l - at) < Math.abs(near)) { near = Math.abs(l - at); best = l - at; }
    return best;
  }
  function select(id) {
    if (ed.sel === id) return;
    ed.sel = id; $$("[data-piece]", over).forEach((b) => b.classList.toggle("on", b.dataset.piece === id)); side();
  }
  function handles() {
    if (ed.cutting) { cutter(); return; }
    over.innerHTML = frame.pieces.map((p) => `<button data-piece="${esc(p.id)}" class="${ed.sel === p.id ? "on" : ""}" aria-label="${esc(p.name)}. Drag it, or use the arrow keys to move it">${["nw", "ne", "sw", "se"].map((c) => `<i data-c="${c}"></i>`).join("")}</button>`).join("");
    $$("[data-piece]", over).forEach((b, i) => {
      const id = frame.pieces[i].id; put(b, frame.pieces[i]);
      b.onfocus = () => select(id);
      let held = null;
      b.onpointerdown = (e) => { e.preventDefault(); b.focus({ preventScroll: true }); select(id); box = stage.getBoundingClientRect(); held = { p: pieceNow(), x: e.clientX, y: e.clientY, corner: e.target.dataset.c }; b.setPointerCapture(e.pointerId); };
      b.onpointermove = (e) => {
        if (!held) return;
        const dx = (e.clientX - held.x) / box.width, dy = (e.clientY - held.y) / box.height, p = held.p, c = held.corner;
        if (!held.moved && Math.hypot(e.clientX - held.x, e.clientY - held.y) < 3) return;
        held.moved = true;
        if (!c) { const x = p.x + dx, y = p.y + dy; move(p, { x: x + snap(p, "x", [x, x + p.w / 2, x + p.w]), y: y + snap(p, "y", [y, y + p.h / 2, y + p.h]) }); return; }
        const west = c[1] === "w", north = c[0] === "n", right = p.x + p.w, low = p.y + p.h;
        let x = (west ? p.x : right) + dx, y = (north ? p.y : low) + dy;
        x += snap(p, "x", [x]); y += snap(p, "y", [y]);
        const w = Math.max(ED_MIN, west ? right - x : x - p.x), h = p.kind === "image" ? (w * p.h) / p.w : Math.max(ED_MIN, north ? low - y : y - p.y);
        move(p, { x: west ? right - w : p.x, y: north ? low - h : p.y, w, h });
      };
      b.onpointerup = b.onpointercancel = () => { if (held) { held = null; keepLook(ed); } };
      b.onkeydown = (e) => {
        const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key], p = pieceNow(); if (!p) return;
        if (d) { const s = e.shiftKey ? 0.04 : 0.005; move(p, { x: p.x + d[0] * s, y: p.y + d[1] * s * (frame.W / frame.H) }); }
        else if (e.key === "Delete" || e.key === "Backspace") show(id, false);
        else return;
        e.preventDefault(); e.stopPropagation(); keepLook(ed);
      };
    });
  }
  // Picks a part of the full picture by dragging a box over it.
  function cutter() {
    const c = ed.cutting;
    over.innerHTML = `<div class="ed-box" hidden></div>`;
    const b = $(".ed-box", over);
    const draw = () => { b.hidden = !c.crop; if (c.crop) put(b, c.crop); const ok = $("#ed-cut-ok"); if (ok) ok.disabled = !c.crop; };
    draw();
    let from = null;
    const at = (e) => { const r = stage.getBoundingClientRect(); return [Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)), Math.max(0, Math.min(1, (e.clientY - r.top) / r.height))]; };
    over.onpointerdown = (e) => { if (!ed.cutting) return; e.preventDefault(); from = at(e); over.setPointerCapture(e.pointerId); };
    over.onpointermove = (e) => {
      if (!from || !ed.cutting) return;
      const [x, y] = at(e), r = { x: Math.min(x, from[0]), y: Math.min(y, from[1]), w: Math.abs(x - from[0]), h: Math.abs(y - from[1]) };
      if (r.w > 0.01 && r.h > 0.01) { c.crop = r; draw(); }
    };
    over.onpointerup = over.onpointercancel = () => { from = null; };
  }

  // ---- the controls
  function show(id, on) {
    const l = ed.look;
    if (id === "title") l.showTitle = on; else if (id === "banner") l.banner = on;
    else { const k = edSide(l); l.off[k] = on ? l.off[k].filter((x) => x !== id) : [...l.off[k], id]; }
    ed.sel = on ? id : ed.sel === id ? null : ed.sel;
    changed(); side();
  }
  const seg = (key, list) => `<div class="ed-seg">${list.map(([id, n]) => `<button data-set="${key}" data-to="${id}" aria-pressed="${ed.look[key] === id}">${n}</button>`).join("")}</div>`;
  function side() {
    const el = $("#ed-side"), l = ed.look; if (!el) return;
    if (ed.cutting) {
      el.innerHTML = `<section><h2>Cut out a part</h2><p>Drag a box around the part of the screen you want.${ed.cutting.id ? "" : " You can then place it anywhere on the video."}</p><div class="row"><button class="btn primary" id="ed-cut-ok">Use this part</button><button class="btn" id="ed-cut-x">Cancel</button></div></section>`;
      $("#ed-cut-ok").disabled = !ed.cutting.crop;
      const done = () => { ed.cutting = null; changed(); side(); };
      $("#ed-cut-x").onclick = done;
      $("#ed-cut-ok").onclick = () => {
        const { id, crop } = ed.cutting, own = l.extra.find((e) => e.id === id);
        if (own) own.crop = crop; else if (id) l.crops[`${hud}.${id}`] = crop;
        else { const n = "cut" + Date.now(); l.extra.push({ id: n, name: `Your cut ${l.extra.length + 1}`, crop }); l.off[edSide(l) === "tall" ? "wide" : "tall"].push(n); ed.sel = n; }
        done();
      };
      return;
    }
    const p = pieceNow(), off = l.off[edSide(l)], lay = edLayout(l), key = edKey(l);
    const isOn = (id) => (id === "title" ? l.showTitle && !!ed.title.trim() : id === "banner" ? l.banner : !off.includes(id));
    const hasHud = !(v.videoWidth && v.videoWidth / v.videoHeight <= 1.2);
    const parts = [["game", "The game"], ...(hasHud ? Object.entries(HUD_PARTS).filter(([id]) => hudHas(hud, id)).map(([id, h]) => [id, h.name]) : []), ...l.extra.map((e) => [e.id, e.name]), ...l.images.map((m) => [m.id, m.name]), ["title", "Title"], ["banner", "Banner"]];
    const mine = p && (l.extra.some((e) => e.id === p.id) || p.kind === "image"), shown = [...(frame?.pieces || [])].reverse(), hidden = parts.filter(([id]) => !isOn(id));
    const saved = edStore.layouts;
    el.innerHTML = `<section><h2>Your layouts</h2><p>${saved.length ? "Pick one, images and banner included. The default is what new clips start with." : "Save how a clip looks, your images and banner included, and use it on any other."}</p>
        ${saved.length ? `<ul class="ed-layers">${saved.map((x, i) => `<li class="${l.name === x.name ? "on" : ""}"><button data-use="${i}" aria-pressed="${l.name === x.name}">${esc(x.name)}<small>${edSize(x.look).join(" x ")}</small></button><button class="ed-first" data-first="${i}" aria-pressed="${edStore.first === x.name}" title="New clips start with this layout">${edStore.first === x.name ? "Default" : "Make default"}</button><button data-forget="${i}" aria-label="Delete ${esc(x.name)}" title="Delete">✕</button></li>`).join("")}</ul>` : ""}
        <div class="row ed-keep"><input type="text" id="ed-name" maxlength="30" placeholder="Name" aria-label="Name of the layout" value="${esc(l.name)}"><button class="btn small" id="ed-keep">Save layout</button></div></section>
      <section><h2>Shape</h2>${seg("shape", [...Object.entries(ED_SHAPES).map(([k, s]) => [k, s.name]), ["custom", "Custom"]])}
        ${l.shape === "custom" ? `<div class="row ed-size"><label>Width<input type="number" id="ed-w" min="${ED_SIDES[0]}" max="${ED_SIDES[1]}" step="2" value="${l.size[0]}"></label><label>Height<input type="number" id="ed-hh" min="${ED_SIDES[0]}" max="${ED_SIDES[1]}" step="2" value="${l.size[1]}"></label></div>` : ""}
        <h3>Layout</h3><div class="ed-seg">${edLayouts(l).map((k) => `<button data-lay="${k}" aria-pressed="${lay === k}">${ED_LAYOUTS[k].name}</button>`).join("")}</div>
        ${frame?.canPan ? `<label for="ed-pan">Which part of the action</label><input type="range" id="ed-pan" min="0" max="100" value="${l.pan}">` : ""}</section>
      <section><h2>Layers</h2><p>The top one is in front. Drag a layer on the video to move it, or a corner to resize it.</p>
        <ol class="ed-layers">${shown.map((q, i) => `<li class="${ed.sel === q.id ? "on" : ""}"><button data-layer="${esc(q.id)}" aria-pressed="${ed.sel === q.id}">${esc(q.name)}</button><button data-up="${esc(q.id)}" aria-label="Bring ${esc(q.name)} forward" title="Forward" ${i ? "" : "disabled"}>↑</button><button data-down="${esc(q.id)}" aria-label="Send ${esc(q.name)} back" title="Back" ${i < shown.length - 1 ? "" : "disabled"}>↓</button><button data-hide="${esc(q.id)}" aria-label="Hide ${esc(q.name)}" title="Hide">✕</button></li>`).join("")}</ol>
        ${p ? `<label for="ed-size">Size of ${esc(p.name)}</label><input type="range" id="ed-size" min="${ED_MIN * 100}" max="100" value="${Math.round(p.w * 100)}"><div class="row">${p.kind === "cut" && p.id !== "game" ? `<button class="btn small" id="ed-recut">Change what it shows</button>` : ""}${mine ? `<button class="btn small" id="ed-del">Delete</button>` : ""}</div>` : ""}
        <h3>Add</h3><div class="ed-add"><button class="btn small" id="ed-new">Another part of the screen</button><button class="btn small" id="ed-img">Image or logo</button>${hidden.map(([id, n]) => `<button class="btn small" data-part="${esc(id)}">${esc(n)}</button>`).join("")}</div>
        <input type="file" id="ed-file" accept="image/png,image/jpeg,image/webp,image/svg+xml" hidden></section>
      <section><h2>Title and banner</h2><label for="ed-title">Title</label><input type="text" id="ed-title" maxlength="40" value="${esc(ed.title)}">
        ${l.banner ? `<label for="ed-btext">Banner</label><input type="text" id="ed-btext" maxlength="40" placeholder="Your name or your community" value="${esc(l.bannerText)}">` : ""}
        <h3>Color</h3><div class="ed-cols">${ED_COLOURS.map((c) => `<button data-col="${c}" style="background:${c}" aria-label="${c}" aria-pressed="${l.colour.toUpperCase() === c}"></button>`).join("")}<input type="color" id="ed-col" value="${esc(l.colour)}" aria-label="Another color"></div></section>
      <section><h2>Background</h2><p>Shows wherever no layer covers it.</p><div class="row"><input type="color" class="ed-bg" id="ed-bcol" value="${esc(l.back.colour)}" aria-label="Background color"><button class="btn small" id="ed-bimg">${l.back.image ? "Change the image" : "Use an image"}</button>${l.back.image ? `<button class="btn small" id="ed-bdel">Remove the image</button>` : ""}</div><input type="file" id="ed-bfile" accept="image/png,image/jpeg,image/webp" hidden></section>`;
    $$("[data-set]", el).forEach((b) => (b.onclick = () => { if (b.dataset.to === "custom" && l.shape !== "custom") l.size = edSize(l).slice(); l[b.dataset.set] = b.dataset.to; ed.sel = null; changed(); side(); }));
    $$("[data-lay]", el).forEach((b) => (b.onclick = () => {
      l.layouts[key] = b.dataset.lay; ed.sel = null;
      if (b.dataset.lay === "side" && !["feed", "hp", "gear"].some((id) => isOn(id))) l.off.wide = l.off.wide.filter((id) => !["feed", "hp", "gear"].includes(id));
      changed(); side();
    }));
    $$("[data-part]", el).forEach((b) => (b.onclick = () => { show(b.dataset.part, true); if (b.dataset.part === "title" && !ed.title.trim()) $("#ed-title").focus(); }));
    $$("[data-hide]", el).forEach((b) => (b.onclick = () => show(b.dataset.hide, false)));
    $$("[data-layer]", el).forEach((b) => (b.onclick = () => { select(b.dataset.layer); $(`[data-layer="${b.dataset.layer}"]`)?.focus(); }));
    const shift = (id, by) => { const all = own(), order = frame.pieces.map((q) => q.id), at = order.indexOf(id), other = order[at + by], i = all.findIndex((o) => o.id === id), j = all.findIndex((o) => o.id === other); if (i < 0 || j < 0) return; const [o] = all.splice(i, 1); all.splice(j, 0, o); ed.sel = id; changed(); side(); $(`[data-${by > 0 ? "up" : "down"}="${id}"]:not(:disabled)`)?.focus(); };
    $$("[data-up]", el).forEach((b) => (b.onclick = () => shift(b.dataset.up, 1)));
    $$("[data-down]", el).forEach((b) => (b.onclick = () => shift(b.dataset.down, -1)));
    $$("[data-col]", el).forEach((b) => (b.onclick = () => { l.colour = b.dataset.col; changed(); side(); }));
    const on = (sel, ev, f) => { const x = $(sel, el); if (x) x[ev] = f; };
    const sized = () => { const n = ["#ed-w", "#ed-hh"].map((q) => Math.round(Math.max(ED_SIDES[0], Math.min(ED_SIDES[1], +$(q).value || 1080)) / 2) * 2); if (n[0] * n[1] > ED_MOST) { n[1] = Math.floor(ED_MOST / n[0] / 2) * 2; toast(`${n[0]} x ${n[1]} is the most a video this wide can have.`); }
      l.size = n; ed.sel = null; changed(); setTimeout(() => { const at = document.activeElement?.id; side(); const now = at && document.getElementById(at); if (now) { now.focus(); if (now.type === "number" || now.type === "text") now.select(); } }); };
    on("#ed-w", "onchange", sized); on("#ed-hh", "onchange", sized);
    on("#ed-col", "oninput", (e) => { l.colour = e.target.value; changed(); });
    on("#ed-bcol", "oninput", (e) => { l.back.colour = e.target.value; changed(); });
    on("#ed-pan", "oninput", (e) => { l.pan = +e.target.value; changed(); });
    on("#ed-size", "oninput", (e) => { const q = pieceNow(); if (q) { const w = +e.target.value / 100; move(q, { w, h: (q.h * w) / q.w }); keepLook(ed); } });
    on("#ed-title", "oninput", (e) => { const had = !!ed.title.trim(); ed.title = e.target.value; if (ed.title.trim()) l.showTitle = true; changed(); if (had !== !!ed.title.trim()) { const at = e.target.selectionStart; side(); const t = $("#ed-title"); t.focus(); t.setSelectionRange(at, at); } });
    on("#ed-btext", "oninput", (e) => { l.bannerText = e.target.value; changed(); });
    on("#ed-new", "onclick", () => { v.pause(); ed.cutting = { id: null, crop: null }; layout(); side(); });
    on("#ed-recut", "onclick", () => { v.pause(); ed.cutting = { id: p.id, crop: p.crop }; layout(); side(); });
    on("#ed-del", "onclick", () => { l.extra = l.extra.filter((x) => x.id !== p.id); l.images = l.images.filter((x) => x.id !== p.id); for (const k in l.own) l.own[k] = l.own[k].filter((o) => o.id !== p.id); ed.sel = null; changed(); side(); });
    on("#ed-img", "onclick", () => $("#ed-file").click());
    on("#ed-file", "onchange", async (e) => { const i = await readImage(e.target.files[0], 1024, "image/png"); if (!i) return; const id = "img" + Date.now(); l.images.push({ id, ...i }); ed.sel = id; changed(); side(); });
    on("#ed-bimg", "onclick", () => $("#ed-bfile").click());
    on("#ed-bfile", "onchange", async (e) => { const i = await readImage(e.target.files[0], 1920, "image/jpeg"); if (!i) return; l.back.image = i; changed(); side(); });
    on("#ed-bdel", "onclick", () => { l.back.image = null; changed(); side(); });
    // Saved under a name that's taken, a layout replaces the old one.
    const keepIt = async () => {
      const name = $("#ed-name").value.trim(); if (!name) { $("#ed-name").focus(); return; }
      ed.look.name = name;
      const at = saved.findIndex((x) => x.name === name), it = { name, look: ed.look }, all = at < 0 ? [...saved, it] : saved.map((x, i) => (i === at ? it : x));
      const ok = await edKeep("layouts", all); keepLook(ed);
      toast(ok ? `${at < 0 ? "Saved" : "Updated"} ${esc(name)}.` : "The layout couldn't be saved. It stays until you close the app."); side();
    };
    on("#ed-keep", "onclick", keepIt); on("#ed-name", "onkeydown", (e) => { if (e.key === "Enter") keepIt(); });
    $$("[data-use]", el).forEach((b) => (b.onclick = () => { ed.look = newLook(saved[b.dataset.use].name); ed.sel = null; pictures(); changed(); side(); }));
    $$("[data-first]", el).forEach((b) => (b.onclick = () => { const n = saved[b.dataset.first].name; edKeep("first", edStore.first === n ? null : n); side(); }));
    $$("[data-forget]", el).forEach((b) => (b.onclick = () => {
      const gone = saved[b.dataset.forget]; if (!confirm(`Delete the layout ${gone.name}?`)) return;
      if (edStore.first === gone.name) edKeep("first", null);
      if (ed.look.name === gone.name) ed.look.name = "";
      edKeep("layouts", saved.filter((x) => x !== gone)); keepLook(ed); side();
    }));
  }
  const pictures = () => [...ed.look.images, ed.look.back.image].filter(Boolean).forEach((m) => { edPicture(m.src).onload = paint; });
  // Kept small enough to remember; a PNG stays see-through.
  async function readImage(file, most, type) {
    if (!file) return null;
    const url = URL.createObjectURL(file), i = new Image(); i.src = url;
    try { await i.decode(); } catch { toast("That image can't be opened."); URL.revokeObjectURL(url); return null; }
    const w = i.naturalWidth || 512, h = i.naturalHeight || 512, k = Math.min(1, most / Math.max(w, h)), c = document.createElement("canvas");
    c.width = Math.max(1, Math.round(w * k)); c.height = Math.max(1, Math.round(h * k));
    const g = c.getContext("2d"); g.imageSmoothingQuality = "high"; g.drawImage(i, 0, 0, c.width, c.height); URL.revokeObjectURL(url);
    const src = c.toDataURL(type, 0.88);
    edPicture(src).onload = paint;
    return { name: file.name.replace(/\.[^.]+$/, "").slice(0, 24) || "Image", src, w: c.width, h: c.height };
  }

  async function save() {
    if (state.exporting || !frame) return;
    v.pause();
    if (ed.cutting) { ed.cutting = null; layout(); side(); }
    state.exporting = { id: ed.id || ed.path, clip: true, edit: true, p: 0 }; edSaving();
    try {
      const { scene, pictures } = await edScene(ed, frame);
      await invoke("render_clip", { id: ed.id || null, path: ed.path || null, fromMs: Math.round(ed.in), toMs: Math.round(ed.out), title: ed.title.trim() || ed.name || "", scene, pictures });
    } catch (e) { state.exporting = null; edSaving(); toast(esc(e?.message || e)); }
  }
  $("#ed-save").onclick = save;
  $("#ed-stop").onclick = () => invoke("cancel_export").catch(() => {});

  // The canvas follows the video for as long as the page is there.
  const tick = () => { if (!canvas.isConnected) return; if (!v.paused || v.seeking) paint(); requestAnimationFrame(tick); };
  requestAnimationFrame(tick);
  v.addEventListener("loadedmetadata", () => { layout(); side(); });
  for (const e of ["seeked", "loadeddata"]) v.addEventListener(e, paint);
  const sizes = new ResizeObserver(() => { if (!canvas.isConnected) { sizes.disconnect(); return; } const r = stage.getBoundingClientRect(); if (box && Math.abs(r.width - box.width) > 0.5) layout(); });
  sizes.observe(stage);
  document.fonts?.load('400 40px "Gasoek One"').then(paint, () => {});
  pictures();
  document.onkeydown = (e) => {
    if (e.target.closest("input:not([type=range]), textarea, select") || e.ctrlKey || e.altKey || e.metaKey) return;
    if (e.key === "Escape" && ed.cutting) { ed.cutting = null; layout(); side(); }
    else if (e.key === " " && !e.target.closest("button:not([data-piece])")) { e.preventDefault(); toggle(); }
    else if (e.key === "i" || e.key === "I") setEnd("in");
    else if (e.key === "o" || e.key === "O") setEnd("out");
  };
  side(); span0(); edSaving(); footage.seek(ed.in, false);
}
