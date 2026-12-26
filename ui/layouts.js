"use strict";
// Layouts: how a video looks. Each has its shape, the game and parts of its
// display cut out and placed by hand, a title, a banner and your own images.
// They're made on their own page, opened from the reel, and picked when a video
// is created. What the
// canvas shows is what the app saves: both come from the same list of pieces.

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
// What each arrangement does with the game and the cut-outs. "own" is what the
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

// ------------------------------------------------------------- the layouts themselves
// layouts: [{ id, name, look }], in the order they show. Images are kept
// inside, as copies, so moving or deleting the file changes nothing. That's
// more than localStorage holds, so it's in a small database. `look` and
// `first` are what 0.2 kept: how the last clip looked, and the default.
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
}).then(carryOver);
// Resolves to whether they were kept.
function keepLayouts() {
  return new Promise((ok) => {
    if (!edBase) return ok(false);
    try { const t = edBase.transaction("editor", "readwrite"); t.objectStore("editor").put(edStore.layouts, "layouts"); t.oncomplete = () => ok(true); t.onerror = t.onabort = () => ok(false); } catch { ok(false); }
  });
}
// A new layout. A vertical video cuts most of the picture away, so it brings
// all of the game's display. So do square and portrait: they keep the middle,
// but the pieces they need would lie over the clock and the objectives there. A
// wide one shows the whole picture and starts with nothing on it.
function freshLook(shape = "tall") {
  const crop = shape === "square" || shape === "post"; // the game fills these, with the pieces laid over it
  return { shape, size: [1080, 1920], layouts: crop ? { [`${ED_SHAPES[shape].w}x${ED_SHAPES[shape].h}`]: "fill" } : {}, own: {}, pan: 50, colour: ED_COLOURS[0], showTitle: false, banner: false, bannerText: "",
    off: { tall: [], wide: Object.keys(HUD_PARTS) }, crops: {}, extra: [], images: [], back: { colour: ED_DARK, image: null } };
}
const ED_READY = ["tall", "wide", "square", "post"]; // a ready-made layout for each, the first being the one to start with
const readyLayout = (shape) => ({ id: "ready-" + shape, name: ED_SHAPES[shape].name, look: freshLook(shape) });
const layoutOf = (id) => edStore.layouts.find((x) => x.id === id);
// Copies a look; its images are text, which copies share.
const copyLook = (v) => (Array.isArray(v) ? v.map(copyLook) : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, copyLook(x)])) : v);

// The first time: the ready-made layouts, after the ones saved with 0.2. The
// last clip's look comes along if something was made there and not saved.
function carryOver() {
  // 0.3.0 made square and portrait without the clock and the objectives, which
  // the kill feed then covered. Once, if they're still like that.
  const fixed = localStorage.getItem("vs.ready"); try { localStorage.setItem("vs.ready", "1"); } catch {}
  if (edStore.layouts.some((x) => x.id)) {
    const odd = fixed ? [] : edStore.layouts.filter((x) => ["ready-square", "ready-post"].includes(x.id) && x.look.off.tall.join() === "timer,bar" && !Object.keys(x.look.own).length);
    odd.forEach((x) => { x.look.off.tall = []; }); if (odd.length) keepLayouts();
    return;
  }
  const old = edStore.layouts.map((x) => ({ id: x.name, name: x.name, look: { ...freshLook(), ...x.look } }));
  let last = edStore.look;
  // From before layers.
  if (!last && !old.length) try { const o = JSON.parse(localStorage.getItem("vs.editor") || "null"); if (o) { last = { showTitle: true, off: { tall: ["score", "team", "timer"], wide: Object.keys(HUD_PARTS) } }; for (const k of ["pan", "colour", "showTitle", "banner", "bannerText", "crops", "extra", "images"]) if (o[k] != null) last[k] = o[k]; } } catch {}
  if (last) {
    const l = { ...freshLook(), ...last }, bare = (x) => JSON.stringify({ ...x, name: "" });
    const made = l.images.length || l.extra.length || l.banner || l.back.image || l.shape === "custom" || Object.keys(l.crops).length || Object.keys(l.own).length;
    if (made && !old.some((x) => bare(x.look) === bare(l))) old.push({ id: "last", name: "My last edit", look: l });
  }
  edStore.layouts = [...old, ...ED_READY.map(readyLayout)];
  keepLayouts();
}
const edSize = (look) => (look.shape === "custom" ? look.size : [ED_SHAPES[look.shape].w, ED_SHAPES[look.shape].h]);
const edSide = (look) => { const [w, h] = edSize(look); return w / h < 1.2 ? "tall" : "wide"; };
const edKey = (look) => edSize(look).join("x");
const edLayouts = (look) => (edSide(look) === "tall" ? ["mid", "fill", "whole"] : ["fill", "side"]).concat(look.own[edKey(look)] ? ["own"] : []);
function edLayout(look) { const l = look.layouts[edKey(look)], all = edLayouts(look); return all.includes(l) ? l : all[0]; }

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
// Calls back when an image of a look that wasn't loaded yet is there to draw.
const whenPictures = (look, f) => [...look.images, look.back.image].filter(Boolean).forEach((m) => { const i = edPicture(m.src); if (!i.complete) i.addEventListener("load", f, { once: true }); });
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

// ------------------------------------------------------------- pictures to lay out
// Until there's footage to show: a dark screen with the game's display marked.
const standIns = {};
function standIn(hud) {
  if (standIns[hud]) return standIns[hud];
  const c = document.createElement("canvas"), g = c.getContext("2d"), W = (c.width = c.videoWidth = 1600), H = (c.height = c.videoHeight = 900);
  const sky = g.createLinearGradient(0, 0, W, H); sky.addColorStop(0, "#4b5563"); sky.addColorStop(1, "#1f2430"); g.fillStyle = sky; g.fillRect(0, 0, W, H);
  g.fillStyle = "rgba(255,255,255,.08)"; for (let i = -9; i < 18; i += 2) { g.beginPath(); g.moveTo(i * 100, H); g.lineTo(i * 100 + 100, H); g.lineTo(i * 100 + 700, 0); g.lineTo(i * 100 + 600, 0); g.fill(); }
  g.textAlign = "center"; g.textBaseline = "middle";
  for (const id in HUD_PARTS) if (hudHas(hud, id)) {
    const p = hudCrop(id, W / H, hud), size = Math.min(34, p.h * H * 0.5, (p.w * W) / HUD_PARTS[id].name.length * 1.5);
    g.fillStyle = "#0D0D0D"; g.fillRect(p.x * W, p.y * H, p.w * W, p.h * H); g.fillStyle = "#fff"; g.font = `700 ${size}px sans-serif`; g.fillText(HUD_PARTS[id].name, (p.x + p.w / 2) * W, (p.y + p.h / 2) * H);
  }
  return (standIns[hud] = c);
}
// Stills of your own matches to lay out on, by how the mode lays its display out.
function layStills() {
  const by = {};
  for (const m of momentsOf(state.sessions).sort((a, b) => b.from_ms - a.from_ms)) if (!m.s.footage_deleted) { const l = (by[hudOf(m.s.mode)] ??= []); if (l.length < 6) l.push({ path: m.path, ms: m.still_ms, mode: m.s.mode }); }
  return by;
}
// A layout drawn small. src is a video or a stand-in.
function layThumb(canvas, look, src, mode, title = "") {
  const ed = { look, mode, title }, f = edFrame(ed, src.videoWidth, src.videoHeight), k = 200 / Math.max(f.W, f.H);
  canvas.width = Math.round(f.W * k); canvas.height = Math.round(f.H * k);
  edDraw(canvas.getContext("2d"), src, ed, f, canvas.width, canvas.height);
}
const shapeName = (look) => (look.shape === "custom" ? look.size.join(" x ") : ED_SHAPES[look.shape].name);
const layShape = (x) => (x.name === shapeName(x.look) ? "" : shapeName(x.look)); // what to say under a name that doesn't say it

// ------------------------------------------------------------- the page
// Opens on the one the reel uses. Another one opened here is the reel's from then on.
async function renderLayouts() {
  setPage(`<div class="page wide" id="layouts">
    <div class="ed-h"><a class="btn" id="lay-exit" href="#/highlights">${ico("arrow-left")}Back to Highlights</a><div><h1>Layouts</h1><p>How your videos look. Every change is saved, and your reel uses the one that's open here.</p></div>
      <button class="btn" id="lay-undo" disabled>${ico("undo-2")}Undo</button><button class="btn primary" id="lay-new">${ico("plus")}New layout</button></div>
    <div class="lay">
      <div class="lay-list" id="lay-list" role="group" aria-label="Your layouts"></div>
      <section class="ed-main" aria-label="Preview"><div class="ed-stage" id="ed-stage"><canvas id="ed-c"></canvas><div id="ed-over"></div></div><div class="lay-on" id="lay-on"></div></section>
      <aside class="ed-side" id="ed-side"></aside>
    </div></div>`);
  const canvas = $("#ed-c"), g = canvas.getContext("2d"), over = $("#ed-over"), stage = $("#ed-stage");
  await edOpened; await loadSessions();
  if (!canvas.isConnected) return;
  const st = (state.lay ||= { undo: {} }), stills = layStills(), kinds = Object.keys(stills);
  let item = reelLayout(), frame = null, box = null, src = null, hud = stills[st.hud] ? st.hud : kinds[0] || "three", was = null, waiting = 0;
  const ed = { title: "Your title", look: item.look, sel: null, cutting: null, mode: "" };

  // ---- the picture it's shown on
  function shoot() {
    const list = stills[hud] || [], still = list[0], now = (src = standIn(hud)); ed.mode = still?.mode || { sides: "Point Break", four: "Cashout" }[hud] || "Quick Cash";
    if (still) {
      const v = document.createElement("video"); v.muted = true; v.preload = "auto";
      const next = () => { if (src !== now) return; list.shift(); shoot(); layout(); side(); };
      v.onloadeddata = () => { if (src === now) { src = v; layout(); side(); thumbs(); } }; v.onseeked = () => { if (src === v) { paint(); thumbs(); } }; v.onerror = next;
      v.src = `${fileSrc(still.path)}#t=${(still.ms / 1000).toFixed(2)}`;
    }
  }
  const pickable = kinds.length > 1;
  $("#lay-on").innerHTML = pickable ? `<label for="lay-hud">Shown on</label><select id="lay-hud">${kinds.map((k) => `<option value="${k}" ${k === hud ? "selected" : ""}>${esc(stills[k][0].mode)}</option>`).join("")}</select>` : kinds.length ? "" : "Your own footage shows here after your first match.";
  if (pickable) $("#lay-hud").onchange = (e) => { st.hud = hud = e.target.value; ed.cutting = null; ed.sel = null; shoot(); layout(); side(); thumbs(); };

  // ---- keeping and undoing
  // Changes that come in a row, like a drag, are one step back.
  const undos = () => (st.undo[item.id] ||= []);
  function commit() {
    clearTimeout(waiting); waiting = 0;
    if (JSON.stringify(was) === JSON.stringify(ed.look)) return;
    undos().push(was); if (undos().length > 50) undos().shift();
    was = copyLook(ed.look); keepLayouts().then((ok) => { if (!ok && !st.told) { st.told = true; toast("Your layouts can't be saved. Changes last until you close the app."); } });
    thumbs(); undoable();
  }
  const keep = () => { clearTimeout(waiting); waiting = setTimeout(commit, 250); };
  const undoable = () => { const b = $("#lay-undo"); if (b) b.disabled = !undos().length; };
  function undo() {
    if (waiting) commit();
    const back = undos().pop(); if (!back) return;
    item.look = ed.look = back; was = copyLook(back); ed.sel = ed.cutting = null; renamed(); keepLayouts(); layout(); side(); list(); undoable();
  }
  function open(it) {
    if (waiting) commit();
    item = it; getReel().layout = it.id; keepReel(); ed.look = it.look; was = copyLook(it.look); ed.sel = ed.cutting = null;
    whenPictures(ed.look, () => { paint(); thumbs(); }); layout(); side(); list(); undoable();
  }

  // ---- the list
  function list() {
    const el = $("#lay-list"); if (!el) return;
    el.innerHTML = edStore.layouts.map((x) => `<button class="lay-c" data-lay-id="${esc(x.id)}" aria-pressed="${x === item}"><span class="lay-t"><canvas></canvas></span><span><b>${esc(x.name)}</b><small>${esc(layShape(x))}</small></span></button>`).join("");
    $$(".lay-c", el).forEach((b) => (b.onclick = () => { open(layoutOf(b.dataset.layId)); $(`[aria-pressed=true]`, el)?.focus(); }));
    thumbs(); $("[aria-pressed=true]", el)?.scrollIntoView({ block: "nearest" });
  }
  function thumbs() { $$("#lay-list .lay-c").forEach((b, i) => { const x = edStore.layouts[i]; if (!x) return; layThumb($("canvas", b), x.look, src, ed.mode, ed.title); $("small", b).textContent = layShape(x); }); }
  const freeName = (name) => { const has = (n) => edStore.layouts.some((x) => x.name === n); if (!has(name)) return name; let i = 2; while (has(`${name} ${i}`)) i++; return `${name} ${i}`; };
  // A name that only says the shape goes on saying it.
  function renamed() { const said = item.name.replace(/ \d+$/, ""), now = shapeName(ed.look); if (said !== now && Object.values(ED_SHAPES).some((s) => s.name === item.name || s.name === said)) { item.name = ""; item.name = freeName(now); } }
  function add(name, look, after) {
    const it = { id: "l" + Date.now(), name: freeName(name), look }, all = edStore.layouts;
    all.splice(after ? all.indexOf(after) + 1 : 0, 0, it); keepLayouts(); open(it); $("#lay-name").select(); $("#lay-name").focus();
  }
  $("#lay-new").onclick = () => add("My layout", freshLook());
  $("#lay-undo").onclick = undo;

  // ---- the picture
  const changed = () => { keep(); layout(); };
  function layout() {
    if (!canvas.isConnected) return;
    frame = edFrame(ed, src.videoWidth, src.videoHeight);
    const cut = ed.cutting, [w, h] = cut ? [src.videoWidth, src.videoHeight] : [frame.W, frame.H];
    stage.style.setProperty("--ar", w / h); stage.classList.toggle("cutting", !!cut);
    box = stage.getBoundingClientRect();
    const px = Math.min(2, devicePixelRatio || 1);
    canvas.width = Math.round(box.width * px); canvas.height = Math.round(box.height * px);
    handles(); paint();
  }
  function paint() {
    if (!frame) return;
    if (ed.cutting) g.drawImage(src, 0, 0, canvas.width, canvas.height); else edDraw(g, src, ed, frame, canvas.width, canvas.height);
  }
  const put = (el, p) => { el.classList.toggle("thin", p.w * box.width < 56); el.classList.toggle("low", p.h * box.height < 56); el.style.left = p.x * 100 + "%"; el.style.top = p.y * 100 + "%"; el.style.width = p.w * 100 + "%"; el.style.height = p.h * 100 + "%"; };
  const pieceNow = () => frame?.pieces.find((p) => p.id === ed.sel);
  // Once something is moved by hand, everything stays where it is now.
  function own() {
    const l = ed.look, k = edKey(l);
    if (frame.lay !== "own") { l.own[k] = frame.pieces.map(({ id, x, y, w, h }) => ({ id, x, y, w, h })); l.layouts[k] = "own"; frame = edFrame(ed, src.videoWidth, src.videoHeight); side(); }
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
    frame = edFrame(ed, src.videoWidth, src.videoHeight);
    const el = $(`[data-piece="${p.id}"]`, over), now = pieceNow();
    if (el && now) put(el, now);
    const size = $("#ed-size"); if (size && now) size.value = Math.round(now.w * 100);
    paint();
  }
  // The nearest edge or middle of another piece or of the video, if it's close.
  // The middle of the video wins. A line shows what it's level with.
  function snap(p, axis, ats) {
    const [a, b, px] = axis === "x" ? ["x", "w", box.width] : ["y", "h", box.height], lines = [0, 0.5, 1];
    for (const q of frame.pieces) if (q.id !== p.id) lines.push(q[a], q[a] + q[b] / 2, q[a] + q[b]);
    let best = 0, near = 7 / px, to = null;
    if (ats.length > 1 && Math.abs(0.5 - ats[1]) < 9 / px) { best = 0.5 - ats[1]; to = 0.5; }
    else for (const at of ats) for (const l of lines) if (Math.abs(l - at) < near) { near = Math.abs(l - at); best = l - at; to = l; }
    const line = $(`.ed-line.${axis}`, over); if (line) { line.hidden = to == null; line.style[axis === "x" ? "left" : "top"] = to * 100 + "%"; }
    return best;
  }
  const unline = () => $$(".ed-line", over).forEach((l) => (l.hidden = true));
  // Another size around the same middle.
  function scale(p, w) { const k = Math.max(w / p.w, ED_MIN / p.w, ED_MIN / p.h); move(p, { x: p.x + (p.w * (1 - k)) / 2, y: p.y + (p.h * (1 - k)) / 2, w: p.w * k, h: p.h * k }); }
  function select(id) {
    if (ed.sel === id) return;
    ed.sel = id; $$("[data-piece]", over).forEach((b) => b.classList.toggle("on", b.dataset.piece === id)); side();
  }
  function handles() {
    if (ed.cutting) { cutter(); return; }
    over.innerHTML = frame.pieces.map((p) => `<button data-piece="${esc(p.id)}" class="${ed.sel === p.id ? "on" : ""}" aria-label="${esc(p.name)}. Drag it, or use the arrow keys to move it">${["nw", "ne", "sw", "se", ...(p.kind === "image" ? [] : ["n", "s", "w", "e"])].map((c) => `<i data-c="${c}"></i>`).join("")}</button>`).join("") + `<span class="ed-line x" hidden></span><span class="ed-line y" hidden></span>`;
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
        // The side or corner across from it stays where it is.
        const west = c.includes("w"), north = c.includes("n"), wide = west || c.includes("e"), high = north || c.includes("s"), right = p.x + p.w, low = p.y + p.h;
        let x = (west ? p.x : right) + dx, y = (north ? p.y : low) + dy;
        unline(); if (wide) x += snap(p, "x", [x]); if (high && p.kind !== "image") y += snap(p, "y", [y]);
        const w = !wide ? p.w : Math.max(ED_MIN, west ? right - x : x - p.x), h = p.kind === "image" ? (w * p.h) / p.w : !high ? p.h : Math.max(ED_MIN, north ? low - y : y - p.y);
        move(p, { x: west ? right - w : p.x, y: north ? low - h : p.y, w, h });
      };
      b.onpointerup = b.onpointercancel = () => { unline(); if (held) { held = null; keep(); } };
      b.onkeydown = (e) => {
        const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key], p = pieceNow(); if (!p) return;
        if (d) { const s = e.shiftKey ? 0.04 : 0.005; move(p, { x: p.x + d[0] * s, y: p.y + d[1] * s * (frame.W / frame.H) }); }
        else if (e.key === "Delete" || e.key === "Backspace") show(id, false);
        else return;
        e.preventDefault(); e.stopPropagation(); keep();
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
      el.innerHTML = `<section><h2>Cut out a part</h2><p>Drag a box around the part of the screen you want.${ed.cutting.id ? "" : " You can then place it anywhere on the video."}</p><div class="row"><button class="btn primary" id="ed-cut-ok">${ico("check")}Use this part</button><button class="btn" id="ed-cut-x">Cancel</button></div></section>`;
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
    const isOn = (id) => (id === "title" ? l.showTitle : id === "banner" ? l.banner : !off.includes(id));
    const hasHud = src.videoWidth / src.videoHeight > 1.2;
    const parts = [["game", "The game"], ...(hasHud ? Object.entries(HUD_PARTS).filter(([id]) => hudHas(hud, id)).map(([id, h]) => [id, h.name]) : []), ...l.extra.map((e) => [e.id, e.name]), ...l.images.map((m) => [m.id, m.name]), ["title", "Title"], ["banner", "Banner"]];
    const mine = p && (l.extra.some((e) => e.id === p.id) || p.kind === "image"), shown = [...(frame?.pieces || [])].reverse(), hidden = parts.filter(([id]) => !isOn(id));
    el.innerHTML = `<section><label for="lay-name" class="lay-l">Name</label><input type="text" id="lay-name" maxlength="30" value="${esc(item.name)}">
        <div class="row"><button class="btn small" id="lay-copy">${ico("copy")}Duplicate</button>${edStore.layouts.length > 1 ? `<button class="btn small" id="lay-del">${ico("trash-2")}Delete</button>` : ""}</div></section>
      <section><h2>Shape</h2>${seg("shape", [...Object.entries(ED_SHAPES).map(([k, s]) => [k, s.name]), ["custom", "Custom"]])}
        ${l.shape === "custom" ? `<div class="row ed-size"><label>Width<input type="number" id="ed-w" min="${ED_SIDES[0]}" max="${ED_SIDES[1]}" step="2" value="${l.size[0]}"></label><label>Height<input type="number" id="ed-hh" min="${ED_SIDES[0]}" max="${ED_SIDES[1]}" step="2" value="${l.size[1]}"></label></div>` : ""}
        <h3>Arrangement</h3><div class="ed-seg">${edLayouts(l).map((k) => `<button data-lay="${k}" aria-pressed="${lay === k}">${ED_LAYOUTS[k].name}</button>`).join("")}</div>
        ${frame?.canPan ? `<label for="ed-pan">Which part of the action</label><input type="range" id="ed-pan" min="0" max="100" value="${l.pan}">` : ""}</section>
      <section><h2>Layers</h2><p>The top one is in front. Drag a layer on the picture to move it, or an edge or corner to resize it. It snaps to the middle and to other layers.</p>
        <ol class="ed-layers">${shown.map((q, i) => `<li class="${ed.sel === q.id ? "on" : ""}"><button data-layer="${esc(q.id)}" aria-pressed="${ed.sel === q.id}">${esc(q.name)}</button><button data-up="${esc(q.id)}" aria-label="Bring ${esc(q.name)} forward" title="Forward" ${i ? "" : "disabled"}>${ico("arrow-up")}</button><button data-down="${esc(q.id)}" aria-label="Send ${esc(q.name)} back" title="Back" ${i < shown.length - 1 ? "" : "disabled"}>${ico("arrow-down")}</button><button data-hide="${esc(q.id)}" aria-label="Hide ${esc(q.name)}" title="Hide">${ico("eye-off")}</button></li>`).join("")}</ol>
        ${p ? `<label for="ed-size">Size of ${esc(p.name)}</label><input type="range" id="ed-size" min="${ED_MIN * 100}" max="100" value="${Math.round(p.w * 100)}"><div class="row"><button class="btn small" id="ed-midx">Center sideways</button><button class="btn small" id="ed-midy">Center up and down</button>${p.kind === "cut" && p.id !== "game" ? `<button class="btn small" id="ed-recut">${ico("crop")}Change what it shows</button>` : ""}${mine ? `<button class="btn small" id="ed-del">${ico("trash-2")}Delete</button>` : ""}</div>` : ""}
        <h3>Add</h3><div class="ed-add"><button class="btn small" id="ed-new">${ico("crop")}Another part of the screen</button><button class="btn small" id="ed-img">${ico("image-plus")}Image or logo</button>${hidden.map(([id, n]) => `<button class="btn small" data-part="${esc(id)}">${ico("plus")}${esc(n)}</button>`).join("")}</div>
        <input type="file" id="ed-file" accept="image/png,image/jpeg,image/webp,image/svg+xml" hidden></section>
      ${l.showTitle || l.banner ? `<section><h2>${l.showTitle && l.banner ? "Title and banner" : l.banner ? "Banner" : "Title"}</h2>${l.showTitle ? `<p>The title is the name you give each video.</p>` : ""}
        ${l.banner ? `<label for="ed-btext">Text on the banner</label><input type="text" id="ed-btext" maxlength="40" placeholder="Your name or your community" value="${esc(l.bannerText)}">` : ""}
        <h3>Color</h3><div class="ed-cols">${ED_COLOURS.map((c) => `<button data-col="${c}" style="background:${c}" aria-label="${c}" aria-pressed="${l.colour.toUpperCase() === c}"></button>`).join("")}<input type="color" id="ed-col" value="${esc(l.colour)}" aria-label="Another color"></div></section>` : ""}
      <section><h2>Background</h2><p>Shows wherever no layer covers it.</p><div class="row"><input type="color" class="ed-bg" id="ed-bcol" value="${esc(l.back.colour)}" aria-label="Background color"><button class="btn small" id="ed-bimg">${ico("image")}${l.back.image ? "Change the image" : "Use an image"}</button>${l.back.image ? `<button class="btn small" id="ed-bdel">${ico("trash-2")}Remove the image</button>` : ""}</div><input type="file" id="ed-bfile" accept="image/png,image/jpeg,image/webp" hidden></section>`;
    $$("[data-set]", el).forEach((b) => (b.onclick = () => { if (b.dataset.to === "custom" && l.shape !== "custom") l.size = edSize(l).slice(); l[b.dataset.set] = b.dataset.to; ed.sel = null;
      renamed(); changed(); side(); list(); }));
    $$("[data-lay]", el).forEach((b) => (b.onclick = () => {
      l.layouts[key] = b.dataset.lay; ed.sel = null;
      if (b.dataset.lay === "side" && !["feed", "hp", "gear"].some((id) => isOn(id))) l.off.wide = l.off.wide.filter((id) => !["feed", "hp", "gear"].includes(id));
      changed(); side();
    }));
    $$("[data-part]", el).forEach((b) => (b.onclick = () => { show(b.dataset.part, true); if (b.dataset.part === "banner") $("#ed-btext").focus(); }));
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
    on("#ed-size", "oninput", (e) => { const q = pieceNow(); if (q) { scale(q, +e.target.value / 100); keep(); } });
    on("#ed-midx", "onclick", () => { const q = pieceNow(); if (q) { move(q, { x: (1 - q.w) / 2 }); keep(); } });
    on("#ed-midy", "onclick", () => { const q = pieceNow(); if (q) { move(q, { y: (1 - q.h) / 2 }); keep(); } });
    on("#ed-btext", "oninput", (e) => { l.bannerText = e.target.value; changed(); });
    on("#ed-new", "onclick", () => { ed.cutting = { id: null, crop: null }; layout(); side(); });
    on("#ed-recut", "onclick", () => { ed.cutting = { id: p.id, crop: p.crop }; layout(); side(); });
    on("#ed-del", "onclick", () => { l.extra = l.extra.filter((x) => x.id !== p.id); l.images = l.images.filter((x) => x.id !== p.id); for (const k in l.own) l.own[k] = l.own[k].filter((o) => o.id !== p.id); ed.sel = null; changed(); side(); });
    on("#ed-img", "onclick", () => $("#ed-file").click());
    on("#ed-file", "onchange", async (e) => { const i = await readImage(e.target.files[0], 1024, "image/png"); if (!i) return; const id = "img" + Date.now(); l.images.push({ id, ...i }); ed.sel = id; changed(); side(); });
    on("#ed-bimg", "onclick", () => $("#ed-bfile").click());
    on("#ed-bfile", "onchange", async (e) => { const i = await readImage(e.target.files[0], 1920, "image/jpeg"); if (!i) return; l.back.image = i; changed(); side(); });
    on("#ed-bdel", "onclick", () => { l.back.image = null; changed(); side(); });
    on("#lay-name", "oninput", (e) => { item.name = e.target.value.trim() || "My layout"; const b = $("#lay-list [aria-pressed=true]"); if (b) { $("b", b).textContent = item.name; $("small", b).textContent = layShape(item); } keepLayouts(); });
    on("#lay-copy", "onclick", () => { if (waiting) commit(); add(`${item.name} copy`.slice(0, 27), copyLook(l), item); });
    on("#lay-del", "onclick", () => {
      if (waiting) commit();
      const all = edStore.layouts, at = all.indexOf(item), gone = item;
      all.splice(at, 1); keepLayouts(); open(all[Math.min(at, all.length - 1)]);
      toast(`${esc(gone.name)} is deleted. <button class="btn small primary" id="lay-back">${ico("undo-2")}Undo</button>`, 10000);
      $("#lay-back").onclick = () => { $("#toast").hidden = true; edStore.layouts.splice(at, 0, gone); keepLayouts(); if (canvas.isConnected) open(gone); };
    });
  }
  // Kept small enough to remember; a PNG stays see-through.
  async function readImage(file, most, type) {
    if (!file) return null;
    const url = URL.createObjectURL(file), i = new Image(); i.src = url;
    try { await i.decode(); } catch { toast("That image can't be opened."); URL.revokeObjectURL(url); return null; }
    const w = i.naturalWidth || 512, h = i.naturalHeight || 512, k = Math.min(1, most / Math.max(w, h)), c = document.createElement("canvas");
    c.width = Math.max(1, Math.round(w * k)); c.height = Math.max(1, Math.round(h * k));
    const g = c.getContext("2d"); g.imageSmoothingQuality = "high"; g.drawImage(i, 0, 0, c.width, c.height); URL.revokeObjectURL(url);
    const data = c.toDataURL(type, 0.88);
    await edPicture(data).decode().catch(() => {});
    return { name: file.name.replace(/\.[^.]+$/, "").slice(0, 24) || "Image", src: data, w: c.width, h: c.height };
  }

  const sizes = new ResizeObserver(() => { if (!canvas.isConnected) { sizes.disconnect(); return; } const r = stage.getBoundingClientRect(); if (box && Math.abs(r.width - box.width) > 0.5) layout(); });
  document.fonts?.load('400 40px "Gasoek One"').then(() => { paint(); thumbs(); }, () => {});
  document.onkeydown = (e) => {
    if (e.key === "Escape" && ed.cutting) { ed.cutting = null; layout(); side(); return; }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z" && !e.target.closest("input[type=text], input[type=number]")) { e.preventDefault(); undo(); }
  };
  for (const x of edStore.layouts) whenPictures(x.look, thumbs);
  shoot(); open(item); sizes.observe(stage);
}
