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

// ------------------------------------------------------------- layouts
// Where things start out. The game: its top and height, as fractions of the
// video. Everything else: left, top and width, on a 324x576 (or 704x396) sheet.
const ED_SHAPES = { tall: { w: 1080, h: 1920, sheet: [324, 576] }, wide: { w: 1920, h: 1080, sheet: [704, 396] } };
const ED_LAYOUTS = {
  mid: { name: "Action in the middle", game: [104 / 576, 296 / 576], title: [72, 8, 180], score: [10, 50, 52], bar: [10, 50, 148], timer: [91, 62, 44], feed: [164, 50, 150], hp: [10, 410, 180], gear: [196, 408, 118], team: [10, 466, 150], image: [246, 472, 58] },
  fill: { name: "Fill the screen", game: [0, 1], title: [62, 14, 200], score: [10, 66, 84], bar: [10, 66, 160], timer: [112, 66, 44], feed: [176, 66, 138], team: [10, 408, 150], hp: [10, 480, 176], gear: [196, 468, 118], image: [254, 126, 60] },
  whole: { name: "Whole view", game: [196 / 576, 182 / 576], title: [62, 14, 200], score: [10, 66, 118], bar: [10, 66, 140], feed: [156, 70, 158], timer: [205, 136, 60], hp: [12, 388, 190], gear: [210, 388, 104], team: [12, 448, 190], image: [226, 452, 72] },
  wide: { name: "Wide", game: [0, 1], title: [236, 300, 232], image: [630, 30, 50] },
};
const ED_BACK = [13, 13, 13], ED_COLOURS = ["#3822FF", "#22FF98", "#FFE600", "#FF5722", "#FFFFFF"];
const ED_KEY = "vs.editor", BANNER_H = 0.07, ED_MIN_W = 0.06;

// White or black, whichever reads on the colour.
function inkOn(hex) {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
  return 0.299 * r + 0.587 * g + 0.114 * b > 140 ? "#0D0D0D" : "#FFFFFF";
}

// ------------------------------------------------------------- the edit itself
// The look carries over to the next clip; the title doesn't.
function newLook() {
  const look = { shape: "tall", layout: "mid", pan: 50, colour: ED_COLOURS[0], showTitle: true, banner: false, bannerText: "", off: ["score", "team", "timer"], pos: {}, crops: {}, extra: [], images: [] };
  try { Object.assign(look, JSON.parse(localStorage.getItem(ED_KEY) || "{}")); } catch {}
  return look;
}
function keepLook(ed) {
  try { localStorage.setItem(ED_KEY, JSON.stringify(ed.look)); }
  catch { if (!ed.told) { ed.told = true; toast("Your images are too big to remember for the next clip. This one still saves fine."); } }
}

// Opens the editor on part of a match, or on a saved clip.
// src: { id | path, title, mode, chunks, in, out, back }
function openEditor(src) {
  state.edit = { ...src, look: newLook(), sel: null, cutting: null };
  location.hash = "#/edit";
}

// The video as numbers: size, where the game goes, and every piece on top, from back
// to front. x and w are fractions of the width, y and h of the height.
function edFrame(ed, vw, vh) {
  const { look } = ed, aspect = vw / vh, wide = look.shape === "wide", lay = wide ? "wide" : look.layout;
  const shape = ED_SHAPES[look.shape], W = shape.w, H = shape.h, L = ED_LAYOUTS[lay];
  const [gy, gh] = L.game, place = { x: 0, y: gy, w: 1, h: gh };
  // As much of the picture as fits the game's place, without stretching it.
  const want = W / (gh * H);
  let crop = { x: 0, y: 0, w: 1, h: 1 };
  if (lay === "whole") { place.h = Math.min(1, W / aspect / H); place.y = Math.max(0, Math.min(1 - place.h, gy + gh / 2 - place.h / 2)); }
  else if (want < aspect) { crop.w = want / aspect; crop.x = (1 - crop.w) * (look.pan / 100); }
  else { crop.h = aspect / want; crop.y = (1 - crop.h) / 2; }
  const start = ([x, y, w]) => ({ x: x / shape.sheet[0], y: y / shape.sheet[1], w: w / shape.sheet[0] });
  const at = (id, tall, from = L[id]) => {
    const p = look.pos[`${lay}.${id}`] || start(from);
    return { ...p, h: (p.w * W * tall) / H };
  };
  const pieces = [], hud = hudOf(ed.mode);
  const cut = (id, name, c, from) => pieces.push({ id, name, kind: "cut", crop: c, ...at(id, (c.h * vh) / (c.w * vw), from) });
  // A video that was made vertical already has no display to cut out.
  if (!wide && aspect > 1.2) for (const id in HUD_PARTS) if (hudHas(hud, id) && !look.off.includes(id)) cut(id, HUD_PARTS[id].name, look.crops[`${hud}.${id}`] || hudCrop(id, aspect, hud), id === "team" && hud === "sides" ? [L[id][0], L[id][1], L[id][2] * 0.75] : undefined);
  for (const e of look.extra) if (!look.off.includes(e.id)) cut(e.id, e.name, e.crop, [0.3 * shape.sheet[0], 0.4 * shape.sheet[1], 0.4 * shape.sheet[0]]);
  for (const m of look.images) if (!look.off.includes(m.id)) pieces.push({ id: m.id, name: m.name, kind: "image", src: m.src, ...at(m.id, m.h / m.w, L.image) });
  if (look.showTitle && ed.title.trim()) pieces.push({ id: "title", name: "Title", kind: "title", ...at("title", 0.2) });
  if (look.banner) pieces.push({ id: "banner", name: "Banner", kind: "banner", fixed: true, x: 0, y: 1 - (wide ? 0.09 : BANNER_H), w: 1, h: wide ? 0.09 : BANNER_H });
  return { W, H, lay, crop, place, pieces, canPan: want < aspect && lay !== "whole" };
}

const VSHUB_MARK = () => $(".brand svg path") && $$(".brand svg path").map((p) => new Path2D(p.getAttribute("d")));

// Draws a title or a banner w by h pixels big at the canvas's origin.
function edDrawText(g, kind, ed, w, h) {
  const { colour } = ed.look, ink = inkOn(colour), text = kind === "title" ? ed.title.trim() : ed.look.bannerText.trim();
  const slant = kind === "title" ? h * 0.14 : 0;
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

function edDraw(g, v, ed, f, w, h) {
  g.fillStyle = `rgb(${ED_BACK})`; g.fillRect(0, 0, w, h);
  const video = (c, p) => g.drawImage(v, c.x * v.videoWidth, c.y * v.videoHeight, c.w * v.videoWidth, c.h * v.videoHeight, p.x * w, p.y * h, p.w * w, p.h * h);
  video(f.crop, f.place);
  for (const p of f.pieces) {
    if (p.kind === "cut") video(p.crop, p);
    else if (p.kind === "image") { const i = edPicture(p.src); if (i.complete && i.naturalWidth) g.drawImage(i, p.x * w, p.y * h, p.w * w, p.h * h); }
    else { g.save(); g.translate(p.x * w, p.y * h); edDrawText(g, p.kind, ed, p.w * w, p.h * h); g.restore(); }
  }
}

const base64 = (blob) => new Promise((ok, no) => { const r = new FileReader(); r.onload = () => ok(r.result.split(",")[1]); r.onerror = no; r.readAsDataURL(blob); });

// The same picture for the app to draw: layers from back to front, with the
// title, banner and images as pictures at their final size.
async function edScene(ed, f) {
  const box = ({ x, y, w, h }) => ({ x, y, w, h });
  const layers = [{ kind: "video", crop: f.crop, place: f.place }], pictures = [];
  for (const p of f.pieces) {
    if (p.kind === "cut") { layers.push({ kind: "video", crop: p.crop, place: box(p) }); continue; }
    const c = document.createElement("canvas"), g = c.getContext("2d");
    c.width = Math.max(1, Math.round(p.w * f.W)); c.height = Math.max(1, Math.round(p.h * f.H));
    if (p.kind === "image") { const i = edPicture(p.src); await i.decode(); g.imageSmoothingQuality = "high"; g.drawImage(i, 0, 0, c.width, c.height); }
    else edDrawText(g, p.kind, ed, c.width, c.height);
    layers.push({ kind: "picture", index: pictures.length, place: box(p) });
    pictures.push(await base64(await new Promise((ok) => c.toBlob(ok, "image/png"))));
  }
  return { scene: { width: f.W, height: f.H, background: ED_BACK, layers }, pictures };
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
  // Moves or resizes a piece. It stays partly in the picture.
  function move(p, to) {
    const n = { x: to.x ?? p.x, y: to.y ?? p.y, w: Math.max(ED_MIN_W, Math.min(1.5, to.w ?? p.w)) }, h = (p.h / p.w) * n.w;
    n.x = Math.max(0.04 - n.w, Math.min(0.96, n.x)); n.y = Math.max(0.03 - h, Math.min(0.97, n.y));
    ed.look.pos[`${frame.lay}.${p.id}`] = n;
    frame = edFrame(ed, v.videoWidth, v.videoHeight);
    const el = $(`[data-piece="${p.id}"]`, over), now = pieceNow();
    if (el && now) put(el, now);
    const size = $("#ed-size"); if (size && now) size.value = Math.round(now.w * 100);
    paint();
  }
  function select(id) {
    if (ed.sel === id) return;
    ed.sel = id; $$("[data-piece]", over).forEach((b) => b.classList.toggle("on", b.dataset.piece === id)); side();
  }
  function handles() {
    if (ed.cutting) { cutter(); return; }
    over.innerHTML = frame.pieces.map((p) => `<button data-piece="${esc(p.id)}" class="${ed.sel === p.id ? "on" : ""}${p.fixed ? " fixed" : ""}" aria-label="${esc(p.name)}${p.fixed ? "" : ". Drag it, or use the arrow keys to move it"}">${p.fixed ? "" : "<i></i>"}</button>`).join("");
    $$("[data-piece]", over).forEach((b, i) => {
      const id = frame.pieces[i].id; put(b, frame.pieces[i]);
      b.onfocus = () => select(id);
      if (frame.pieces[i].fixed) return;
      let held = null;
      b.onpointerdown = (e) => { e.preventDefault(); b.focus({ preventScroll: true }); select(id); box = stage.getBoundingClientRect(); held = { p: pieceNow(), x: e.clientX, y: e.clientY, size: e.target.tagName === "I" }; b.setPointerCapture(e.pointerId); };
      b.onpointermove = (e) => {
        if (!held) return;
        const dx = (e.clientX - held.x) / box.width, dy = (e.clientY - held.y) / box.height, p = held.p;
        if (held.size) { move(p, { w: p.w + dx }); return; }
        // Catches on the middle.
        let x = p.x + dx; if (Math.abs(x + p.w / 2 - 0.5) < 0.012) x = 0.5 - p.w / 2;
        move(p, { x, y: p.y + dy });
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
    else l.off = on ? l.off.filter((x) => x !== id) : [...l.off, id];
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
        else { const n = "cut" + Date.now(); l.extra.push({ id: n, name: `Your cut ${l.extra.length + 1}`, crop }); ed.sel = n; }
        done();
      };
      return;
    }
    const wide = l.shape === "wide", p = pieceNow();
    const isOn = (id) => (id === "title" ? l.showTitle : id === "banner" ? l.banner : !l.off.includes(id));
    const parts = [...(wide ? [] : Object.entries(HUD_PARTS).filter(([id]) => hudHas(hud, id) && !(v.videoWidth && v.videoWidth / v.videoHeight <= 1.2)).map(([id, h]) => [id, h.name])), ...l.extra.map((e) => [e.id, e.name]), ...l.images.map((m) => [m.id, m.name]), ["title", "Title"], ["banner", "Banner"]];
    const own = p && (l.extra.some((e) => e.id === p.id) || p.kind === "image");
    el.innerHTML = `<section><h2>Shape</h2>${seg("shape", [["tall", "Vertical 9:16"], ["wide", "Wide 16:9"]])}
        ${wide ? "" : `<h3>Layout</h3>${seg("layout", ["mid", "fill", "whole"].map((k) => [k, ED_LAYOUTS[k].name]))}`}
        ${frame?.canPan ? `<label for="ed-pan">Which part of the action</label><input type="range" id="ed-pan" min="0" max="100" value="${l.pan}">` : ""}</section>
      <section><h2>On top of the video</h2><p>${wide ? "The game's own display is already in the picture." : "Cut out of your recording. Drag a piece to move it, or its corner to resize it."}</p>
        <div class="ed-parts">${parts.map(([id, n]) => `<button data-part="${esc(id)}" aria-pressed="${isOn(id)}" class="${ed.sel === id && isOn(id) ? "on" : ""}"><i></i><span>${esc(n)}</span></button>`).join("")}</div>
        <div class="row"><button class="btn small" id="ed-new">Cut out another part</button><button class="btn small" id="ed-img">Add an image</button><input type="file" id="ed-file" accept="image/png,image/jpeg,image/webp,image/svg+xml" hidden></div>
        ${p && !p.fixed ? `<label for="ed-size">Size of ${esc(p.name)}</label><input type="range" id="ed-size" min="${ED_MIN_W * 100}" max="100" value="${Math.round(p.w * 100)}"><div class="row">${p.kind === "cut" ? `<button class="btn small" id="ed-recut">Change what it shows</button>` : ""}${own ? `<button class="btn small" id="ed-del">Remove</button>` : `<button class="btn small" id="ed-reset">Put it back</button>`}</div>` : ""}</section>
      <section><h2>Title and banner</h2><label for="ed-title">Title</label><input type="text" id="ed-title" maxlength="40" value="${esc(ed.title)}">
        ${l.banner ? `<label for="ed-btext">Banner</label><input type="text" id="ed-btext" maxlength="40" placeholder="Your name or your community" value="${esc(l.bannerText)}">` : ""}
        <h3>Color</h3><div class="ed-cols">${ED_COLOURS.map((c) => `<button data-col="${c}" style="background:${c}" aria-label="${c}" aria-pressed="${l.colour.toUpperCase() === c}"></button>`).join("")}<input type="color" id="ed-col" value="${esc(l.colour)}" aria-label="Another color"></div></section>`;
    $$("[data-set]", el).forEach((b) => (b.onclick = () => { l[b.dataset.set] = b.dataset.to; ed.sel = null; changed(); side(); }));
    $$("[data-part]", el).forEach((b) => (b.onclick = () => show(b.dataset.part, !isOn(b.dataset.part))));
    $$("[data-col]", el).forEach((b) => (b.onclick = () => { l.colour = b.dataset.col; changed(); side(); }));
    const on = (sel, ev, f) => { const x = $(sel, el); if (x) x[ev] = f; };
    on("#ed-col", "oninput", (e) => { l.colour = e.target.value; changed(); });
    on("#ed-pan", "oninput", (e) => { l.pan = +e.target.value; changed(); });
    on("#ed-size", "oninput", (e) => { const q = pieceNow(); if (q) { move(q, { w: +e.target.value / 100 }); keepLook(ed); } });
    on("#ed-title", "oninput", (e) => { ed.title = e.target.value; changed(); });
    on("#ed-btext", "oninput", (e) => { l.bannerText = e.target.value; changed(); });
    on("#ed-new", "onclick", () => { v.pause(); ed.cutting = { id: null, crop: null }; layout(); side(); });
    on("#ed-recut", "onclick", () => { v.pause(); ed.cutting = { id: p.id, crop: p.crop }; layout(); side(); });
    on("#ed-reset", "onclick", () => { delete l.pos[`${frame.lay}.${p.id}`]; delete l.crops[`${hud}.${p.id}`]; changed(); side(); });
    on("#ed-del", "onclick", () => { l.extra = l.extra.filter((x) => x.id !== p.id); l.images = l.images.filter((x) => x.id !== p.id); for (const k in l.pos) if (k.endsWith("." + p.id)) delete l.pos[k]; ed.sel = null; changed(); side(); });
    on("#ed-img", "onclick", () => $("#ed-file").click());
    on("#ed-file", "onchange", (e) => addImage(e.target.files[0]));
  }
  // Kept small enough to remember, and as a PNG so it stays see-through.
  async function addImage(file) {
    if (!file) return;
    const url = URL.createObjectURL(file), i = new Image(); i.src = url;
    try { await i.decode(); } catch { toast("That image can't be opened."); URL.revokeObjectURL(url); return; }
    const w = i.naturalWidth || 512, h = i.naturalHeight || 512, k = Math.min(1, 1024 / Math.max(w, h)), c = document.createElement("canvas");
    c.width = Math.max(1, Math.round(w * k)); c.height = Math.max(1, Math.round(h * k));
    c.getContext("2d").drawImage(i, 0, 0, c.width, c.height); URL.revokeObjectURL(url);
    const src = c.toDataURL("image/png"), id = "img" + Date.now();
    edPicture(src).onload = paint;
    ed.look.images.push({ id, name: file.name.replace(/\.[^.]+$/, "").slice(0, 24) || "Image", src, w: c.width, h: c.height });
    ed.sel = id; changed(); side();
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
  ed.look.images.forEach((m) => { edPicture(m.src).onload = paint; });
  document.onkeydown = (e) => {
    if (e.target.closest("input:not([type=range]), textarea, select") || e.ctrlKey || e.altKey || e.metaKey) return;
    if (e.key === "Escape" && ed.cutting) { ed.cutting = null; layout(); side(); }
    else if (e.key === " " && !e.target.closest("button:not([data-piece])")) { e.preventDefault(); toggle(); }
    else if (e.key === "i" || e.key === "I") setEnd("in");
    else if (e.key === "o" || e.key === "O") setEnd("out");
  };
  side(); span0(); edSaving(); footage.seek(ed.in, false);
}
