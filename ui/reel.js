"use strict";
// The best moments of your matches, as the app found them, and the reel beside
// them on the Highlights page: moments and clips in an order you choose, saved
// as one video.

// ------------------------------------------------------------- moments
const MOMENT_ALSO = { team_wipe: "a team wipe", winner: "the win", payback: "a payback", revives: "revives", elims: "" };
function momentName(m) {
  switch (m.kind) {
    case "team_wipe": return ["Double team wipe", "Triple team wipe"][m.wipes - 2] || "Team wipe";
    case "elims": return ["Double elim", "Triple elim"][m.count - 2] || `${m.count} elims in a row`;
    case "winner": return "Match winner";
    case "payback": return "Payback";
    case "revives": return m.count === 2 ? "Double revive" : `${m.count} revives`;
    default: return "Your bookmark";
  }
}
function momentWhy(m) {
  const secs = Math.max(1, Math.round(m.span_ms / 1000)), took = `in ${plural(secs, "second")}`;
  const why = { team_wipe: `${m.count} elims by you ${took}`, elims: `${m.count} elims ${took}${m.wipes ? `, finishing ${m.wipes > 1 ? `${m.wipes} teams` : "a team"}` : ""}`, winner: "Last elim before you won", payback: `Back at ${m.who} ${took}`, revives: `${m.count} teammates up ${took}`, marked: "You marked it" }[m.kind];
  const also = m.also.map((k) => MOMENT_ALSO[k]).filter(Boolean);
  return also.length ? `${why}, with ${also.join(" and ")}` : why;
}
const momentMs = (m) => m.to_ms - m.from_ms;
// Every moment of these matches, with the match it's from.
const momentsOf = (list) => (list || []).flatMap((s) => (s.moments || []).map((m) => ({ ...m, s })));

// A still from a video, loaded once it scrolls into view.
const stillTag = (path, ms) => `<video muted playsinline preload="none" tabindex="-1" aria-hidden="true" data-still="${esc(`${fileSrc(path)}#t=${(ms / 1000).toFixed(2)}`)}"></video>`;
function loadStills(el) {
  const seen = new IntersectionObserver((es) => es.forEach((e) => {
    if (!e.isIntersecting) return;
    seen.unobserve(e.target); e.target.preload = "metadata"; e.target.src = e.target.dataset.still;
  }), { root: document.querySelector("main"), rootMargin: "200px" });
  $$("[data-still]", el).forEach((v) => seen.observe(v));
}

// Opens a match with the moment picked in the clip tool.
function openMoment(m) {
  state.pick = { id: m.s.id, in: m.from_ms, out: m.to_ms, title: momentName(m) };
  location.hash = `#/game/${encodeURIComponent(m.s.id)}`;
}
// A moment or a saved clip on the Highlights page. Clicking it puts it in the
// reel or takes it out; watching it is a button of its own.
function pickCard(item, still, ms, name, small) {
  return `<div class="ccard pick" data-key="${esc(item?.key || "")}"><button class="pk" ${item ? 'aria-pressed="false"' : "disabled"}><span class="cc-v">${still}<i>${ms == null ? "Can't be read" : clock(ms)}</i><span class="pk-n" aria-hidden="true"></span></span>
      <span class="cc-b"><b>${esc(name)}</b>${small.map((t) => `<small>${esc(t)}</small>`).join("")}</span></button>
      <button class="pk-play" aria-label="Watch ${esc(name)}">Watch</button></div>`;
}
const momentCard = (m) => pickCard(momentItem(m), stillTag(m.path, m.still_ms), momentMs(m), momentName(m), [momentWhy(m), `${m.s.map ? mapLook(m.s.map).title + ", " : ""}${when(m.from_ms).day} ${when(m.from_ms).time}`]);
function wirePicks(el, items, watch) {
  $$(".pick", el).forEach((c, i) => {
    if (items[i]) $(".pk", c).onclick = () => toggleReel(items[i]);
    $(".pk-play", c).onclick = () => watch(i);
  });
  loadStills(el); markPicks();
}
// Which cards are in the reel, and where in it.
function markPicks() {
  const at = new Map(getReel().items.map((i, n) => [i.key, n + 1]));
  $$(".pick").forEach((c) => {
    const n = at.get(c.dataset.key), b = $(".pk", c); if (b.disabled) return;
    c.classList.toggle("in", !!n); b.setAttribute("aria-pressed", !!n); $(".pk-n", c).textContent = n || "";
  });
  const b = $("#cn-reel"); if (b) { const on = at.has(b.dataset.key); b.classList.toggle("primary", !on); b.textContent = on ? "Take out of the reel" : "Add to reel"; }
}

// A moment played on the page it's on, from the footage of its match.
async function watchMoment(m) {
  let chunks;
  try { chunks = (await invoke("get_session", { id: m.s.id })).chunks.filter((c) => c.exists && c.end_ms > m.from_ms && c.start_ms < m.to_ms); } catch (e) { toast(esc(e?.message || e)); return; }
  if (!chunks.length || !$("#clip-now")) { toast("The video of this moment is gone."); return; }
  closeClip();
  const box = $("#clip-now"), item = momentItem(m), name = momentName(m), where = m.s.map ? mapLook(m.s.map).title : "";
  box.innerHTML = `<div class="cn-v"><video playsinline></video><div class="cn-t"><button class="btn small" id="cn-play">Pause</button><input type="range" id="cn-at" min="0" max="${momentMs(m)}" value="0" aria-label="Position"><span class="ct-time" id="cn-time"></span></div></div>
    <div class="cn-b"><h2>${esc(name)}</h2><p>${esc(momentWhy(m))}.<br>${where ? esc(where) + ", " : ""}${when(m.from_ms).day} ${when(m.from_ms).time}.</p>
      <div class="row"><button class="btn" id="cn-reel" data-key="${esc(item.key)}"></button><button class="btn" id="cn-edit">Edit</button><button class="btn" id="cn-trim">Trim it in the match</button><button class="btn" id="cn-close">Close</button></div></div>`;
  const v = $("video", box), bar = $("#cn-at"), now = () => (v._c ? v._c.start_ms + v.currentTime * 1000 : m.from_ms);
  viewerSound(v);
  const seek = (ms, play) => {
    const c = chunks.find((k) => ms < k.end_ms) || chunks[chunks.length - 1], t = Math.max(0, (ms - c.start_ms) / 1000);
    if (v._c !== c) { v._c = c; v.src = fileSrc(c.path); v.addEventListener("loadedmetadata", () => { v.currentTime = t; }, { once: true }); } else v.currentTime = t;
    if (play) v.play().catch(() => {});
  };
  v.ontimeupdate = () => {
    if (v.readyState < 1 || v.seeking) return;
    const at = Math.max(0, Math.min(momentMs(m), now() - m.from_ms));
    bar.value = at; $("#cn-time").textContent = `${clock(at)} / ${clock(momentMs(m))}`;
    if (now() >= m.to_ms && !v.paused) v.pause();
  };
  v.onended = () => { const next = chunks[chunks.indexOf(v._c) + 1]; if (next) seek(next.start_ms, true); };
  v.onplay = v.onpause = () => { $("#cn-play").textContent = v.paused ? "Play" : "Pause"; };
  const flip = () => { if (!v.paused) v.pause(); else if (now() >= m.to_ms - 50 || v.ended) seek(m.from_ms, true); else v.play().catch(() => {}); };
  v.onclick = $("#cn-play").onclick = flip;
  bar.oninput = () => seek(m.from_ms + +bar.value, !v.paused);
  $("#cn-reel").onclick = () => toggleReel(item);
  $("#cn-close").onclick = closeClip;
  $("#cn-trim").onclick = () => { closeClip(); openMoment(m); };
  $("#cn-edit").onclick = () => { closeClip(); openEditor({ id: m.s.id, name, title: name, mode: m.s.mode, where, chunks, in: m.from_ms, out: m.to_ms, back: "#/highlights" }); };
  markPicks(); box.showModal(); seek(m.from_ms, true);
}
function viewerSound(v) { v.muted = viewPrefs.get("muted"); try { const n = parseFloat(localStorage.getItem("fr.volume")); if (!isNaN(n)) v.volume = n; } catch {} }

// ------------------------------------------------------------- the reel
// items: { key, id | path, mode, from, to, name, why, still, stillMs }
const REEL_KEY = "vs.reel", REEL_MOST = 8, REEL_MS = 150000;
function getReel() {
  if (!state.reel) { state.reel = { title: "", shape: "wide", art: true, layout: null, group: null, items: [] }; try { Object.assign(state.reel, JSON.parse(localStorage.getItem(REEL_KEY) || "{}")); } catch {} state.reel.items = state.reel.items.filter((i) => !i.off); }
  return state.reel;
}
const keepReel = () => { try { localStorage.setItem(REEL_KEY, JSON.stringify(state.reel)); } catch {} };
const reelMs = (list) => list.reduce((n, i) => n + i.to - i.from, 0);
const inReel = (item) => getReel().items.some((i) => i.key === item.key);
const momentItem = (m) => ({ key: `${m.s.id}@${m.from_ms}`, id: m.s.id, mode: m.s.mode, from: m.from_ms, to: m.to_ms, name: momentName(m), why: [m.s.map && mapLook(m.s.map).title, momentWhy(m)].filter(Boolean).join(", "), still: m.path, stillMs: m.still_ms });
// Changes what's in the reel, wherever it shows. With a note, the change can be undone.
function setReel(items, note, also = {}) {
  const r = getReel(), was = { items: r.items, title: r.title };
  Object.assign(r, { items }, also); keepReel(); paintReel();
  if (!note) return;
  toast(`${esc(note)} <button class="btn small primary" id="rl-undo">Undo</button>`);
  $("#rl-undo").onclick = () => { $("#toast").hidden = true; Object.assign(r, was); if ($("#rl-title")) $("#rl-title").value = r.title; keepReel(); paintReel(); };
}
function toggleReel(item) {
  const { items } = getReel();
  setReel(inReel(item) ? items.filter((i) => i.key !== item.key) : [...items, item]);
}
// From a page where the reel doesn't show.
function addToReel(item) {
  const had = inReel(item);
  if (!had) setReel([...getReel().items, item]);
  toast(`${had ? "It's already in" : "Added to"} your reel. <a class="btn small primary" href="#/highlights">See the reel</a>`);
}
// A saved clip was renamed (to) or deleted.
function reelClip(path, to) {
  const { items } = getReel(); if (!items.some((i) => i.path === path)) return;
  setReel(items.flatMap((i) => (i.path !== path ? [i] : to ? [{ ...i, key: to.path, path: to.path, still: to.path, name: to.title }] : [])));
}
// The best moments of a play session, in the order they happened.
function bestOf(list) {
  let ms = 0;
  return momentsOf(list).sort((a, b) => b.score - a.score).filter((m, i) => i < 3 * REEL_MOST && ms + momentMs(m) <= REEL_MS && (ms += momentMs(m))).slice(0, REEL_MOST).sort((a, b) => a.from_ms - b.from_ms);
}
function openReelOf(list, name) {
  const items = bestOf(list).map(momentItem), was = getReel().items, same = was.length === items.length && items.every((i) => inReel(i));
  if (!same) setReel(items, was.length ? "Your reel now has the best moments." : "", { title: name });
  if ($("#rl-title")) $("#rl-title").value = getReel().title;
  if (!$("#clips-page")) location.hash = "#/highlights";
}

function reelLabel() { const x = state.exporting; return x?.id === "reel" ? `Saving ${Math.round(x.p * 100)}%` : "Make one video"; }
function reelSaving() {
  const b = $("#rl-save"); if (!b) return;
  b.textContent = reelLabel(); b.disabled = !!state.exporting || !getReel().items.length;
  $("#rl-stop").hidden = state.exporting?.id !== "reel";
}
// The reel beside the highlights.
const reelPanel = () => `<aside class="rl" aria-label="Your reel"><div class="rl-h"><h2>Your reel</h2><span id="rl-sum"></span><button class="btn small" id="rl-clear">Clear</button></div>
    <div class="rl-list" id="rl-list" role="list"></div>
    <div class="rl-f"><details id="rl-look"><summary><b>Name and look</b><span id="rl-now"></span></summary><div class="ed-side"><label for="rl-title">Name</label><input type="text" id="rl-title" maxlength="60" placeholder="Reel">
        <h3>Layout</h3><div class="ed-seg" id="rl-layout"></div><p id="rl-note"></p>
        <h3>Shape</h3><div class="ed-seg" id="rl-shape"></div>
        <label class="rl-check"><input type="checkbox" id="rl-extras"> Banner and images</label></div></details>
      <div class="row"><button class="btn primary" id="rl-save"></button><button class="btn" id="rl-stop" hidden>Stop saving</button></div></div></aside>`;
async function wireReel() {
  await edOpened;
  const r = getReel(); if (!$("#rl-list")) return;
  $("#rl-title").value = r.title; $("#rl-extras").checked = r.art;
  const shape = () => {
    const l = reelLook(), shapes = ["wide", "tall", "square", "post"].map((k) => [k, ED_SHAPES[k].name]).concat(l.shape === "custom" ? [["custom", l.size.join(" x ")]] : []);
    if (!shapes.some(([k]) => k === r.shape)) r.shape = "wide";
    $("#rl-layout").innerHTML = [["", "Last used"], ...edStore.layouts.map((x) => [x.name, x.name])].map(([k, n]) => `<button data-to="${esc(k)}" aria-pressed="${k === reelLayout()}">${esc(n)}</button>`).join("");
    $("#rl-note").textContent = edStore.layouts.length ? "" : "The one from your last edited clip. Layouts you save in the clip editor show here.";
    $("#rl-shape").innerHTML = shapes.map(([k, n]) => `<button data-to="${k}" aria-pressed="${k === r.shape}">${n}</button>`).join("");
    $$("#rl-shape button").forEach((b) => (b.onclick = () => { r.shape = b.dataset.to; keepReel(); shape(); $("#rl-shape [aria-pressed=true]").focus(); }));
    // A layout brings its shape along.
    $$("#rl-layout button").forEach((b) => (b.onclick = () => { r.layout = b.dataset.to; r.shape = reelLook().shape; keepReel(); shape(); $("#rl-layout [aria-pressed=true]").focus(); }));
    $("#rl-now").textContent = [reelLayout(), shapes.find(([k]) => k === r.shape)[1]].filter(Boolean).join(", ");
    $(".rl-check").hidden = !l.banner && !l.images.length;
  };
  if (r.layout == null && edStore.first) { r.layout = edStore.first; r.shape = reelLook().shape; keepReel(); }
  $("#rl-title").oninput = (e) => { r.title = e.target.value; keepReel(); };
  $("#rl-extras").onchange = (e) => { r.art = e.target.checked; keepReel(); };
  $("#rl-clear").onclick = () => setReel([], "Reel cleared.");
  $("#rl-save").onclick = saveReel;
  $("#rl-stop").onclick = () => invoke("cancel_export").catch(() => {});
  shape(); paintReel();
}
function paintReel(focus) {
  markPicks();
  const el = $("#rl-list"); if (!el) return;
  const { items } = getReel(), top = el.scrollTop, more = items.length > (el._n ?? items.length); el._n = items.length;
  $("#rl-sum").textContent = items.length ? `${plural(items.length, "clip")}, ${clock(reelMs(items))}` : "";
  $("#rl-clear").hidden = !items.length;
  el.innerHTML = items.map((i, n) => `<div class="rl-row" role="listitem" tabindex="0" data-n="${n}" aria-label="${n + 1}, ${esc(i.name)}. Up and down arrows move it, Delete takes it out"><span class="rl-i">${n + 1}</span><span class="cc-v">${stillTag(i.still, i.stillMs)}</span>
      <div class="rl-n"><b>${esc(i.name)}</b><small title="${esc(i.why)}">${clock(i.to - i.from)}, ${esc(i.why)}</small></div><button class="rl-x" aria-label="Take ${esc(i.name)} out of the reel" title="Take out">✕</button></div>`).join("")
    || `<p class="rl-none">Click the clips you want and they line up here. Drag them to change the order.</p>`;
  const moved = (from, to) => { const list = [...items]; list.splice(to, 0, ...list.splice(from, 1)); setReel(list); paintReel(to); };
  const out = (n) => { setReel(items.filter((_, k) => k !== n), `${items[n].name} is out of the reel.`); };
  $$(".rl-row", el).forEach((row, n) => {
    $(".rl-x", row).onclick = () => { out(n); ($(`[data-n="${Math.min(n, items.length - 2)}"]`, el) || $("#rl-save")).focus(); };
    row.onkeydown = (e) => {
      if (e.target !== row) return;
      const to = n + ({ ArrowUp: -1, ArrowDown: 1 }[e.key] || 0);
      if (e.key === "Delete" || e.key === "Backspace") $(".rl-x", row).click();
      else if (to === n) return;
      else if (to >= 0 && to < items.length) moved(n, to);
      e.preventDefault();
    };
    dragRow(el, row, n, moved);
  });
  el.scrollTop = more ? el.scrollHeight : top;
  if (focus != null) $(`[data-n="${focus}"]`, el)?.focus();
  loadStills(el); reelSaving();
}
// Dragging a row up or down; the others make room. It's done with the pointer
// because the app's window keeps the browser's own drag and drop to itself.
function dragRow(el, row, n, moved) {
  row.onpointerdown = (e) => {
    if (e.button || e.target.closest("button")) return;
    const rows = $$(".rl-row", el), mids = rows.map((x) => x.offsetTop + x.offsetHeight / 2), step = rows.length > 1 ? rows[1].offsetTop - rows[0].offsetTop : 0;
    const y0 = e.clientY, top0 = el.scrollTop; let y = y0, to = n, on = false, tick = 0;
    const place = () => {
      const dy = y - y0 + el.scrollTop - top0, mid = mids[n] + dy;
      to = mids.filter((m, i) => i !== n && m < mid).length;
      row.style.transform = `translateY(${dy}px)`;
      rows.forEach((x, i) => { if (i !== n) x.style.transform = i > n && i <= to ? `translateY(${-step}px)` : i < n && i >= to ? `translateY(${step}px)` : ""; });
    };
    // Near an end of the list, it scrolls.
    const roll = () => { const b = el.getBoundingClientRect(), d = y < b.top + 30 ? -7 : y > b.bottom - 30 ? 7 : 0, room = el.scrollHeight0 - el.clientHeight; if (d) { el.scrollTop = Math.max(0, Math.min(room, el.scrollTop + d)); place(); } tick = requestAnimationFrame(roll); };
    row.setPointerCapture(e.pointerId);
    row.onpointermove = (ev) => {
      y = ev.clientY;
      if (!on) { if (Math.abs(y - y0) < 4) return; on = true; el.scrollHeight0 = el.scrollHeight; el.classList.add("moving"); row.classList.add("held"); roll(); }
      place();
    };
    const end = (keep) => { cancelAnimationFrame(tick); row.onpointermove = row.onpointerup = row.onpointercancel = null; el.classList.remove("moving"); row.classList.remove("held"); rows.forEach((x) => (x.style.transform = "")); if (on && keep && to !== n) moved(n, to); };
    row.onpointerup = () => end(true); row.onpointercancel = () => end(false);
  };
}
// The saved layout the reel uses, or "" for how the last edited clip looked.
const reelLayout = () => { const n = getReel().layout; return n && edSaved(n) ? n : ""; };
const reelLook = () => newLook(reelLayout());
async function saveReel() {
  const r = getReel(), on = r.items;
  if (state.exporting || !on.length) return;
  state.exporting = { id: "reel", clip: true, p: 0 }; reelSaving();
  try {
    // The layout is worked out for the shape of the footage: the first still that loaded knows it.
    const v = $$("#rl-list video").find((x) => x.videoWidth), [vw, vh] = v ? [v.videoWidth, v.videoHeight] : [1920, 1080];
    const look = { ...reelLook(), shape: r.shape, showTitle: false };
    if (!r.art) { look.banner = false; look.images = []; }
    await document.fonts?.load('400 40px "Gasoek One"').catch(() => {});
    // Modes lay the game's display out differently, so each kind gets its own drawing.
    const huds = [...new Set(on.map((i) => hudOf(i.mode)))], scenes = [], pictures = [];
    for (const h of huds) {
      const ed = { title: "", look, mode: on.find((i) => hudOf(i.mode) === h).mode }, s = await edScene(ed, edFrame(ed, vw, vh));
      for (const l of s.scene.layers) if (l.kind === "picture") l.index += pictures.length;
      scenes.push(s.scene); pictures.push(...s.pictures);
    }
    await invoke("render_reel", { items: on.map((i) => ({ id: i.id || null, path: i.path || null, from_ms: Math.round(i.from), to_ms: Math.round(i.to), scene: huds.indexOf(hudOf(i.mode)) })), title: r.title.trim() || "Reel", scenes, pictures });
  } catch (e) { state.exporting = null; reelSaving(); toast(esc(e?.message || e)); }
}
