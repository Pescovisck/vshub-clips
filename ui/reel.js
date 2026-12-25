"use strict";
// The best moments of your matches, as the app found them, and the reel:
// moments and clips in an order you choose, saved as one video.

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
function momentCards(list) {
  return list.map((m, i) => `<div class="ccard mo"><button class="mo-open" data-moment="${i}" aria-label="${esc(momentName(m))}, open the match there"><span class="cc-v">${stillTag(m.path, m.still_ms)}<i>${clock(momentMs(m))}</i></span>
      <span class="cc-b"><b>${esc(momentName(m))}</b><small>${esc(momentWhy(m))}</small><small>${m.s.map ? esc(mapLook(m.s.map).title) + ", " : ""}${when(m.from_ms).day} ${when(m.from_ms).time}</small></span></button>
      <button class="btn small mo-reel" data-mreel="${i}">${inReel(momentItem(m)) ? "In the reel" : "Add to reel"}</button></div>`).join("");
}
function wireMoments(el, list) {
  $$("[data-moment]", el).forEach((b) => (b.onclick = () => openMoment(list[+b.dataset.moment])));
  $$("[data-mreel]", el).forEach((b) => (b.onclick = () => { addToReel(momentItem(list[+b.dataset.mreel])); b.textContent = "In the reel"; }));
  loadStills(el);
}

// ------------------------------------------------------------- the reel
// items: { key, id | path, mode, from, to, name, why, still, stillMs, off }
const REEL_KEY = "vs.reel", REEL_MOST = 8, REEL_MS = 150000;
function getReel() {
  if (!state.reel) { state.reel = { title: "", shape: "wide", art: true, layout: null, group: null, items: [] }; try { Object.assign(state.reel, JSON.parse(localStorage.getItem(REEL_KEY) || "{}")); } catch {} }
  return state.reel;
}
const keepReel = () => { try { localStorage.setItem(REEL_KEY, JSON.stringify(state.reel)); } catch {} };
const reelOn = () => getReel().items.filter((i) => !i.off);
const reelMs = (list) => list.reduce((n, i) => n + i.to - i.from, 0);
const inReel = (item) => getReel().items.some((i) => i.key === item.key);
const momentItem = (m) => ({ key: `${m.s.id}@${m.from_ms}`, id: m.s.id, mode: m.s.mode, from: m.from_ms, to: m.to_ms, name: momentName(m), why: [m.s.map && mapLook(m.s.map).title, momentWhy(m)].filter(Boolean).join(", "), still: m.path, stillMs: m.still_ms });
function addToReel(item) {
  const r = getReel();
  if (inReel(item)) { toast(`It's already in your reel. <a class="btn small primary" href="#/reel">Open the reel</a>`); return; }
  r.items.push(item); r.touched = true; keepReel();
  toast(`Added to your reel. <a class="btn small primary" href="#/reel">Open the reel</a>`);
}
// The best moments of a play session, in the order they happened.
function bestOf(list) {
  let ms = 0;
  return momentsOf(list).sort((a, b) => b.score - a.score).filter((m, i) => i < 3 * REEL_MOST && ms + momentMs(m) <= REEL_MS && (ms += momentMs(m))).slice(0, REEL_MOST).sort((a, b) => a.from_ms - b.from_ms);
}
function openReelOf(list, name) {
  const r = getReel(), group = list[list.length - 1].id + ":" + list.length;
  if (r.group !== group && (!r.touched || !r.items.length || confirm("Start a new reel? The one you were putting together will be cleared."))) {
    Object.assign(r, { group, touched: false, title: name, items: bestOf(list).map(momentItem) }); keepReel();
  }
  location.hash = "#/reel";
}

function reelLabel() { const x = state.exporting; return x?.id === "reel" ? `Saving ${Math.round(x.p * 100)}%` : "Make one video"; }
function reelSaving() {
  const b = $("#rl-save"); if (!b) return;
  b.textContent = reelLabel(); b.disabled = !!state.exporting || !reelOn().length;
  $("#rl-stop").hidden = state.exporting?.id !== "reel";
}
async function renderReel() {
  await edOpened;
  const r = getReel();
  setPage(`<div class="page wide" id="reel">
    <div class="ed-h"><div><h1>Your reel</h1><p id="rl-sum"></p></div><button class="btn" id="rl-stop" hidden>Stop saving</button><button class="btn primary" id="rl-save"></button></div>
    <div class="ed"><section class="rl-list" id="rl-list" aria-label="Clips in the reel"></section>
      <aside class="ed-side"><section><h2>The video</h2><label for="rl-title">Name</label><input type="text" id="rl-title" maxlength="60" placeholder="Reel" value="${esc(r.title)}">
        <h3>Layout</h3><div class="ed-seg" id="rl-layout"></div><p id="rl-note"></p>
        <h3>Shape</h3><div class="ed-seg" id="rl-shape"></div>
        <label class="rl-check"><input type="checkbox" id="rl-extras" ${r.art ? "checked" : ""}> Banner and images</label></section></aside></div></div>`);
  const shape = () => {
    const l = reelLook(), shapes = ["wide", "tall", "square", "post"].map((k) => [k, ED_SHAPES[k].name]).concat(l.shape === "custom" ? [["custom", l.size.join(" x ")]] : []);
    if (!shapes.some(([k]) => k === r.shape)) r.shape = "wide";
    $("#rl-layout").innerHTML = [["", "Last used"], ...edStore.layouts.map((x) => [x.name, x.name])].map(([k, n]) => `<button data-to="${esc(k)}" aria-pressed="${k === reelLayout()}">${esc(n)}</button>`).join("");
    $("#rl-note").textContent = edStore.layouts.length ? "" : "The one from your last edited clip. Layouts you save in the clip editor show here.";
    $("#rl-shape").innerHTML = shapes.map(([k, n]) => `<button data-to="${k}" aria-pressed="${k === r.shape}">${n}</button>`).join("");
    $$("#rl-shape button").forEach((b) => (b.onclick = () => { r.shape = b.dataset.to; keepReel(); shape(); $("#rl-shape [aria-pressed=true]").focus(); }));
    // A layout brings its shape along.
    $$("#rl-layout button").forEach((b) => (b.onclick = () => { r.layout = b.dataset.to; r.shape = reelLook().shape; keepReel(); shape(); $("#rl-layout [aria-pressed=true]").focus(); }));
    $(".rl-check").hidden = !l.banner && !l.images.length;
  };
  if (r.layout == null && edStore.first) { r.layout = edStore.first; r.shape = reelLook().shape; keepReel(); }
  $("#rl-title").oninput = (e) => { r.title = e.target.value; keepReel(); };
  $("#rl-extras").onchange = (e) => { r.art = e.target.checked; keepReel(); };
  $("#rl-save").onclick = saveReel;
  $("#rl-stop").onclick = () => invoke("cancel_export").catch(() => {});
  shape(); paintReel();
}
function paintReel(focus) {
  const el = $("#rl-list"); if (!el) return;
  const r = getReel(), on = reelOn();
  $("#rl-sum").textContent = r.items.length ? `${clock(reelMs(on))} from ${plural(on.length, "clip")}. Reorder them or leave some out.` : "";
  el.innerHTML = r.items.map((i, n) => `<div class="rl-row${i.off ? " off" : ""}"><span class="cc-v">${stillTag(i.still, i.stillMs)}</span>
      <div class="rl-n"><b>${esc(i.name)}</b><small>${esc(i.why)}</small></div><span class="ct-time">${clock(i.to - i.from)}</span>
      <span class="row"><button class="btn small" data-act="up" data-n="${n}" aria-label="Move ${esc(i.name)} up" ${n ? "" : "disabled"}>Up</button><button class="btn small" data-act="down" data-n="${n}" aria-label="Move ${esc(i.name)} down" ${n < r.items.length - 1 ? "" : "disabled"}>Down</button>
      <button class="btn small" data-act="off" data-n="${n}">${i.off ? "Put in" : "Leave out"}</button><button class="btn small" data-act="del" data-n="${n}" aria-label="Remove ${esc(i.name)}">Remove</button></span></div>`).join("")
    || `<div class="soon"><p>Your reel is empty. Add your best moments or your saved clips to it.</p><div class="row"><a class="btn primary" href="#/highlights">Pick some</a></div></div>`;
  $$("[data-act]", el).forEach((b) => (b.onclick = () => {
    const n = +b.dataset.n, act = b.dataset.act, list = r.items;
    let to = n;
    if (act === "off") list[n].off = !list[n].off;
    else if (act === "del") list.splice(n, 1);
    else { to = n + (act === "up" ? -1 : 1); [list[n], list[to]] = [list[to], list[n]]; }
    r.touched = true; keepReel(); paintReel([act, to]);
  }));
  if (focus) (($(`[data-act=${focus[0]}][data-n="${focus[1]}"]:not(:disabled)`, el) || $(`[data-act=off][data-n="${focus[1]}"]`, el))?.focus());
  loadStills(el); reelSaving();
}
// The saved layout the reel uses, or "" for how the last edited clip looked.
const reelLayout = () => { const n = getReel().layout; return n && edSaved(n) ? n : ""; };
const reelLook = () => newLook(reelLayout());
async function saveReel() {
  const r = getReel(), on = reelOn();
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
