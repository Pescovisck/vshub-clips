"use strict";
// The best moments of your matches, as the app found them, and the reel beside
// them on the Highlights page: moments and clips in an order you choose, made
// into one video with one of your layouts. A clip's start and end are changed
// here too.

// ------------------------------------------------------------- moments
const MOMENT_ALSO = { team_wipe: "a team wipe", winner: "the win", payback: "a payback", revives: "revives", elims: "", laugh: "a laugh", shout: "a shout" };
function momentName(m) {
  switch (m.kind) {
    case "team_wipe": return tr(["Double team wipe", "Triple team wipe"][m.wipes - 2] || "Team wipe");
    case "elims": return m.count === 2 ? tr("Double elim") : m.count === 3 ? tr("Triple elim") : tr("{n} elims in a row", { n: m.count });
    case "winner": return tr("Match winner");
    case "payback": return tr("Payback");
    case "revives": return m.count === 2 ? tr("Double revive") : tr("{n} revives", { n: m.count });
    case "laugh": return tr("You laughed");
    case "shout": return tr("You got loud");
    case "elim": return tr("One elim");
    case "clip": return tr("Clip");
    default: return tr("Your bookmark");
  }
}
function momentWhy(m) {
  const secs = Math.max(1, Math.round(m.span_ms / 1000)), took = `in ${plural(secs, "second")}`;
  const why = { team_wipe: `${m.count} elims by you ${took}`, elims: `${m.count} elims ${took}${m.wipes ? `, finishing ${m.wipes > 1 ? `${m.wipes} teams` : "a team"}` : ""}`, winner: "Last elim before you won", payback: `Back at ${m.who} ${took}`, revives: `${m.count} teammates up ${took}`, laugh: `Heard you laugh for ${plural(secs, "second")}`, shout: `Heard you shout for ${plural(secs, "second")}`, marked: "You marked it", elim: "1 elim", clip: m.s?.file }[m.kind];
  const also = m.also.map((k) => MOMENT_ALSO[k]).filter(Boolean);
  const by = momentWeapon(m) ? `${why} with ${momentWeapon(m)}` : why;
  return also.length ? `${by}, ${momentWeapon(m) ? "plus" : "with"} ${also.join(" and ")}` : by;
}
// The weapon every elim in it was made with, if it was one and all are known.
const momentWeapon = (m) => (m.weapons?.length && m.weapons[0] && m.weapons.every((w) => w === m.weapons[0]) ? m.weapons[0] : "");
// These matches with only the moments that have an elim with this weapon.
const withWeapon = (list, w) => (w ? list.map((s) => ({ ...s, moments: (s.moments || []).filter((m) => m.weapons?.includes(w)) })) : list);
const momentMs = (m) => m.to_ms - m.from_ms;
// Every moment of these matches, with the match it's from.
const momentsOf = (list) => (list || []).flatMap((s) => (s.moments || []).map((m) => ({ ...m, s })));

// Lets go of a video: one that's only taken off the page keeps its decoder and
// pictures, which added up to gigabytes on the import page.
function letGo(v) { v.pause(); v.removeAttribute("src"); v.load(); }

// Stills from videos. A few players make them, for as long as there are any to
// make, and the page only holds small pictures, kept for the next time.
const STILLS = { made: new Map(), wanted: [], players: 0, most: 3, kept: 400 };
// `made` tells a video from an earlier one with the same name.
function stillTag(path, ms, made = "") {
  const key = `${fileSrc(path)}#t=${(ms / 1000).toFixed(2)}|${made}`, s = STILLS.made.get(key);
  return `<img alt="" draggable="false" ${s ? `src="${s.url}" data-size="${s.size}"` : `data-still="${esc(key)}"`}>`;
}
// Makes the ones that scroll into view.
function loadStills(el) {
  const seen = new IntersectionObserver((es) => es.forEach((e) => {
    if (!e.isIntersecting) return;
    seen.unobserve(e.target); wantStill(e.target);
  }), { root: document.querySelector("main"), rootMargin: "200px" });
  $$("[data-still]", el).forEach((v) => seen.observe(v));
}
function wantStill(img) {
  STILLS.wanted.push(img);
  if (STILLS.players < STILLS.most) makeStills();
}
async function makeStills() {
  STILLS.players++;
  const v = document.createElement("video");
  v.muted = true; v.preload = "metadata"; v.crossOrigin = "anonymous";
  for (let img; (img = STILLS.wanted.shift());) {
    const key = img.dataset.still;
    if (!img.isConnected || !key) continue; // drawn again since: that one asks too
    let s = STILLS.made.get(key);
    if (!s) {
      try { s = await makeStill(v, key.slice(0, key.lastIndexOf("|"))); } catch {
        // The disk may have been busy: once more, after the others. Then it stays black.
        if (!img.dataset.again) { img.dataset.again = "1"; STILLS.wanted.push(img); }
        continue;
      }
      STILLS.made.set(key, s);
      if (STILLS.made.size > STILLS.kept) { const [k, old] = STILLS.made.entries().next().value; STILLS.made.delete(k); URL.revokeObjectURL(old.url); }
    }
    $$("img[data-still]").forEach((i) => { if (i.dataset.still === key) { i.src = s.url; i.dataset.size = s.size; i.removeAttribute("data-still"); } });
  }
  letGo(v); STILLS.players--;
}
function allBlack(c) {
  const s = document.createElement("canvas"), g = s.getContext("2d"); s.width = 32; s.height = 18;
  g.drawImage(c, 0, 0, 32, 18);
  return g.getImageData(0, 0, 32, 18).data.every((x, i) => i % 4 === 3 || x < 8);
}
async function makeStill(v, src) {
  const at = src.lastIndexOf("#t="), done = (ev) => new Promise((ok, no) => {
    const end = (f, x) => { clearTimeout(late); v.removeEventListener(ev, good); v.removeEventListener("error", bad); f(x); };
    const good = () => end(ok), bad = () => end(no, v.error), late = setTimeout(bad, 15e3);
    v.addEventListener(ev, good); v.addEventListener("error", bad);
  });
  const open = done("loadedmetadata"); v.src = src.slice(0, at); await open;
  const to = Math.min(+src.slice(at + 3), v.duration || 0), wait = (ms) => new Promise((ok) => setTimeout(ok, ms));
  // The video says it's there a moment before its picture is, and then draws
  // black. In a hidden window it never tells, so not for long.
  let asked;
  const shown = new Promise((ok) => { const ask = () => (asked = v.requestVideoFrameCallback((_, f) => (Math.abs(f.mediaTime - to) < 0.5 ? ok() : ask()))); ask(); });
  const there = done("seeked"); v.currentTime = to; await there;
  await Promise.race([shown, wait(1000)]);
  v.cancelVideoFrameCallback(asked);
  const c = document.createElement("canvas"), k = Math.min(1, 640 / Math.min(v.videoWidth, v.videoHeight * 16 / 9));
  c.width = Math.round(v.videoWidth * k); c.height = Math.round(v.videoHeight * k);
  for (let n = 0; ; n++) {
    c.getContext("2d").drawImage(v, 0, 0, c.width, c.height);
    if (n === 3 || !allBlack(c)) break; // some moments are black
    await wait(100);
  }
  const b = await new Promise((ok) => c.toBlob(ok, "image/jpeg", 0.85));
  if (!b) throw new Error("no picture");
  return { url: URL.createObjectURL(b), size: `${v.videoWidth}x${v.videoHeight}` };
}

// Opens a match with the moment picked in the clip tool.
function openMoment(m) {
  state.pick = { id: m.s.id, in: m.from_ms, out: m.to_ms, title: momentName(m) };
  location.hash = `#/game/${encodeURIComponent(m.s.id)}`;
}
// A moment on the Highlights page. Clicking it puts it in the reel or takes it
// out; watching and editing it are buttons of their own.
function pickCard(item, still, ms, name, small) {
  return `<div class="ccard pick" data-key="${esc(item?.key || "")}"><button class="pk" ${item ? 'aria-pressed="false"' : "disabled"}><span class="cc-v">${still}<i>${ms == null ? "Can't be read" : clock(ms)}</i><span class="pk-n" aria-hidden="true"></span></span>
      <span class="cc-b"><b>${esc(name)}</b>${small.map((t) => `<small>${esc(t)}</small>`).join("")}</span></button>
      <span class="pk-do"><button class="pk-play" aria-label="Watch ${esc(name)}">${ico("play")}Watch</button>${item ? `<button class="pk-edit" aria-label="Edit ${esc(name)}" title="Change where it starts and ends">${ico("pencil")}Edit</button>` : ""}</span></div>`;
}
const momentCard = (m) => pickCard(momentItem(m), stillTag(m.path, m.still_ms), itemMs(momentItem(m)), momentName(m), [momentWhy(m), `${m.s.map ? mapLook(m.s.map).title + ", " : ""}${m.s.old ? new Date(m.from_ms).toLocaleDateString(undefined, { dateStyle: "medium" }) : `${when(m.from_ms).day} ${when(m.from_ms).time}`}`, ...oldDoubt(m)]);
function wirePicks(el, items, watch) {
  $$(".pick", el).forEach((c, i) => {
    if (items[i]) $(".pk", c).onclick = () => toggleReel(items[i]);
    $(".pk-play", c).onclick = () => watch(i);
    if (items[i]) $(".pk-edit", c).onclick = () => editClip(items[i]);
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
  const b = $("#cn-reel"); if (b) { const on = at.has(b.dataset.key); b.classList.toggle("primary", !on && !$("#cn-yt")); b.innerHTML = on ? `${ico("list-x")}Take out of the reel` : `${ico("list-plus")}Add to reel`; }
}

// Plays part of a list of files in a box, with a button and a bar under it.
function clipPlayer(host, chunks, from, to) {
  host.innerHTML = `<video playsinline></video><div class="cn-t"><button class="btn small" id="cn-play">${ico("pause")}Pause</button><input type="range" id="cn-at" min="0" max="${to - from}" value="0" aria-label="Position"><span class="ct-time" id="cn-time"></span></div>`;
  const v = $("video", host), bar = $("#cn-at"), now = () => (v._c ? v._c.start_ms + v.currentTime * 1000 : from);
  viewerSound(v);
  const seek = (ms, play) => {
    const c = chunks.find((k) => ms < k.end_ms) || chunks[chunks.length - 1], t = Math.max(0, (ms - c.start_ms) / 1000);
    if (v._c !== c) { v._c = c; v.src = fileSrc(c.path); v.addEventListener("loadedmetadata", () => { v.currentTime = t; }, { once: true }); } else v.currentTime = t;
    if (play) v.play().catch(() => {});
  };
  v.ontimeupdate = () => {
    if (v.readyState < 1 || v.seeking) return;
    const at = Math.max(0, Math.min(to - from, now() - from));
    bar.value = at; $("#cn-time").textContent = `${clock(at)} / ${clock(to - from)}`;
    if (now() >= to && !v.paused) v.pause();
  };
  v.onended = () => { const next = chunks[chunks.indexOf(v._c) + 1]; if (next) seek(next.start_ms, true); };
  v.onplay = v.onpause = () => { $("#cn-play").innerHTML = v.paused ? `${ico("play")}Play` : `${ico("pause")}Pause`; };
  v.onclick = $("#cn-play").onclick = () => { if (!v.paused) v.pause(); else if (now() >= to - 50 || v.ended) seek(from, true); else v.play().catch(() => {}); };
  bar.oninput = () => seek(from + +bar.value, !v.paused);
  return seek;
}
// The footage that's left of a match between two moments; empty when it's gone.
async function footageOf(id, from, to) {
  try { return (await invoke("get_session", { id })).chunks.filter((c) => c.exists && c.end_ms > from && c.start_ms < to).sort((a, b) => a.start_ms - b.start_ms); } catch { return []; }
}
// A moment played on the page it's on, from the footage of its match.
async function watchMoment(m) {
  const item = momentItem(m), chunks = await footageOf(m.s.id, item.from, item.to), box = $("#clip-now"); if (!box) return;
  if (!chunks.length) { toast("The video of this moment is gone."); return; }
  closeClip();
  const where = m.s.map ? mapLook(m.s.map).title : "";
  box.innerHTML = `<div class="cn-v"></div>
    <div class="cn-b"><h2>${esc(momentName(m))}</h2><p>${esc(momentWhy(m))}.<br>${where ? esc(where) + ", " : ""}${when(m.from_ms).day} ${when(m.from_ms).time}.</p>${m.s.old ? `<div id="cn-elims"></div>` : ""}
      <div class="row"><button class="btn" id="cn-reel" data-key="${esc(item.key)}"></button><button class="btn" id="cn-edit">${ico("pencil")}Edit</button>${m.s.old ? "" : `<button class="btn" id="cn-match">${ico("swords")}Open the match</button>`}<button class="btn" id="cn-close">${ico("x")}Close</button></div></div>`;
  const seek = clipPlayer($(".cn-v", box), chunks, item.from, item.to);
  $("#cn-reel").onclick = () => toggleReel(item);
  $("#cn-close").onclick = closeClip;
  if ($("#cn-match")) $("#cn-match").onclick = () => { closeClip(); openMoment(m); };
  $("#cn-edit").onclick = () => editClip(item);
  if (m.s.old) oldElims(m, item, () => item.from + +$("#cn-at").value, (ms) => seek(ms, true));
  markPicks(); box.showModal(); seek(item.from, true);
}
function viewerSound(v) { v.muted = viewPrefs.get("muted"); try { const n = parseFloat(localStorage.getItem("fr.volume")); if (!isNaN(n)) v.volume = n; } catch {} }

// ------------------------------------------------------------- cutting a clip
// Where the player made a clip start and end, by its key: { from, to, id, path }.
// Nothing is cut out of the files, so it can always go back to how it was.
const kept = (key) => { try { return JSON.parse(localStorage.getItem(key) || "{}"); } catch { return {}; } };
const keepAll = (key, all, most = 400) => { try { localStorage.setItem(key, JSON.stringify(Object.fromEntries(Object.entries(all).slice(-most)))); return true; } catch { return false; } };
const cutsNow = () => (state.cuts ||= kept("vs.cuts"));
const itemMs = (i) => i.to - i.from;
const baseOf = ({ id = null, path = null, from, to }) => ({ id, path, from, to });
function withCut(item) { const cut = cutsNow()[item.key]; return { ...item, base: baseOf(item), ...cut }; }
// Clips saved from a match know which part of it they are, so they can grow
// again: by file name, { id, to }. A copy starts a little early, but ends there.
const clipFrom = () => (state.clipFrom ||= kept("vs.from"));
function clipSaved(path, from) { const all = clipFrom(); delete all[clipName(path)]; all[clipName(path)] = from; keepAll("vs.from", all); }
// A saved clip was renamed (to) or deleted: what's known about it goes along.
function clipMoved(path, to) {
  const from = clipFrom(), cuts = cutsNow(), was = clipName(path), f = from[was], c = cuts[path];
  delete from[was]; delete cuts[path];
  if (to) { if (f) from[clipName(to.path)] = f; if (c) cuts[to.path] = { ...c, path: c.path && to.path }; }
  keepAll("vs.from", from); keepAll("vs.cuts", cuts);
  videoMoved(path, to); reelClip(path, to); capMoved(path, to);
}
function setCut(item, cut) {
  const all = cutsNow(), { base, key } = item; delete all[key];
  if (cut) all[key] = cut;
  keepAll("vs.cuts", all);
  const r = getReel(); r.items = r.items.map((i) => (i.key === key ? { ...i, ...(cut || base), base } : i)); keepReel(); paintReel();
  $$(".pick").forEach((c) => { if (c.dataset.key === key) $(".cc-v > i", c).textContent = clock(itemMs(cut || base)); });
  // The cards hold the clip as it was drawn.
  if ($("#clips-page")) paintMoments.again?.(); else paintVideos();
}

// Changes where a clip starts and ends: shorter, or longer for as long as the
// footage around it is there.
// `after` is called once the change is kept.
async function editClip(item, after) {
  const base = item.base || baseOf(item), box = $("#clip-now"); if (!box) return;
  let chunks = [], file = null, why = ""; // file: where the saved clip's file is in the match
  if (base.id) chunks = await footageOf(base.id, -Infinity, Infinity);
  else {
    const f = clipFrom()[clipName(base.path)];
    if (f) { file = [f.to - base.to, f.to]; chunks = await footageOf(f.id, -Infinity, Infinity); }
    // With part of it gone, or a break in it, the file is all there is.
    if (!f || Math.abs(footageMs(chunks, ...file) - base.to) > 400) {
      why = f ? "The match's footage is gone, so this clip can only get shorter." : "This clip can only get shorter. To make it longer, cut it again in its match.";
      file = null; chunks = [{ path: base.path, start_ms: 0, end_ms: base.to, exists: true }];
    }
  }
  const at = file && item.path ? file[0] : 0, c = { in: item.from + at, out: item.to + at }, first = file ? { in: file[0], out: file[1] } : { in: base.from, out: base.to };
  // The stretch of footage around it, up to where nothing was recorded.
  let i = chunks.findIndex((k) => k.end_ms > c.in), j = chunks.findLastIndex((k) => k.start_ms < c.out);
  if (i < 0 || j < i || !$("#clip-now")) { toast("The video of this clip is gone."); return; }
  while (i > 0 && chunks[i].start_ms - chunks[i - 1].end_ms < 1500) i--;
  while (j < chunks.length - 1 && chunks[j + 1].start_ms - chunks[j].end_ms < 1500) j++;
  chunks = chunks.slice(i, j + 1);
  const span = [chunks[0].start_ms, chunks[chunks.length - 1].end_ms], clamp = (t) => Math.max(span[0], Math.min(span[1], t));
  c.in = clamp(c.in); c.out = clamp(c.out);
  closeClip();
  const ends = ["in", "out"], label = { in: "Start", out: "End" };
  box.innerHTML = `<div class="cn-edit"><div class="cn-h"><h2>Edit clip</h2><p>${esc(item.name)}</p></div>
    <div class="cn-s"><video playsinline></video></div>
    <div class="cn-c"><div class="ct-strip"><div class="ct-track"></div><div class="ct-sel"></div><div class="ct-head" hidden></div>${ends.map((e) => `<button class="ct-h" data-end="${e}" role="slider" aria-label="${label[e]} of the clip" aria-valuemin="0" aria-valuemax="${Math.round((span[1] - span[0]) / 1000)}"></button>`).join("")}</div>
      <div class="cn-ends">${ends.map((e) => `<div role="group" aria-label="${label[e]}"><b>${label[e]}</b><button class="btn small" data-more="${e}">${ico("plus")}Add 1 s</button><button class="btn small" data-less="${e}">${ico("minus")}Cut 1 s</button></div>`).join(`<div class="cn-mid"><button class="btn small" id="cn-play">${ico("play")}Play</button><span class="ct-time" id="cn-len"></span></div>`)}</div>
      <p id="cn-note" role="status"></p>
      <div class="row"><button class="btn primary" id="cn-keep">${ico("check")}Save</button><button class="btn" id="cn-first">${ico("rotate-ccw")}Put it back</button><button class="btn" id="cn-close">Cancel</button></div></div></div>`;
  const v = $("video", box), strip = $(".ct-strip", box); viewerSound(v);
  let win = null, going = false;
  const x = (t) => Math.max(0, Math.min(100, ((t - win[0]) / (win[1] - win[0])) * 100)), timeAt = (e) => { const b = strip.getBoundingClientRect(); return win[0] + ((e.clientX - b.left) / b.width) * (win[1] - win[0]); };
  const head = (t) => { const h = $(".ct-head", box); if (!h || t == null) return; h.hidden = t < win[0] || t > win[1]; h.style.left = x(t) + "%"; };
  const film = new Footage(v, chunks, (t) => { if (!v.isConnected) return; head(t); if (going && !v.seeking && t >= c.out) { going = false; v.pause(); film.seek(c.in, false); } }, () => {});
  box._film = film;
  const same = () => Math.abs(c.in - first.in) < 1 && Math.abs(c.out - first.out) < 1;
  function place() {
    $(".ct-sel", box).style.left = x(c.in) + "%"; $(".ct-sel", box).style.width = x(c.out) - x(c.in) + "%";
    for (const e of ends) { const h = $(`.ct-h[data-end=${e}]`, box); h.style.left = x(c[e]) + "%"; h.setAttribute("aria-valuenow", Math.round((c[e] - span[0]) / 1000)); h.setAttribute("aria-valuetext", clock(c[e] - span[0])); }
    const long = c.out - c.in, was = first.out - first.in;
    $("#cn-len").textContent = seconds(long) + (Math.abs(long - was) < 50 ? "" : `, was ${seconds(was)}`);
    const stuck = { in: c.in <= span[0], out: c.out >= span[1] };
    for (const e of ends) { $(`[data-more=${e}]`, box).disabled = stuck[e]; $(`[data-less=${e}]`, box).disabled = long <= CLIP_MIN; }
    $("#cn-note").textContent = why || (stuck.in && stuck.out ? "There's no more footage around this clip." : stuck.in ? "There's no footage before this." : stuck.out ? "There's no footage after this." : "");
    $("#cn-first").hidden = same();
  }
  const rewindow = () => { win = clipWindow(c, span); place(); head(film.abs()); };
  function move(e, t) { t = clamp(t); if (e === "in") c.in = Math.min(t, c.out - CLIP_MIN); else c.out = Math.max(t, c.in + CLIP_MIN); }
  // Shows the new first frame, or the last one.
  const show = (e) => film.seek(e === "in" ? c.in : Math.max(c.in, c.out - 40), false);
  const nudge = (e, by) => { going = false; move(e, c[e] + (e === "in" ? -by : by)); rewindow(); show(e); };
  $$("[data-more]", box).forEach((b) => (b.onclick = () => nudge(b.dataset.more, 1000)));
  $$("[data-less]", box).forEach((b) => (b.onclick = () => nudge(b.dataset.less, -1000)));
  strip.onclick = (e) => { if (!e.target.closest(".ct-h")) { going = !v.paused; film.seek(timeAt(e)); } };
  $$(".ct-h", box).forEach((h) => {
    const e = h.dataset.end;
    h.onpointerdown = (ev) => { ev.preventDefault(); h.focus(); h.setPointerCapture(ev.pointerId); stop(); };
    h.onpointermove = (ev) => { if (!h.hasPointerCapture(ev.pointerId)) return; move(e, timeAt(ev)); place(); if (!v.seeking) show(e); };
    h.onpointerup = () => { show(e); rewindow(); };
    h.onkeydown = (ev) => { const d = { ArrowLeft: -1, ArrowRight: 1 }[ev.key]; if (!d) return; ev.preventDefault(); going = false; move(e, c[e] + d * (ev.shiftKey ? 1000 : 100)); show(e); rewindow(); };
  });
  const stop = () => { going = film.wantPlay = false; v.pause(); };
  const flip = () => { if (!v.paused) { stop(); return; } const t = film.abs(); going = true; film.seek(t == null || t < c.in || t >= c.out - 100 ? c.in : t, true); };
  v.onclick = $("#cn-play").onclick = flip;
  const says = () => { const b = $("#cn-play"); if (b) b.innerHTML = v.paused && !film.wantPlay ? `${ico("play")}Play` : `${ico("pause")}Pause`; };
  v.onplay = v.onpause = v.onseeked = says;
  $("#cn-first").onclick = () => { c.in = first.in; c.out = first.out; rewindow(); show("in"); };
  $("#cn-close").onclick = closeClip;
  $("#cn-keep").onclick = () => {
    const inFile = file && c.in >= file[0] - 1 && c.out <= file[1] + 1, whole = same();
    closeClip();
    setCut({ ...item, base }, whole ? null : file && !inFile ? { id: clipFrom()[clipName(base.path)].id, path: null, from: c.in, to: c.out } : { ...base, from: Math.max(0, c.in - (file ? file[0] : 0)), to: Math.min(c.out - (file ? file[0] : 0), base.path ? base.to : Infinity) });
    after?.();
  };
  rewindow(); box.showModal(); $("#cn-play").focus(); film.seek(c.in, false);
}

// ------------------------------------------------------------- the reel
// items: { key, id | path, mode, from, to, name, why, still, stillMs, base }
const REEL_KEY = "vs.reel", REEL_MOST = 8, REEL_MS = 150000;
const reelEffects = (r) => (r.effects != null ? !!r.effects : r.transitions !== false || !!r.slow || !!r.zoom);
function getReel() {
  if (!state.reel) {
    state.reel = { title: "", layout: null, effects: true, captions: false, music: null, items: [] };
    try { Object.assign(state.reel, JSON.parse(localStorage.getItem(REEL_KEY) || "{}")); } catch {}
    state.reel.effects = reelEffects(state.reel);
    delete state.reel.transitions; delete state.reel.slow; delete state.reel.zoom;
    state.reel.items = state.reel.items.filter((i) => !i.off);
  }
  return state.reel;
}
const keepReel = () => { try { localStorage.setItem(REEL_KEY, JSON.stringify(state.reel)); } catch {} };
// Every elim in a clip, sorted and inside (from, to), on the clock of its start
// and end. Clips from before this was kept, and saved ones, are looked up in their match.
const FINALE_TAIL = 900, FINALE_SLOW = 2925;
function elimsOf(i) {
  const f = i.path && clipFrom()[clipName(i.path)], id = i.path ? f?.id : i.id, by = f ? f.to - (i.base || i).to : 0;
  const raw = [];
  if (!i.path && Array.isArray(i.elims)) raw.push(...i.elims);
  if (!i.path && i.big != null) raw.push(i.big);
  const ms = state.sessions?.find((s) => s.id === id)?.moments || [];
  for (const m of ms) for (const t of m.elims_ms || (m.big_ms != null ? [m.big_ms] : [])) raw.push(t - by);
  return [...new Set(raw.filter((t) => t > i.from && t < i.to))].sort((a, b) => a - b);
}
const SPLICE_POST = 1500, SPLICE_PRE = 2200, SPLICE_MIN_CUT = 2500, SPLICE_MIN_SEG = 2000;
function spliceSegments(from, to, elims) {
  const es = elims.filter((t) => t > from && t < to);
  if (es.length < 2 || to - from < SPLICE_MIN_SEG * 2 + SPLICE_MIN_CUT) return [{ from, to, elims: es }];
  const out = [];
  let start = from, cur = [es[0]];
  for (let i = 1; i < es.length; i++) {
    const prev = cur[cur.length - 1], next = es[i];
    const cutOut = Math.max(prev + SPLICE_POST, start + SPLICE_MIN_SEG);
    const cutIn = Math.min(next - SPLICE_PRE, to - SPLICE_MIN_SEG);
    if (cutIn - cutOut >= SPLICE_MIN_CUT && cutOut < next && cutIn > prev) {
      out.push({ from: start, to: cutOut, elims: cur });
      start = cutIn; cur = [next];
    } else cur.push(next);
  }
  out.push({ from: start, to, elims: cur });
  return out;
}
const reelMs = (r) => {
  const fx = reelEffects(r);
  return r.items.reduce((n, i, k) => {
    if (!fx || i.plain) return n + (i.to - i.from);
    const segs = spliceSegments(i.from, i.to, elimsOf(i));
    return n + segs.reduce((sum, s, si) => {
      let len = s.to - s.from;
      if (k === r.items.length - 1 && si === segs.length - 1 && s.elims.length) {
        len = Math.max(1000, Math.min(s.to, s.elims[s.elims.length - 1] + FINALE_TAIL) - s.from) + FINALE_SLOW;
      }
      return sum + len;
    }, 0);
  }, 0);
};
const inReel = (item) => getReel().items.some((i) => i.key === item.key);
const momentItem = (m) => withCut({ key: `${m.s.id}@${m.from_ms}`, id: m.s.id, mode: m.s.mode, from: m.from_ms, to: m.to_ms, big: m.big_ms, elims: m.elims_ms || (m.big_ms != null ? [m.big_ms] : []), name: momentName(m), map: m.s.map, weapons: (m.weapons || []).filter(Boolean), why: [m.s.map && mapLook(m.s.map).title, momentWhy(m)].filter(Boolean).join(", "), still: m.path, stillMs: m.still_ms });
// Changes what's in the reel, wherever it shows. With a note, the change can be undone.
function setReel(items, note, also = {}) {
  const r = getReel(), was = { items: r.items, title: r.title }; for (const k in also) was[k] = r[k];
  Object.assign(r, { items }, items.length ? {} : { title: "" }, also); keepReel(); paintReel(); // the next video gets its own name
  if (!note) return;
  toast(`${esc(note)} <button class="btn small primary" id="rl-undo">${ico("undo-2")}Undo</button>`);
  $("#rl-undo").onclick = () => { $("#toast").hidden = true; Object.assign(r, was); keepReel(); paintReel(); if ("layout" in also) wireReel(); };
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
// The same, for the reel, or for the clips a video was made from.
function reelClip(path, to) {
  const { items } = getReel(); if (items.some((i) => i.key === path)) setReel(itemsMoved(items, path, to));
}
function itemsMoved(items, path, to) {
  return items.flatMap((i) => (i.key !== path ? [i] : to ? [{ ...i, key: to.path, path: i.path && to.path, still: to.path, name: to.title, base: { ...(i.base || baseOf(i)), path: to.path } }] : []));
}
// The best moments of a play session, in the order they happened: those that
// score at least this.
function bestOf(list, least = 0) {
  let ms = 0;
  return momentsOf(list).filter((m) => m.score >= least).sort((a, b) => b.score - a.score).filter((m, i) => i < 3 * REEL_MOST && ms + momentMs(m) <= REEL_MS && (ms += momentMs(m))).slice(0, REEL_MOST).sort((a, b) => a.from_ms - b.from_ms);
}
function openReelOf(list, name) {
  const items = bestOf(list).map(momentItem), was = getReel().items, same = was.length === items.length && items.every((i) => inReel(i));
  if (!same) setReel(items, was.length ? "Your reel now has the best moments." : "", { title: name });
  reelStep(0);
  if (!$("#clips-page")) location.hash = "#/highlights";
}

function reelLabel() { const x = state.exporting; return x?.night ? tr("Reel of the night {pct}%", { pct: Math.round(x.p * 100) }) : x?.reel ? tr("Creating {pct}%", { pct: Math.round(x.p * 100) }) : tr("Create video"); }
function reelSaving() {
  const b = $("#rl-save"); if (!b) return;
  b.innerHTML = `${ico("clapperboard")}${reelLabel()}`; b.disabled = !!state.exporting || !getReel().items.length;
  $("#rl-stop").hidden = b.hidden || !state.exporting?.reel; $("#rl-next").disabled = !getReel().items.length;
}
// The reel beside the highlights, one step at a time: the clips, how it looks,
// then the music. Every step can be opened at any time.
const REEL_STEPS = ["Clips", "Layout", "Music"];
const reelPanel = () => `<aside class="rl" aria-label="${esc(tr("Your reel"))}"><div class="rl-h"><h2>${esc(tr("Your reel"))}</h2><span id="rl-sum"></span></div>
    <div class="rl-steps" role="group" aria-label="Steps">${REEL_STEPS.map((s, n) => `<button data-step="${n}"><i>${n + 1}</i>${esc(tr(s))}</button>`).join("")}</div>
    <div class="rl-p" data-part="0"><div class="rl-list" id="rl-list" role="list"></div>
      <div class="rl-f rl-cl" id="rl-cl"><label class="switch" id="rl-fx" title="${esc(tr("Transitions, slow motion, zoom and a fade to black on the last elim"))}"><input type="checkbox"><span>${esc(tr("Effects"))}</span></label><button class="btn small" id="rl-clear">${ico("trash-2")}${esc(tr("Clear"))}</button></div>${capPart()}</div>
    <div class="rl-p rl-f" data-part="1"><div class="rl-lays" id="rl-lays" role="group" aria-label="${esc(tr("Layout"))}"></div>
      <a class="btn small" href="#/layouts" id="rl-edit">${ico("layout-template")}${esc(tr("Edit layouts"))}</a>
      <label for="rl-title">${esc(tr("Name"))}</label><input type="text" id="rl-title" maxlength="60"><p id="rl-note" hidden>${esc(tr("This layout shows it as the title."))}</p></div>
    <div class="rl-p" data-part="2">${musicPicker()}</div>
    <div class="row rl-go"><button class="btn" id="rl-back">${ico("arrow-left")}${esc(tr("Back"))}</button><button class="btn primary" id="rl-next"></button><button class="btn primary" id="rl-save"></button><button class="btn" id="rl-stop" hidden>${ico("square", "solid")}${esc(tr("Stop"))}</button></div></aside>`;
// Shows a step. From Back and Next the focus goes to its name, as the button may be gone.
function reelStep(n, focus) {
  const box = $(".rl"); if (!box) return;
  n = state.reelStep = Math.max(0, Math.min(REEL_STEPS.length - 1, n));
  $$("[data-part]", box).forEach((p) => (p.hidden = +p.dataset.part !== n));
  $$("[data-step]", box).forEach((b) => { if (+b.dataset.step === n) b.setAttribute("aria-current", "step"); else b.removeAttribute("aria-current"); });
  $("#rl-back").hidden = !n; $("#rl-save").hidden = n < 2; $("#rl-next").hidden = n === 2;
  if (n < 2) $("#rl-next").innerHTML = `${esc(tr("Next: {step}", { step: tr(REEL_STEPS[n + 1]).toLowerCase() }))}${ico("arrow-right")}`;
  $$("audio", box).forEach((a) => a.pause());
  if (focus) $(`[data-step="${n}"]`, box).focus();
  reelSaving();
  $(`[data-part="${n}"] [aria-pressed=true]`, box)?.scrollIntoView({ block: "nearest" });
}
async function wireReel() {
  await edOpened;
  const r = getReel(); if (!$("#rl-list")) return;
  $("#rl-title").oninput = (e) => { r.title = e.target.value; keepReel(); reelThumbs(); };
  $("#rl-fx input").checked = !!r.effects; $("#rl-fx input").onchange = (e) => { r.effects = e.target.checked; keepReel(); paintReel(); };
  wireMusic(); capWire();
  $$(".rl [data-step]").forEach((b) => (b.onclick = () => reelStep(+b.dataset.step)));
  $("#rl-back").onclick = () => reelStep(state.reelStep - 1, true); $("#rl-next").onclick = () => reelStep(state.reelStep + 1, true);
  $("#rl-clear").onclick = () => setReel([], tr("Reel cleared."));
  $("#rl-save").onclick = saveReel;
  $("#rl-stop").onclick = () => invoke("cancel_export").catch(() => {});
  const el = $("#rl-lays"), now = reelLayout();
  el.innerHTML = edStore.layouts.map((x) => `<button data-to="${esc(x.id)}" aria-pressed="${x === now}" title="${esc([x.name, layShape(x)].filter(Boolean).join(", "))}"><span class="lay-t"><canvas></canvas></span><b>${esc(x.name)}</b></button>`).join("");
  $$("button", el).forEach((b) => (b.onclick = () => { r.layout = b.dataset.to; keepReel(); $$("button", el).forEach((o) => o.setAttribute("aria-pressed", o === b)); paintName(); }));
  reelStep(state.reelStep || 0);
  for (const x of edStore.layouts) whenPictures(x.look, reelThumbs);
  document.fonts?.load('400 40px "Gasoek One"').then(reelThumbs, () => {});
  paintReel();
}
// The layouts, drawn over the first clip of the reel.
function reelThumbs() {
  if (!$("#rl-lays")) return;
  const { items } = getReel(), v = $("#rl-list img"), mode = items[0]?.mode;
  if (v?.naturalWidth) { v.videoWidth = v.naturalWidth; v.videoHeight = v.naturalHeight; } // what a video says
  const src = v?.naturalWidth ? v : standIn(hudOf(mode));
  $$("#rl-lays button").forEach((b) => { const x = layoutOf(b.dataset.to); if (x) layThumb($("canvas", b), x.look, src, mode, reelName() || "Your title"); });
}
// What the video is called: a single clip has a name already.
const reelName = () => { const r = getReel(); return r.title.trim() || (r.items.length === 1 ? r.items[0].name : ""); };
function paintName() {
  const r = getReel(), t = $("#rl-title"); if (!t) return;
  if (t.value !== r.title && document.activeElement !== t) t.value = r.title;
  t.placeholder = r.items.length === 1 ? r.items[0].name : "Reel"; $("#rl-note").hidden = !reelLayout()?.look.showTitle;
}
function paintReel(focus) {
  markPicks();
  const el = $("#rl-list"); if (!el) return;
  const r = getReel(), { items } = r, top = el.scrollTop, more = items.length > (el._n ?? items.length); el._n = items.length;
  $("#rl-sum").textContent = items.length ? `${plural(items.length, "clip")}, ${clock(reelMs(r))}` : tr("No clips yet");
  $("#rl-cl").hidden = !items.length;
  const fx = $("#rl-fx input"); if (fx) fx.checked = !!r.effects;
  const hasElim = items.map((i) => !!r.effects && elimsOf(i).length > 0);
  el.innerHTML = items.map((i, n) => `<div class="rl-row" role="listitem" tabindex="0" data-n="${n}" aria-label="${n + 1}, ${esc(i.name)}. Up and down arrows move it, Enter edits it, Delete takes it out" title="Click to edit, drag to move"><span class="rl-i">${n + 1}</span><span class="cc-v">${stillTag(i.still, i.stillMs)}</span>
      <div class="rl-n"><b>${esc(i.name)}</b><small title="${esc(i.why)}">${clock(i.to - i.from)}, ${esc(i.why)}</small></div>${hasElim[n] ? `<button class="rl-b" aria-pressed="${!i.plain}" aria-label="Effects in ${esc(i.name)}" title="${i.plain ? "No effects in this clip. Click to turn them on" : "With effects. Click to turn them off for this clip"}">${ico("sparkles")}</button>` : ""}<button class="rl-x" aria-label="Take ${esc(i.name)} out of the reel" title="Take out">${ico("x")}</button></div>`).join("")
    || `<p class="rl-none">${esc(tr("Click the clips you want and they line up here. Drag them to change the order, or click one to change where it starts and ends."))}</p>`;
  const moved = (from, to) => { const list = [...items]; list.splice(to, 0, ...list.splice(from, 1)); setReel(list); paintReel(to); };
  const plain = (n) => { setReel(items.map((i, k) => (k === n ? { ...i, plain: !i.plain } : i))); $(`[data-n="${n}"] .rl-b`, el)?.focus(); };
  const out = (n) => { setReel(items.filter((_, k) => k !== n), `${items[n].name} is out of the reel.`); };
  $$(".rl-row", el).forEach((row, n) => {
    $(".rl-x", row).onclick = () => { out(n); ($(`[data-n="${Math.min(n, items.length - 2)}"]`, el) || $('.rl [data-step="0"]')).focus(); };
    if ($(".rl-b", row)) $(".rl-b", row).onclick = () => plain(n);
    row.onkeydown = (e) => {
      if (e.target !== row) return;
      const to = n + ({ ArrowUp: -1, ArrowDown: 1 }[e.key] || 0);
      if (e.key === "Delete" || e.key === "Backspace") $(".rl-x", row).click();
      else if (e.key === "Enter") editClip(items[n]);
      else if (to === n) return;
      else if (to >= 0 && to < items.length) moved(n, to);
      e.preventDefault();
    };
    dragRow(el, row, n, moved, () => editClip(items[n]));
  });
  el.scrollTop = more ? el.scrollHeight : top;
  if (focus != null) $(`[data-n="${focus}"]`, el)?.focus();
  // The layouts are drawn over the first clip, also from the step that doesn't show it.
  const first = $("img", el); if (first) { first.onload = reelThumbs; if (first.dataset.still) wantStill(first); }
  loadStills(el); reelSaving(); paintName(); reelThumbs(); capPaint(); capWork();
}
// Dragging a row up or down; the others make room. A press that goes nowhere is a click. It's done with the pointer
// because the app's window keeps the browser's own drag and drop to itself.
function dragRow(el, row, n, moved, click) {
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
    const end = (keep) => { cancelAnimationFrame(tick); row.onpointermove = row.onpointerup = row.onpointercancel = null; el.classList.remove("moving"); row.classList.remove("held"); rows.forEach((x) => (x.style.transform = "")); if (!on && keep) click(); else if (on && keep && to !== n) moved(n, to); };
    row.onpointerup = () => end(true); row.onpointercancel = () => end(false);
  };
}
// ------------------------------------------------------------- its music
// getReel().music: { path, from, balance } or null. The songs come with the app
// or are the files in the music folder; "Add a file" copies one there.
const SONG_KINDS = ".mp3,.m4a,.aac,.wav,.flac,.ogg", SONG_TRY = 15;
const reelMusic = (r) => { const m = r.music; return m && { path: m.path, from_ms: Math.round(m.from * 1000), balance: m.balance }; };
const musicPicker = () => `<div class="rl-songs" id="rl-songs" role="group" aria-label="${esc(tr("Music"))}"></div>
      <div class="rl-f rl-on" id="rl-on" hidden><div class="rl-lh"><b id="rl-now"></b><button class="btn small" id="rl-hear">${ico("play")}${esc(tr("Listen"))}</button></div>
      <div class="rl-mix"><label for="rl-at">${esc(tr("Starts at"))}</label><input type="range" id="rl-at" min="0" max="0" step="0.1"><output id="rl-at-t" for="rl-at"></output>
        <label for="rl-bal">${esc(tr("Game"))}</label><input type="range" id="rl-bal" min="0" max="1" step="0.05" aria-label="Balance between game and music"><span>${esc(tr("Music"))}</span></div>
      <p id="rl-mine" hidden>Pick music you're allowed to post. Other songs can get a video muted or blocked.</p></div>
      <input type="file" id="rl-file" accept="${SONG_KINDS}" hidden><audio id="rl-audio" preload="metadata"></audio><audio id="rl-try" preload="none"></audio>`;
async function wireMusic() {
  const r = getReel(), hear = $("#rl-hear"), at = $("#rl-at"), bal = $("#rl-bal"), au = $("#rl-audio"), file = $("#rl-file"), menu = $("#rl-songs"), tryIt = $("#rl-try");
  for (const a of [au, tryIt]) { viewerSound(a); a.muted = false; }
  let songs = [], adding = false;
  const time = () => { $("#rl-at-t").textContent = clock(at.value * 1000); at.setAttribute("aria-valuetext", clock(at.value * 1000)); };
  function paint() {
    const m = r.music;
    const now = songs.find((s) => s.path === m?.path);
    $$("[data-song]", menu).forEach((b) => b.setAttribute("aria-pressed", b.dataset.song === (m?.path || "")));
    $("#rl-on").hidden = !m; $("#rl-now").textContent = $("#rl-now").title = now?.name || ""; $("#rl-mine").hidden = !!now?.mood;
    if (!m) { au.pause(); au.removeAttribute("src"); return; }
    bal.value = m.balance;
    if (au._path !== m.path || !au.src) { au._path = m.path; au.src = fileSrc(m.path); at.max = Math.max(m.from, 0); }
    at.value = m.from; time();
  }
  const choose = (path) => { r.music = path ? { path, from: 0, balance: r.music?.balance ?? 0.5 } : null; keepReel(); paint(); };
  // The list: a click on a name picks the song, the button before it plays the
  // start of it.
  function list() {
    const row = (s) => `<div class="sg"><button class="sg-play" data-try="${esc(s.path)}" data-name="${esc(s.name)}">${ico("play", "solid")}</button><button class="sg-pick" data-song="${esc(s.path)}" aria-pressed="${s.path === r.music?.path}">${esc(s.name)}</button></div>`;
    const part = (name, all) => (all.length ? `<h4>${name}</h4>${all.map(row).join("")}` : "");
    const moods = [...new Set(songs.map((s) => s.mood).filter(Boolean))], top = menu.scrollTop;
    menu.innerHTML = `<div class="sg"><button class="sg-pick" data-song="" aria-pressed="${!r.music}">${esc(tr("No music"))}</button></div>${part(esc(tr("Your files")), songs.filter((s) => !s.mood))}${moods.map((m) => part(esc(m), songs.filter((s) => s.mood === m))).join("")}
      <div class="sg-do"><button class="btn small" id="sg-add">${ico("plus")}${esc(tr("Add a file"))}</button><button class="btn small" id="sg-dir">${ico("folder-open")}${esc(tr("Open my music folder"))}</button></div>`;
    menu.scrollTop = top; playing();
    $$("[data-song]", menu).forEach((b) => (b.onclick = () => { if (b.dataset.song !== (r.music?.path || "")) choose(b.dataset.song); }));
    $$("[data-try]", menu).forEach((b) => (b.onclick = () => {
      if (tryIt._path === b.dataset.try && !tryIt.paused) { tryIt.pause(); return; }
      au.pause(); tryIt._path = b.dataset.try; tryIt.src = fileSrc(b.dataset.try);
      tryIt.play().catch((e) => { if (e.name !== "AbortError") toast("That song can't be played here."); });
    }));
    $("#sg-add").onclick = () => file.click();
    $("#sg-dir").onclick = () => invoke("open_music_folder").catch((e) => toast(esc(e?.message || e)));
  }
  const playing = () => $$("[data-try]", menu).forEach((b) => { const on = !tryIt.paused && tryIt._path === b.dataset.try; b.classList.toggle("on", on); b.innerHTML = ico(on ? "square" : "play", "solid"); b.setAttribute("aria-label", `${on ? "Stop" : "Play"} ${b.dataset.name}`); });
  tryIt.onplay = tryIt.onpause = tryIt.onended = playing;
  tryIt.ontimeupdate = () => { if (tryIt.currentTime >= SONG_TRY) tryIt.pause(); };
  const load = async () => {
    try { songs = await invoke("list_music"); } catch { songs = []; }
    // Its file was taken out of the folder.
    if (r.music && !songs.some((s) => s.path === r.music.path)) { r.music = null; keepReel(); }
    if (menu.isConnected) { list(); paint(); }
  };
  au.onloadedmetadata = () => { if (!r.music || !isFinite(au.duration)) return; at.max = Math.max(0, au.duration - 1).toFixed(1); at.value = r.music.from; time(); };
  au.onplay = au.onpause = () => { hear.innerHTML = au.paused ? `${ico("play")}Listen` : `${ico("square", "solid")}Stop`; };
  file.onchange = async () => {
    const f = file.files[0]; file.value = ""; if (!f) return;
    $("#sg-add").disabled = true; adding = true;
    try {
      const s = await invoke("add_music", new Uint8Array(await f.arrayBuffer()), { headers: { name: encodeURIComponent(f.name) } });
      choose(s.path); await load(); $("[aria-pressed=true]", menu)?.scrollIntoView({ block: "nearest" });
    } catch (e) { toast(esc(e?.message || e)); }
    adding = false; if ($("#sg-add")) $("#sg-add").disabled = false;
  };
  // Listening starts where the music will; dragging the bar moves along.
  const from = () => { au.currentTime = +at.value; };
  hear.onclick = () => { if (!au.paused) au.pause(); else { tryIt.pause(); from(); au.play().catch(() => toast("That song can't be played here.")); } };
  at.oninput = () => { if (!r.music) return; r.music.from = +at.value; time(); keepReel(); if (!au.paused) from(); };
  bal.oninput = () => { if (r.music) { r.music.balance = +bal.value; keepReel(); } };
  await load();
  // Files put into the folder by hand show up when the window is back.
  const back = () => { if (!menu.isConnected) window.removeEventListener("focus", back); else if (!adding) load(); };
  window.addEventListener("focus", back);
}
// A video that plays stops the song.
document.addEventListener("play", (e) => { if (e.target.tagName === "VIDEO") $$("#rl-audio, #rl-try").forEach((a) => a.pause()); }, true);

// The layout the reel uses. The first time, it's the default from 0.2, or a
// vertical one.
function reelLayout() {
  const r = getReel(), had = layoutOf(r.layout); if (had) return had;
  const it = layoutOf(edStore.first) || layoutOf("last") || layoutOf("ready-" + (r.shape && r.shape !== "wide" ? r.shape : "tall")) || edStore.layouts[0];
  r.layout = it.id; keepReel(); return it;
}
async function saveReel() {
  const r = getReel(), on = r.items;
  if (state.exporting || !on.length) return;
  state.exporting = { id: "reel", clip: true, reel: true, p: 0, about: videoAbout(r) }; reelSaving();
  try {
    if (r.captions) await capReady();
    // The layout is worked out for the shape of the footage: the first still that loaded knows it.
    const v = $("#rl-list [data-size]"), [vw, vh] = v ? v.dataset.size.split("x").map(Number) : await footageSize(on) || [1920, 1080];
    await sendReel(r, reelLayout().look, reelName(), [vw, vh]);
  } catch (e) { state.exporting = null; reelSaving(); toast(esc(e?.message || e)); }
}
// Has the app make the video of a reel with this layout.
async function sendReel(r, look, title, [vw, vh]) {
  const on = r.items;
  await document.fonts?.load('400 40px "Gasoek One"').catch(() => {});
  // Modes lay the game's display out differently, so each kind gets its own drawing.
  const huds = [...new Set(on.map((i) => hudOf(i.mode)))], scenes = [], pictures = [], frames = [];
  for (const h of huds) {
    const ed = { title, look, mode: on.find((i) => hudOf(i.mode) === h).mode }, f = edFrame(ed, vw, vh), s = await edScene(ed, f);
    frames.push(f);
    for (const l of s.scene.layers) if (l.kind === "picture") l.index += pictures.length;
    scenes.push(s.scene); pictures.push(...s.pictures);
  }
  const said = []; for (const i of on) said.push(r.captions ? await capScene(i, frames[huds.indexOf(hudOf(i.mode))], pictures) : []);
  const effects = reelEffects(r), elims = (i) => (effects && !i.plain ? elimsOf(i).map(Math.round) : []);
  // One clip keeps its map and time in the name of the file.
  if (on.length === 1) { const [i] = on; await invoke("render_clip", { id: i.id || null, path: i.path || null, fromMs: Math.round(i.from), toMs: Math.round(i.to), title, scene: scenes[0], pictures, music: reelMusic(r), effects, elimsMs: elims(i), plain: !!i.plain, captions: said[0] }); return; }
  await invoke("render_reel", { items: on.map((i, n) => ({ id: i.id || null, path: i.path || null, from_ms: Math.round(i.from), to_ms: Math.round(i.to), scene: huds.indexOf(hudOf(i.mode)), elims_ms: elims(i), plain: !!i.plain, captions: said[n] })), title: title || "Reel", scenes, pictures, effects, music: reelMusic(r) });
}
