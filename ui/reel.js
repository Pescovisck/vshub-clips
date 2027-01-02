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
  const used = item ? usedIn(item.key) : [];
  const usedBadge = used.length ? `<span class="pk-used" title="${esc(`${tr("Used in")}: ${used.map((u) => u.title).join(", ")}`)}">${ico("check")}${esc(used.length > 1 ? tr("Used ({n})", { n: used.length }) : tr("Used"))}</span>` : "";
  return `<div class="ccard pick${used.length ? " used" : ""}" data-key="${esc(item?.key || "")}"><button class="pk" ${item ? 'aria-pressed="false"' : "disabled"}><span class="cc-v">${still}<i>${ms == null ? "Can't be read" : clock(ms)}</i><span class="pk-n" aria-hidden="true"></span>${usedBadge}</span>
      <span class="cc-b"><b>${esc(name)}</b>${small.map((t) => `<small>${esc(t)}</small>`).join("")}</span></button>
      <span class="pk-do"><button type="button" class="pk-play" aria-label="${esc(`${tr("Watch")} ${name}`)}" title="${esc(tr("Watch"))}">${ico("play")}</button>${item ? `<button type="button" class="pk-edit" aria-label="${esc(`${tr("Edit")} ${name}`)}" title="${esc(tr("Change where it starts and ends"))}">${ico("pencil")}</button>` : ""}</span></div>`;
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
  $$("[data-all]").forEach((btn) => {
    const keys = btn.dataset.keys ? btn.dataset.keys.split("\n").filter(Boolean) : [];
    const allIn = keys.length > 0 && keys.every((k) => at.has(k));
    btn.setAttribute("aria-pressed", allIn);
    btn.innerHTML = allIn ? `${ico("list-x")}${esc(tr("Remove all"))}` : `${ico("list-plus")}${esc(tr("Add all {n}", { n: keys.length }))}`;
  });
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
  const where = m.s.map ? mapLook(m.s.map).title : "", used = usedIn(item.key);
  box.innerHTML = `<div class="cn-v"></div>
    <div class="cn-b"><h2>${esc(momentName(m))}</h2><p>${esc(momentWhy(m))}.<br>${where ? esc(where) + ", " : ""}${when(m.from_ms).day} ${when(m.from_ms).time}.</p>${usedNoteHtml(used)}${m.s.old ? `<div id="cn-elims"></div>` : ""}
      <div class="row"><button class="btn" id="cn-reel" data-key="${esc(item.key)}"></button><button class="btn" id="cn-edit">${ico("pencil")}Edit</button>${m.s.old ? "" : `<button class="btn" id="cn-match">${ico("swords")}Open the match</button>`}<button class="btn" id="cn-close">${ico("x")}Close</button></div></div>`;
  const seek = clipPlayer($(".cn-v", box), chunks, item.from, item.to);
  $("#cn-reel").onclick = () => toggleReel(item);
  $("#cn-close").onclick = closeClip;
  $$(".cn-used a", box).forEach((a) => (a.onclick = () => closeClip()));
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
const REEL_STYLES = [
  { id: "clean", label: "Clean", desc: "Crisp cuts and subtle zooms, no slow motion", impacts: false },
  { id: "montage", label: "Montage", desc: "Balanced slow-mo, zooms, and mixed transitions", impacts: true },
  { id: "hype", label: "Hype", desc: "Fast transitions, tight beat sync, punchy impacts", impacts: true },
];
const reelStyle = (r) => (REEL_STYLES.some((s) => s.id === r?.style) ? r.style : "montage");
const reelEffects = (r) => (r.effects != null ? !!r.effects : r.transitions !== false || !!r.slow || !!r.zoom);
function getReel() {
  if (!state.reel) {
    state.reel = { title: "", layout: null, effects: true, style: "montage", impacts: true, captions: false, music: null, items: [] };
    try { Object.assign(state.reel, JSON.parse(localStorage.getItem(REEL_KEY) || "{}")); } catch {}
    state.reel.effects = reelEffects(state.reel);
    state.reel.style = reelStyle(state.reel);
    if (typeof state.reel.impacts !== "boolean") state.reel.impacts = state.reel.style !== "clean";
    delete state.reel.transitions; delete state.reel.slow; delete state.reel.zoom;
    state.reel.items = state.reel.items.filter((i) => !i.off);
    state.reel.music = normMusic(state.reel.music);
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
  if (typeof oldMatches === "function" && state.old) {
    const om = oldMatches(state.old).find((s) => s.id === id);
    if (om?.elims) for (const e of om.elims) if (!e.gone) raw.push(e.at_ms - by);
  }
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
// Adds every moment in a day/folder to the reel (or removes them if all are already in).
function addGroupToReel(moments, label) {
  const seen = new Set();
  const items = [...moments].sort((a, b) => a.from_ms - b.from_ms).map(momentItem).filter((i) => { if (seen.has(i.key)) return false; seen.add(i.key); return true; });
  if (!items.length) return;
  const r = getReel(), keys = new Set(items.map((i) => i.key));
  const missing = items.filter((i) => !inReel(i));
  if (missing.length) {
    setReel([...r.items, ...missing], tr("Added {n} to your reel.", { n: plural(missing.length, "clip") }), r.items.length ? {} : { title: label });
  } else {
    setReel(r.items.filter((i) => !keys.has(i.key)), tr("Removed {n} from your reel.", { n: plural(items.length, "clip") }));
  }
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
      <div class="rl-f rl-cl" id="rl-cl"><label class="switch" id="rl-fx" title="${esc(tr("Transitions, slow motion, zoom and a fade to black on the last elim"))}"><input type="checkbox"><span>${esc(tr("Effects"))}</span></label><button class="btn small" id="rl-clear">${ico("trash-2")}${esc(tr("Clear"))}</button></div>
      <div class="rl-preset" id="rl-preset">
        <div class="seg rl-style" role="group" aria-label="${esc(tr("Style"))}">${REEL_STYLES.map((s) => `<button type="button" data-style="${s.id}" aria-pressed="false">${esc(tr(s.label))}</button>`).join("")}</div>
        <small class="sub rl-style-desc" id="rl-style-desc"></small>
        <label class="switch rl-opt" id="rl-imp" title="${esc(tr("Micro screen-shake, RGB split, and kill-flash on eliminations"))}"><input type="checkbox"><span>${esc(tr("Beat impact effects"))}</span></label>
      </div>${capPart()}</div>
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
  $$("[data-style]", $("#rl-preset")).forEach((b) => (b.onclick = () => {
    const def = REEL_STYLES.find((s) => s.id === b.dataset.style);
    if (!def) return;
    r.style = def.id;
    r.impacts = def.impacts;
    keepReel(); paintReel();
  }));
  $("#rl-imp input").onchange = (e) => { r.impacts = e.target.checked; keepReel(); };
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
  const presetEl = $("#rl-preset");
  if (presetEl) {
    const st = reelStyle(r);
    presetEl.hidden = !items.length || !r.effects;
    $$("[data-style]", presetEl).forEach((b) => { const on = b.dataset.style === st; b.setAttribute("aria-pressed", on); b.classList.toggle("active", on); });
    const desc = $("#rl-style-desc", presetEl);
    if (desc) desc.textContent = tr(REEL_STYLES.find((s) => s.id === st)?.desc || "");
    const impIn = $("#rl-imp input", presetEl);
    if (impIn) impIn.checked = !!r.impacts;
  }
  const hasElim = items.map((i) => !!r.effects && elimsOf(i).length > 0);
  el.innerHTML = items.map((i, n) => {
    const segs = r.effects && !i.plain ? spliceSegments(i.from, i.to, elimsOf(i)) : null;
    const trimmed = segs && segs.length > 1;
    const shownMs = trimmed ? segs.reduce((sum, s) => sum + (s.to - s.from), 0) : i.to - i.from;
    const durLbl = trimmed ? `${clock(shownMs)} · ${tr("trimmed")}` : clock(shownMs);
    return `<div class="rl-row" role="listitem" tabindex="0" data-n="${n}" aria-label="${n + 1}, ${esc(i.name)}. Up and down arrows move it, Enter edits it, Delete takes it out" title="Click to edit, drag to move"><span class="rl-i">${n + 1}</span><span class="cc-v">${stillTag(i.still, i.stillMs)}</span>
      <div class="rl-n"><b>${esc(i.name)}</b><small title="${esc(i.why)}">${esc(durLbl)}, ${esc(i.why)}</small></div>${hasElim[n] ? `<button class="rl-b" aria-pressed="${!i.plain}" aria-label="Effects in ${esc(i.name)}" title="${i.plain ? "No effects in this clip. Click to turn them on" : "With effects. Click to turn them off for this clip"}">${ico("sparkles")}</button>` : ""}<button class="rl-x" aria-label="Take ${esc(i.name)} out of the reel" title="Take out">${ico("x")}</button></div>`;
  }).join("")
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
  loadStills(el); reelSaving(); paintName(); reelThumbs(); capPaint(); capWork(); wireMusic.paintCoverage?.();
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
// getReel().music: { songs: [{ path, from }], balance } or null (legacy { path, from, balance } auto-upgraded).
// The songs come with the app or are the files in the music folder; "Add a file" copies one there.
const SONG_KINDS = ".mp3,.m4a,.aac,.wav,.flac,.ogg", SONG_TRY = 15;
const SONG_DUR = new Map();
const SONG_WAVE_CACHE = new Map();
const SONG_HITS_KEY = "vs.songHits";
let songBeatsLoaded = false;
const songHitsAll = () => (state.songHits ||= kept(SONG_HITS_KEY));
const clockPrecise = (ms) => {
  const safe = Math.max(0, Math.round(ms || 0));
  const m = Math.floor(safe / 60000);
  const s = Math.floor((safe % 60000) / 1000);
  const cs = Math.floor((safe % 1000) / 10);
  return `${m}:${String(s).padStart(2, "0")}.${String(cs).padStart(2, "0")}`;
};
const songHitsOf = (path) => {
  const arr = path ? songHitsAll()[clipName(path)] : null;
  return Array.isArray(arr) ? arr.filter((n) => Number.isFinite(n) && n >= 0).sort((a, b) => a - b) : [];
};
function setSongHits(path, arr) {
  if (!path) return;
  const all = songHitsAll(), k = clipName(path);
  const clean = [...new Set(arr.map((n) => Math.max(0, Math.round(n))))].sort((a, b) => a - b);
  if (clean.length) all[k] = clean; else delete all[k];
  keepAll(SONG_HITS_KEY, all, 500);
  invoke("set_song_beats", { name: k, hitsMs: clean }).catch(() => {});
}
async function syncSongBeats() {
  if (songBeatsLoaded) return;
  try {
    const disk = await invoke("get_song_beats");
    songBeatsLoaded = true;
    const all = songHitsAll();
    let changed = false;
    // Migrate any legacy localStorage-only entries onto beats.json.
    for (const [k, v] of Object.entries(all)) {
      if (!disk?.[k] && Array.isArray(v) && v.length) {
        const clean = [...new Set(v.map((n) => Math.max(0, Math.round(n))).filter((n) => Number.isFinite(n) && n >= 0))].sort((a, b) => a - b);
        if (clean.length) invoke("set_song_beats", { name: k, hitsMs: clean }).catch(() => {});
      }
    }
    // Disk beats are the source of truth when present.
    if (disk && typeof disk === "object") {
      for (const [k, v] of Object.entries(disk)) {
        if (Array.isArray(v) && v.length) {
          all[k] = v.filter((n) => Number.isFinite(n) && n >= 0).sort((a, b) => a - b);
          changed = true;
        }
      }
    }
    if (changed) keepAll(SONG_HITS_KEY, all, 500);
  } catch {}
}
function openBeatEditor(entry, songName, onDone) {
  $$("#rl-audio, #rl-try").forEach((a) => a.pause());
  const box = document.createElement("dialog");
  box.className = "clip-now beat-dlg";
  box.setAttribute("aria-label", tr("Edit beats"));
  box.innerHTML = `<div class="bt-head">
      <div class="bt-title"><h2>${esc(tr("Edit beats"))}</h2><p><b>${esc(songName)}</b> · ${esc(tr("Saved for this song — reused in every reel."))}</p></div>
      <span class="bt-bpm" id="bt-bpm" hidden></span>
      <span class="bt-count" id="bt-count"></span>
      <button type="button" class="rl-q-btn" id="bt-x" aria-label="${esc(tr("Close"))}" title="${esc(tr("Close"))}">${ico("x")}</button>
    </div>
    <div class="bt-zoom">
      <span class="bt-zlabel">${esc(tr("Zoom"))}</span>
      <div class="seg bt-zbtns" role="group" aria-label="${esc(tr("Zoom"))}">
        ${[1, 2, 4, 8].map((z) => `<button type="button" data-zoom="${z}" class="${z === 1 ? "active" : ""}" aria-pressed="${z === 1}">${z}×</button>`).join("")}
      </div>
      <input type="range" id="bt-pan" min="0" max="0" value="0" step="10" disabled aria-label="Scroll waveform">
      <small class="sub">${esc(tr("Click to seek · Drag markers · Double-click to add"))}</small>
    </div>
    <div class="bt-wave-wrap">
      <canvas id="bt-wave" class="bt-wave"></canvas>
      <div class="bt-loading" id="bt-loading">${esc(tr("Analyzing waveform…"))}</div>
    </div>
    <div class="bt-ctl">
      <button type="button" class="btn small" id="bt-play">${ico("play")}${esc(tr("Play"))}</button>
      <button type="button" class="btn small" id="bt-stop" aria-label="${esc(tr("Stop"))}" title="${esc(tr("Stop"))}">${ico("square", "solid")}</button>
      <button type="button" class="btn small" id="bt-back" aria-label="-5s" title="-5s">${ico("skip-back")}-5s</button>
      <button type="button" class="btn small" id="bt-fwd" aria-label="+5s" title="+5s">+5s${ico("skip-forward")}</button>
      <button type="button" class="btn small primary" id="bt-mark">${ico("target")}${esc(tr("Mark beat"))}</button>
      <button type="button" class="btn small" id="bt-auto">${ico("sparkles")}${esc(tr("Auto-detect"))}</button>
      <select id="bt-density" aria-label="Auto-detect density" disabled>
        <option value="1">${esc(tr("Every beat"))}</option>
        <option value="2">${esc(tr("Every 2 beats"))}</option>
        <option value="4" selected>${esc(tr("Every bar"))}</option>
        <option value="8">${esc(tr("Every 2 bars"))}</option>
      </select>
      <select id="bt-rate" aria-label="Playback speed">
        <option value="0.5">0.5×</option>
        <option value="0.75">0.75×</option>
        <option value="1" selected>1×</option>
        <option value="1.5">1.5×</option>
      </select>
      <span class="ct-time" id="bt-clock">0:00.00 / 0:00.00</span>
    </div>
    <div class="bt-sel" id="bt-sel"></div>
    <div class="bt-chips" id="bt-chips"></div>
    <div class="bt-foot">
      <button type="button" class="btn small ghost" id="bt-clear">${esc(tr("Clear all"))}</button>
      <span class="bt-hint sub">${esc(tr("Space play · B mark · Delete remove"))}</span>
      <button type="button" class="btn primary" id="bt-done">${ico("check")}${esc(tr("Done"))}</button>
    </div>
    <audio id="bt-audio" preload="auto"></audio>`;
  document.body.appendChild(box);

  const au = $("#bt-audio", box), canvas = $("#bt-wave", box), ctx = canvas.getContext("2d");
  const loadingEl = $("#bt-loading", box), bpmEl = $("#bt-bpm", box), countEl = $("#bt-count", box), playBtn = $("#bt-play", box);
  const panEl = $("#bt-pan", box), clockEl = $("#bt-clock", box), selEl = $("#bt-sel", box), chipsEl = $("#bt-chips", box);
  const autoBtn = $("#bt-auto", box), densityEl = $("#bt-density", box), clearBtn = $("#bt-clear", box), rateEl = $("#bt-rate", box);
  viewerSound(au); au.muted = false;
  au.src = fileSrc(entry.path);

  let peaks = null, autoHits = null, allBeats = [], downbeatPhase = 0, bpm = null, analyzing = true;
  let durMs = Math.round((SONG_DUR.get(entry.path) || 0) * 1000);
  let hits = [...songHitsOf(entry.path)];
  let selIdx = hits.length ? 0 : -1;
  let zoom = 1, viewStartMs = 0;
  let dragIdx = -1, scrubbing = false, previewEndMs = null, raf = 0, closed = false;
  const startFromMs = Math.round((entry.from || 0) * 1000);

  const visMs = () => (durMs > 0 ? Math.max(1000, durMs / zoom) : 1000);
  const maxViewStart = () => Math.max(0, durMs - visMs());
  const clampView = () => {
    const mv = maxViewStart();
    viewStartMs = Math.max(0, Math.min(mv, viewStartMs));
    panEl.max = Math.round(mv);
    panEl.value = Math.round(viewStartMs);
    panEl.disabled = zoom <= 1 || mv <= 0;
  };
  const centerOn = (ms) => {
    if (zoom <= 1 || durMs <= 0) return;
    viewStartMs = ms - visMs() / 2;
    clampView();
  };
  const msToX = (ms, w) => ((ms - viewStartMs) / visMs()) * w;
  const xToMs = (x, w) => Math.max(0, Math.min(durMs || 0, viewStartMs + (x / Math.max(1, w)) * visMs()));
  const save = () => {
    hits.sort((a, b) => a - b);
    setSongHits(entry.path, hits);
    countEl.textContent = hits.length ? tr("{n} saved beats", { n: hits.length }) : tr("Auto beats");
    clearBtn.disabled = !hits.length;
  };
  const findNearMarker = (x, w, tol = 10) => {
    let best = -1, bestD = tol + 1;
    for (let i = 0; i < hits.length; i++) {
      const d = Math.abs(msToX(hits[i], w) - x);
      if (d <= tol && d < bestD) { best = i; bestD = d; }
    }
    return best;
  };
  const seekTo = (ms, autoPlay = false) => {
    const clamped = Math.max(0, Math.min(durMs || 0, ms));
    previewEndMs = null;
    try { au.currentTime = clamped / 1000; } catch {}
    if (autoPlay) au.play().catch(() => {});
    updateClock();
    draw();
  };
  const previewMarker = (ms) => {
    const from = Math.max(0, ms - 1500);
    previewEndMs = Math.min(durMs || ms + 800, ms + 800);
    try { au.currentTime = from / 1000; } catch {}
    centerOn(ms);
    au.play().catch(() => {});
    updateClock();
    draw();
  };
  const updatePlayBtn = () => {
    playBtn.innerHTML = au.paused ? `${ico("play")}${esc(tr("Play"))}` : `${ico("pause")}${esc(tr("Pause"))}`;
  };
  const updateClock = () => {
    const cur = Math.round((au.currentTime || 0) * 1000);
    clockEl.textContent = `${clockPrecise(cur)} / ${clockPrecise(durMs)}`;
  };
  const paintSel = () => {
    if (selIdx < 0 || selIdx >= hits.length) {
      selEl.innerHTML = `<span class="sub">${esc(tr("Select a marker to fine-tune or preview."))}</span>`;
      return;
    }
    const ms = hits[selIdx];
    selEl.innerHTML = `<div class="bt-sel-nav">
        <button type="button" class="btn small" id="bt-prev" ${selIdx === 0 ? "disabled" : ""} aria-label="${esc(tr("Prev"))}" title="${esc(tr("Prev"))}">${ico("chevron-left")}</button>
        <b class="bt-sel-t">${clockPrecise(ms)}</b>
        <button type="button" class="btn small" id="bt-next" ${selIdx >= hits.length - 1 ? "disabled" : ""} aria-label="${esc(tr("Next"))}" title="${esc(tr("Next"))}">${ico("chevron-right")}</button>
      </div>
      <div class="bt-sel-nudge">
        ${[-200, -50, 50, 200].map((d) => `<button type="button" class="btn small" data-nudge="${d}">${d > 0 ? `+${d / 1000}s` : `${d / 1000}s`}</button>`).join("")}
      </div>
      <div class="bt-sel-do">
        <button type="button" class="btn small" id="bt-preview">${ico("play")}${esc(tr("Preview"))}</button>
        <button type="button" class="btn small" id="bt-del">${ico("trash-2")}${esc(tr("Delete"))}</button>
      </div>`;
    $("#bt-prev", selEl).onclick = () => { if (selIdx > 0) { selIdx--; centerOn(hits[selIdx]); paintSel(); paintChips(); draw(); } };
    $("#bt-next", selEl).onclick = () => { if (selIdx < hits.length - 1) { selIdx++; centerOn(hits[selIdx]); paintSel(); paintChips(); draw(); } };
    $$("[data-nudge]", selEl).forEach((b) => (b.onclick = () => {
      const target = Math.max(0, Math.min(durMs || 0, hits[selIdx] + +b.dataset.nudge));
      hits[selIdx] = Math.round(target);
      const val = hits[selIdx];
      hits.sort((a, c) => a - c);
      selIdx = hits.indexOf(val);
      save(); paintSel(); paintChips(); draw();
    }));
    $("#bt-preview", selEl).onclick = () => previewMarker(hits[selIdx]);
    $("#bt-del", selEl).onclick = () => deleteSelected();
  };
  const paintChips = () => {
    chipsEl.innerHTML = hits.map((ms, i) => `<span class="bt-chip${i === selIdx ? " on" : ""}"><button type="button" class="bt-chip-go" data-cgo="${i}">${clockPrecise(ms)}</button><button type="button" class="bt-chip-rm" data-crm="${i}" aria-label="${esc(tr("Remove"))}">${ico("x")}</button></span>`).join("");
    $$("[data-cgo]", chipsEl).forEach((b) => (b.onclick = () => {
      selIdx = +b.dataset.cgo;
      paintSel(); paintChips();
      previewMarker(hits[selIdx]);
    }));
    $$("[data-crm]", chipsEl).forEach((b) => (b.onclick = () => {
      const i = +b.dataset.crm;
      hits.splice(i, 1);
      if (selIdx >= hits.length) selIdx = hits.length - 1;
      else if (i < selIdx) selIdx--;
      save(); paintSel(); paintChips(); draw();
    }));
    chipsEl.querySelector(".bt-chip.on")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  };
  const addMarker = (ms) => {
    const clean = Math.max(0, Math.min(durMs || Math.round(ms), Math.round(ms)));
    const dup = hits.findIndex((h) => Math.abs(h - clean) < 150);
    if (dup >= 0) { selIdx = dup; paintSel(); paintChips(); draw(); return; }
    hits.push(clean);
    hits.sort((a, b) => a - b);
    selIdx = hits.indexOf(clean);
    save(); paintSel(); paintChips(); draw();
  };
  const deleteSelected = () => {
    if (selIdx < 0 || selIdx >= hits.length) return;
    hits.splice(selIdx, 1);
    if (selIdx >= hits.length) selIdx = hits.length - 1;
    save(); paintSel(); paintChips(); draw();
  };
  const draw = () => {
    const rect = canvas.getBoundingClientRect();
    const w = Math.max(100, Math.round(rect.width)), h = Math.max(100, Math.round(rect.height));
    const dpr = Math.max(1, Math.min(2, window.devicePixelRatio || 1));
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr);
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = "#0F1014";
    ctx.fillRect(0, 0, w, h);

    const rulerH = 22, waveH = h - rulerH - 6, midY = 6 + waveH / 2;
    const vs = viewStartMs, vm = visMs(), ve = vs + vm;

    // Dim the region skipped by "Starts at".
    if (startFromMs > 0 && durMs > 0) {
      const sx = Math.max(0, Math.min(w, msToX(startFromMs, w)));
      if (sx > 0) {
        ctx.fillStyle = "rgba(0,0,0,0.45)";
        ctx.fillRect(0, 0, sx, h - rulerH);
        ctx.strokeStyle = "rgba(255,255,255,0.28)";
        ctx.lineWidth = 1;
        ctx.beginPath(); ctx.moveTo(sx, 0); ctx.lineTo(sx, h - rulerH); ctx.stroke();
      }
    }

    // Tempo gridlines (behind waveform)
    if (allBeats?.length && durMs > 0) {
      for (let i = 0; i < allBeats.length; i++) {
        const ms = allBeats[i];
        if (ms < vs - 100 || ms > ve + 100) continue;
        const gx = msToX(ms, w);
        const isBar = ((i - downbeatPhase) % 4 + 4) % 4 === 0;
        ctx.strokeStyle = isBar ? "rgba(255,255,255,0.14)" : "rgba(255,255,255,0.05)";
        ctx.lineWidth = 1;
        ctx.beginPath(); ctx.moveTo(gx, 0); ctx.lineTo(gx, h - rulerH); ctx.stroke();
      }
    }

    // Center line
    ctx.strokeStyle = "rgba(255,255,255,0.08)";
    ctx.lineWidth = 1;
    ctx.beginPath(); ctx.moveTo(0, midY); ctx.lineTo(w, midY); ctx.stroke();

    // Waveform bars
    if (peaks?.length && durMs > 0) {
      const n = peaks.length;
      const barStep = 3;
      for (let x = 0; x < w; x += barStep) {
        const t0 = vs + (x / w) * vm;
        const t1 = vs + ((x + barStep) / w) * vm;
        const i0 = Math.max(0, Math.floor((t0 / durMs) * n));
        const i1 = Math.min(n, Math.max(i0 + 1, Math.ceil((t1 / durMs) * n)));
        let peak = 0;
        for (let i = i0; i < i1; i++) if (peaks[i] > peak) peak = peaks[i];
        const amp = Math.max(2, (peak / 255) * (waveH * 0.45));
        ctx.fillStyle = t0 < startFromMs ? "#343746" : "#5D6BFF";
        ctx.fillRect(x, midY - amp, 2, amp * 2);
      }
    }

    // Ruler
    ctx.fillStyle = "#171820";
    ctx.fillRect(0, h - rulerH, w, rulerH);
    ctx.strokeStyle = "rgba(255,255,255,0.12)";
    ctx.beginPath(); ctx.moveTo(0, h - rulerH + 0.5); ctx.lineTo(w, h - rulerH + 0.5); ctx.stroke();
    if (durMs > 0) {
      const stepChoices = [1000, 2000, 5000, 10000, 15000, 30000, 60000];
      const tickStep = stepChoices.find((s) => (vm / s) <= 10) || 60000;
      ctx.fillStyle = "#9BA0B4";
      ctx.font = '11px "JetBrains Mono", ui-monospace, monospace';
      ctx.textBaseline = "middle";
      const firstTick = Math.ceil(vs / tickStep) * tickStep;
      for (let t = firstTick; t <= ve; t += tickStep) {
        const tx = msToX(t, w);
        ctx.strokeStyle = "rgba(255,255,255,0.18)";
        ctx.beginPath(); ctx.moveTo(tx, h - rulerH); ctx.lineTo(tx, h - rulerH + 5); ctx.stroke();
        if (tx < w - 34) ctx.fillText(clock(t), tx + 3, h - rulerH / 2 + 1);
      }
    }

    // Beat markers
    for (let i = 0; i < hits.length; i++) {
      const ms = hits[i];
      if (ms < vs - 200 || ms > ve + 200) continue;
      const mx = msToX(ms, w);
      const on = i === selIdx;
      ctx.strokeStyle = on ? "#FF3358" : "#FFE600";
      ctx.lineWidth = on ? 2.5 : 1.75;
      ctx.beginPath(); ctx.moveTo(mx, 0); ctx.lineTo(mx, h - rulerH); ctx.stroke();
      ctx.fillStyle = on ? "#FF3358" : "#FFE600";
      ctx.beginPath(); ctx.moveTo(mx, 1); ctx.lineTo(mx + 6, 8); ctx.lineTo(mx, 15); ctx.lineTo(mx - 6, 8); ctx.closePath(); ctx.fill();
      if (on) {
        const tag = clockPrecise(ms);
        ctx.font = '700 10.5px "JetBrains Mono", ui-monospace, monospace';
        const tw = ctx.measureText(tag).width + 8;
        const tx = Math.max(2, Math.min(w - tw - 2, mx - tw / 2));
        ctx.fillStyle = "#FF3358";
        ctx.fillRect(tx, 17, tw, 16);
        ctx.fillStyle = "#FFF";
        ctx.fillText(tag, tx + 4, 25);
      }
    }

    // Playhead
    const cur = (au.currentTime || 0) * 1000;
    if (durMs > 0 && cur >= vs && cur <= ve) {
      const px = msToX(cur, w);
      ctx.strokeStyle = "#FFFFFF";
      ctx.lineWidth = 2;
      ctx.beginPath(); ctx.moveTo(px, 0); ctx.lineTo(px, h); ctx.stroke();
    }
  };
  const tick = () => {
    if (closed) return;
    if (!au.paused) {
      const cur = (au.currentTime || 0) * 1000;
      if (previewEndMs != null && cur >= previewEndMs) {
        previewEndMs = null;
        au.pause();
      }
      if (zoom > 1 && (cur < viewStartMs || cur > viewStartMs + visMs() * 0.92)) {
        viewStartMs = cur - visMs() * 0.12;
        clampView();
      }
      updateClock();
      draw();
      raf = requestAnimationFrame(tick);
    } else {
      raf = 0;
    }
  };
  const startRaf = () => { if (!raf && !closed) raf = requestAnimationFrame(tick); };
  const setZoom = (next, anchorMs) => {
    const z = Math.max(1, Math.min(8, next));
    const anchor = anchorMs ?? (au.currentTime || 0) * 1000;
    const ratio = (anchor - viewStartMs) / visMs();
    zoom = z;
    viewStartMs = anchor - ratio * visMs();
    clampView();
    $$("[data-zoom]", box).forEach((b) => { const on = +b.dataset.zoom === zoom; b.setAttribute("aria-pressed", on); b.classList.toggle("active", on); });
    draw();
  };

  $$("[data-zoom]", box).forEach((b) => (b.onclick = () => setZoom(+b.dataset.zoom)));
  panEl.oninput = () => { viewStartMs = +panEl.value; draw(); };
  rateEl.onchange = () => { au.playbackRate = +rateEl.value || 1; };
  playBtn.onclick = () => {
    if (au.paused) { previewEndMs = null; au.play().catch(() => toast("That song can't be played here.")); }
    else au.pause();
  };
  $("#bt-stop", box).onclick = () => { au.pause(); seekTo(startFromMs, false); };
  $("#bt-back", box).onclick = () => seekTo((au.currentTime || 0) * 1000 - 5000, !au.paused);
  $("#bt-fwd", box).onclick = () => seekTo((au.currentTime || 0) * 1000 + 5000, !au.paused);
  $("#bt-mark", box).onclick = () => addMarker((au.currentTime || 0) * 1000);
  autoBtn.onclick = async () => {
    if (!autoHits) return;
    const stride = Math.max(1, +densityEl.value || 4);
    const picked = allBeats.length >= 4
      ? allBeats.filter((_, i) => i >= (downbeatPhase % stride) && (i - (downbeatPhase % stride)) % stride === 0)
      : autoHits;
    if (!picked.length) { toast(esc(tr("No clear beats found automatically. Click or press B to mark beats."))); return; }
    if (hits.length) {
      const ok = await confirmModal({
        title: tr("Replace beats?"),
        message: tr("Replace your {n} marked beats with auto-detected drops?", { n: hits.length }),
        confirmLabel: tr("Replace"),
      });
      if (!ok) return;
    }
    hits = [...picked];
    selIdx = hits.length ? 0 : -1;
    save(); paintSel(); paintChips(); draw();
  };
  clearBtn.onclick = () => {
    hits = []; selIdx = -1;
    save(); paintSel(); paintChips(); draw();
  };
  $("#bt-x", box).onclick = $("#bt-done", box).onclick = () => box.close();

  canvas.onpointerdown = (e) => {
    if (e.button !== 0 || durMs <= 0) return;
    const rect = canvas.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const idx = findNearMarker(x, rect.width, 10);
    canvas.setPointerCapture(e.pointerId);
    if (idx >= 0) {
      dragIdx = idx; selIdx = idx;
      paintSel(); paintChips(); draw();
    } else {
      scrubbing = true;
      seekTo(xToMs(x, rect.width), false);
    }
  };
  canvas.onpointermove = (e) => {
    const rect = canvas.getBoundingClientRect();
    const x = e.clientX - rect.left;
    if (dragIdx >= 0) {
      hits[dragIdx] = Math.round(xToMs(x, rect.width));
      draw();
      return;
    }
    if (scrubbing) {
      seekTo(xToMs(x, rect.width), false);
      return;
    }
    canvas.style.cursor = findNearMarker(x, rect.width, 10) >= 0 ? "ew-resize" : "crosshair";
  };
  const endPointer = () => {
    if (dragIdx >= 0) {
      const val = hits[dragIdx];
      hits.sort((a, b) => a - b);
      selIdx = hits.indexOf(val);
      dragIdx = -1;
      save(); paintSel(); paintChips(); draw();
    }
    scrubbing = false;
  };
  canvas.onpointerup = canvas.onpointercancel = endPointer;
  canvas.ondblclick = (e) => {
    if (durMs <= 0) return;
    const rect = canvas.getBoundingClientRect();
    addMarker(xToMs(e.clientX - rect.left, rect.width));
  };
  canvas.oncontextmenu = (e) => {
    e.preventDefault();
    const rect = canvas.getBoundingClientRect();
    const idx = findNearMarker(e.clientX - rect.left, rect.width, 12);
    if (idx >= 0) {
      hits.splice(idx, 1);
      if (selIdx >= hits.length) selIdx = hits.length - 1;
      else if (idx < selIdx) selIdx--;
      save(); paintSel(); paintChips(); draw();
    }
  };
  canvas.onwheel = (e) => {
    if (durMs <= 0) return;
    e.preventDefault();
    const rect = canvas.getBoundingClientRect();
    const anchor = xToMs(e.clientX - rect.left, rect.width);
    const levels = [1, 2, 4, 8];
    const cur = levels.indexOf(zoom) >= 0 ? levels.indexOf(zoom) : 0;
    const next = levels[Math.max(0, Math.min(levels.length - 1, cur + (e.deltaY < 0 ? 1 : -1)))];
    if (next !== zoom) setZoom(next, anchor);
  };

  const onKey = (e) => {
    if (e.target.tagName === "INPUT" || e.target.tagName === "SELECT" || e.target.tagName === "TEXTAREA") return;
    if (e.code === "Space") { e.preventDefault(); playBtn.click(); }
    else if (e.code === "KeyB") { e.preventDefault(); $("#bt-mark", box).click(); }
    else if (e.code === "ArrowLeft") { e.preventDefault(); seekTo((au.currentTime || 0) * 1000 - (e.shiftKey ? 5000 : 1000), !au.paused); }
    else if (e.code === "ArrowRight") { e.preventDefault(); seekTo((au.currentTime || 0) * 1000 + (e.shiftKey ? 5000 : 1000), !au.paused); }
    else if (e.code === "BracketLeft" && selIdx > 0) { e.preventDefault(); selIdx--; centerOn(hits[selIdx]); paintSel(); paintChips(); draw(); }
    else if (e.code === "BracketRight" && selIdx < hits.length - 1) { e.preventDefault(); selIdx++; centerOn(hits[selIdx]); paintSel(); paintChips(); draw(); }
    else if ((e.code === "Delete" || e.code === "Backspace") && selIdx >= 0) { e.preventDefault(); deleteSelected(); }
  };
  box.addEventListener("keydown", onKey);
  box.addEventListener("click", (e) => { if (e.target === box) box.close(); });
  au.onloadedmetadata = () => {
    if (isFinite(au.duration) && au.duration > 0) {
      durMs = Math.round(au.duration * 1000);
      SONG_DUR.set(entry.path, au.duration);
    }
    try { au.currentTime = startFromMs / 1000; } catch {}
    clampView(); updateClock(); draw();
  };
  au.onplay = () => { updatePlayBtn(); startRaf(); };
  au.onpause = au.onended = () => { previewEndMs = null; updatePlayBtn(); updateClock(); draw(); };

  const ro = new ResizeObserver(() => draw());
  ro.observe(canvas);
  box.addEventListener("close", () => {
    closed = true;
    if (raf) cancelAnimationFrame(raf);
    ro.disconnect();
    box.removeEventListener("keydown", onKey);
    au.pause(); au.removeAttribute("src"); au.load();
    box.remove();
    onDone?.();
  });

  countEl.textContent = hits.length ? tr("{n} saved beats", { n: hits.length }) : tr("Auto beats");
  clearBtn.disabled = !hits.length;
  autoBtn.disabled = true;
  clampView(); updateClock(); paintSel(); paintChips();
  box.showModal();
  draw();

  const cached = SONG_WAVE_CACHE.get(entry.path);
  const applyAnalysis = (res) => {
    if (closed) return;
    analyzing = false;
    loadingEl.hidden = true;
    if (res) {
      peaks = res.peaks;
      autoHits = res.auto_hits_ms || [];
      allBeats = res.all_beats_ms || [];
      downbeatPhase = res.downbeat_phase || 0;
      bpm = res.bpm || null;
      if (bpm) {
        bpmEl.textContent = tr("{bpm} BPM", { bpm: Math.round(bpm) });
        bpmEl.hidden = false;
      } else {
        bpmEl.hidden = true;
      }
      densityEl.disabled = allBeats.length < 4;
      if (!durMs && res.dur_ms) durMs = res.dur_ms;
      autoBtn.disabled = false;
    }
    clampView(); updateClock(); draw();
  };
  if (cached) applyAnalysis(cached);
  else {
    invoke("analyze_song_beats", { path: entry.path })
      .then((res) => { SONG_WAVE_CACHE.set(entry.path, res); applyAnalysis(res); })
      .catch(() => {
        if (closed) return;
        analyzing = false;
        loadingEl.textContent = tr("Couldn't analyze waveform.");
      });
  }
}
const effectiveMatchEnd = (m) => {
  if (!m?.songs?.length) return false;
  if (m.matchEnd != null) return !!m.matchEnd;
  return !m.songs[m.songs.length - 1].path.toLowerCase().endsWith(".ogg");
};
function normMusic(m) {
  if (!m) return null;
  const extra = {};
  if (typeof m.matchEnd === "boolean") extra.matchEnd = m.matchEnd;
  if (typeof m.syncBeats === "boolean") extra.syncBeats = m.syncBeats;
  extra.reorderClips = m.reorderClips == null ? true : !!m.reorderClips;
  if (Array.isArray(m.songs)) {
    const songs = m.songs.filter((s) => s?.path).map((s) => ({ path: s.path, from: Math.max(0, Number(s.from) || 0) }));
    return songs.length ? { songs, balance: Number.isFinite(m.balance) ? m.balance : 0.5, ...extra } : null;
  }
  if (m.path) return { songs: [{ path: m.path, from: Math.max(0, Number(m.from) || 0) }], balance: Number.isFinite(m.balance) ? m.balance : 0.5, ...extra };
  return null;
}
function reelMusic(r) {
  const m = normMusic(r.music);
  if (!m) return null;
  const [first, ...rest] = m.songs;
  return {
    path: first.path,
    from_ms: Math.round(first.from * 1000),
    balance: m.balance,
    match_end: effectiveMatchEnd(m),
    sync_beats: !!m.syncBeats,
    reorder_clips: m.reorderClips !== false,
    hits_ms: songHitsOf(first.path),
    extra: rest.map((s) => ({ path: s.path, from_ms: Math.round(s.from * 1000), hits_ms: songHitsOf(s.path) })),
  };
}
const songDurPending = new Set();
function probeSongDur(path, done) {
  if (!path || SONG_DUR.has(path) || songDurPending.has(path)) return;
  songDurPending.add(path);
  const a = document.createElement("audio");
  a.preload = "metadata";
  const finish = () => { songDurPending.delete(path); a.removeAttribute("src"); a.load(); };
  a.onloadedmetadata = () => { if (isFinite(a.duration) && a.duration > 0) SONG_DUR.set(path, a.duration); finish(); done?.(); };
  a.onerror = finish;
  a.src = fileSrc(path);
}
const musicPicker = () => `<div class="rl-songs" id="rl-songs" role="group" aria-label="${esc(tr("Music"))}"></div>
      <div class="rl-q" id="rl-q" hidden></div>
      <div class="rl-f rl-on" id="rl-on" hidden><div class="rl-lh"><b id="rl-now"></b><button class="btn small" id="rl-hear">${ico("play")}${esc(tr("Listen"))}</button></div>
      <div class="rl-mix"><label for="rl-at">${esc(tr("Starts at"))}</label><input type="range" id="rl-at" min="0" max="0" step="0.1"><output id="rl-at-t" for="rl-at"></output>
        <label for="rl-bal">${esc(tr("Game"))}</label><input type="range" id="rl-bal" min="0" max="1" step="0.05" aria-label="Balance between game and music"><span>${esc(tr("Music"))}</span></div>
      <label class="switch rl-opt" id="rl-end-w" title="${esc(tr("Splices the song so its real outro ends with the video"))}"><input type="checkbox" id="rl-end"><span>${esc(tr("Match song ending"))}</span></label>
      <label class="switch rl-opt" id="rl-sync-w" title="${esc(tr("Adjusts clip cuts so eliminations land on music hits"))}"><input type="checkbox" id="rl-sync"><span>${esc(tr("Sync elims to beats"))}</span></label>
      <div class="rl-hits" id="rl-hits" hidden></div>
      <p id="rl-mine" hidden>Pick music you're allowed to post. Other songs can get a video muted or blocked.</p></div>
      <input type="file" id="rl-file" accept="${SONG_KINDS}" hidden><audio id="rl-audio" preload="metadata"></audio><audio id="rl-try" preload="none"></audio>`;
async function wireMusic() {
  const r = getReel(), hear = $("#rl-hear"), at = $("#rl-at"), bal = $("#rl-bal"), au = $("#rl-audio"), file = $("#rl-file"), menu = $("#rl-songs"), qEl = $("#rl-q"), tryIt = $("#rl-try");
  for (const a of [au, tryIt]) { viewerSound(a); a.muted = false; }
  let songs = [], adding = false, activeIdx = 0;
  const curMusic = () => (r.music = normMusic(r.music));
  const time = () => { $("#rl-at-t").textContent = clock(at.value * 1000); at.setAttribute("aria-valuetext", clock(at.value * 1000)); };
  const paintCoverage = () => {
    if (!qEl || !qEl.isConnected) return;
    const m = curMusic();
    qEl.hidden = !m;
    if (!m) { qEl.innerHTML = ""; return; }
    let knownAll = true, musicMs = 0;
    for (const s of m.songs) {
      const d = SONG_DUR.get(s.path);
      if (d == null) { knownAll = false; probeSongDur(s.path, paintQueue); }
      else musicMs += Math.max(0, (d - (s.from || 0)) * 1000);
    }
    const videoMs = reelMs(r);
    const sumEl = $(".rl-q-sum", qEl);
    if (!sumEl) return;
    if (!knownAll || videoMs <= 0) {
      sumEl.className = "rl-q-sum";
      sumEl.innerHTML = `<span>${esc(tr("Playlist"))} (${m.songs.length})</span>`;
      return;
    }
    const ok = musicMs >= videoMs;
    sumEl.className = `rl-q-sum ${ok ? "ok" : "short"}`;
    sumEl.innerHTML = `<span>${esc(tr("Music {m} / Video {v}", { m: clock(musicMs), v: clock(videoMs) }))}</span><b>${esc(tr(ok ? "Covers the video" : "Add more songs to cover the video"))}</b>`;
  };
  const paintQueue = () => {
    if (!qEl || !qEl.isConnected) return;
    const m = curMusic();
    qEl.hidden = !m;
    if (!m) { qEl.innerHTML = ""; return; }
    if (activeIdx >= m.songs.length) activeIdx = Math.max(0, m.songs.length - 1);
    const rows = m.songs.map((entry, idx) => {
      const info = songs.find((s) => s.path === entry.path);
      const dur = SONG_DUR.get(entry.path);
      const durTxt = dur != null ? clock(Math.max(0, (dur - (entry.from || 0)) * 1000)) : "…";
      return `<div class="rl-q-row">
        <button type="button" class="rl-q-pick" data-qpick="${idx}" aria-pressed="${idx === activeIdx}">
          <span class="sg-num">${idx + 1}</span>
          <span class="rl-q-name">${esc(info?.name || entry.path.split(/[\\/]/).pop())}</span>
          <span class="rl-q-dur">${durTxt}</span>
        </button>
        ${m.songs.length > 1 ? `<button type="button" class="rl-q-btn" data-qup="${idx}" ${idx === 0 ? "disabled" : ""} aria-label="${esc(tr("Move up"))}" title="${esc(tr("Move up"))}">${ico("arrow-up")}</button><button type="button" class="rl-q-btn" data-qdn="${idx}" ${idx === m.songs.length - 1 ? "disabled" : ""} aria-label="${esc(tr("Move down"))}" title="${esc(tr("Move down"))}">${ico("arrow-down")}</button>` : ""}
        <button type="button" class="rl-q-btn" data-qrm="${idx}" aria-label="${esc(tr("Remove"))}" title="${esc(tr("Remove"))}">${ico("x")}</button>
      </div>`;
    }).join("");
    qEl.innerHTML = `<div class="rl-q-sum"></div><div class="rl-q-list">${rows}</div>`;
    paintCoverage();
    $$("[data-qpick]", qEl).forEach((b) => (b.onclick = () => { activeIdx = +b.dataset.qpick; paint(); }));
    $$("[data-qup]", qEl).forEach((b) => (b.onclick = () => {
      const i = +b.dataset.qup; if (i <= 0) return;
      [m.songs[i - 1], m.songs[i]] = [m.songs[i], m.songs[i - 1]];
      if (activeIdx === i) activeIdx = i - 1; else if (activeIdx === i - 1) activeIdx = i;
      keepReel(); list(); paint();
    }));
    $$("[data-qdn]", qEl).forEach((b) => (b.onclick = () => {
      const i = +b.dataset.qdn; if (i >= m.songs.length - 1) return;
      [m.songs[i + 1], m.songs[i]] = [m.songs[i], m.songs[i + 1]];
      if (activeIdx === i) activeIdx = i + 1; else if (activeIdx === i + 1) activeIdx = i;
      keepReel(); list(); paint();
    }));
    $$("[data-qrm]", qEl).forEach((b) => (b.onclick = () => {
      const i = +b.dataset.qrm;
      m.songs.splice(i, 1);
      r.music = m.songs.length ? m : null;
      if (activeIdx >= m.songs.length) activeIdx = Math.max(0, m.songs.length - 1);
      keepReel(); list(); paint();
    }));
  };
  wireMusic.paintCoverage = paintCoverage;
  const endBox = $("#rl-end"), syncBox = $("#rl-sync"), hitsEl = $("#rl-hits");
  const paintMiniWave = () => {
    const wrap = $("#rl-mini-wrap", hitsEl);
    const canvas = $("#rl-mini-wave", hitsEl);
    const lbl = $("#rl-mini-lbl", hitsEl);
    if (!wrap || !canvas || !lbl) return;
    const m = curMusic(), active = m?.songs[activeIdx] || m?.songs[0];
    if (!active) return;
    const data = SONG_WAVE_CACHE.get(active.path);
    const customHits = songHitsOf(active.path);
    const useCustom = customHits.length > 0;
    const markers = useCustom ? customHits : (data?.auto_hits_ms || []);
    const durMs = Math.round((SONG_DUR.get(active.path) || 0) * 1000) || data?.dur_ms || 0;
    const startMs = Math.round((active.from || 0) * 1000);
    const rect = canvas.getBoundingClientRect();
    const w = Math.max(80, Math.round(rect.width)), h = Math.max(36, Math.round(rect.height));
    const dpr = Math.max(1, Math.min(2, window.devicePixelRatio || 1));
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr);
    }
    const ctx = canvas.getContext("2d");
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = "#0F1014";
    ctx.fillRect(0, 0, w, h);
    if (startMs > 0 && durMs > 0) {
      const sx = Math.max(0, Math.min(w, (startMs / durMs) * w));
      ctx.fillStyle = "rgba(0,0,0,0.45)";
      ctx.fillRect(0, 0, sx, h);
    }
    const midY = h / 2;
    ctx.strokeStyle = "rgba(255,255,255,0.08)";
    ctx.lineWidth = 1;
    ctx.beginPath(); ctx.moveTo(0, midY); ctx.lineTo(w, midY); ctx.stroke();
    if (data?.peaks?.length && durMs > 0) {
      const n = data.peaks.length;
      for (let x = 0; x < w; x += 2) {
        const i0 = Math.floor((x / w) * n);
        const i1 = Math.min(n, Math.max(i0 + 1, Math.ceil(((x + 2) / w) * n)));
        let pk = 0;
        for (let i = i0; i < i1; i++) if (data.peaks[i] > pk) pk = data.peaks[i];
        const amp = Math.max(1.5, (pk / 255) * (h * 0.42));
        ctx.fillStyle = (x / w) * durMs < startMs ? "#343746" : "#5D6BFF";
        ctx.fillRect(x, midY - amp, 1.5, amp * 2);
      }
      lbl.textContent = useCustom ? tr("{n} saved beats", { n: customHits.length }) : markers.length ? tr("{n} auto beats", { n: markers.length }) : "";
      lbl.hidden = !lbl.textContent;
    } else if (wrap.dataset.failed === "1") {
      lbl.textContent = tr("Couldn't analyze waveform.");
      lbl.hidden = false;
    } else {
      lbl.textContent = tr("Loading waveform…");
      lbl.hidden = false;
    }
    if (durMs > 0) {
      const col = useCustom ? "#FFE600" : "#22FF98";
      ctx.fillStyle = col;
      for (const ms of markers) {
        const mx = (ms / durMs) * w;
        if (mx >= 0 && mx <= w) ctx.fillRect(mx - 0.75, 0, 1.5, h);
      }
      if (au._path === active.path) {
        const px = ((au.currentTime || 0) * 1000 / durMs) * w;
        if (px >= 0 && px <= w) {
          ctx.fillStyle = "#FFFFFF";
          ctx.fillRect(px - 0.75, 0, 1.5, h);
        }
      }
    }
  };
  const paintHits = () => {
    if (!hitsEl) return;
    const m = curMusic(), active = m?.songs[activeIdx] || m?.songs[0];
    const show = !!(m && m.syncBeats && active);
    hitsEl.hidden = !show;
    if (!show) { hitsEl.innerHTML = ""; return; }
    const hits = songHitsOf(active.path);
    const activeInfo = songs.find((s) => s.path === active.path);
    hitsEl.innerHTML = `<label class="switch rl-opt" id="rl-reord-w" title="${esc(tr("Lets the app arrange your clips to match the song's beat gaps while keeping your final clip last"))}"><input type="checkbox" id="rl-reord" ${m.reorderClips !== false ? "checked" : ""}><span>${esc(tr("Reorder clips to fit beats"))}</span></label><button type="button" class="rl-mini-wrap" id="rl-mini-wrap" title="${esc(tr("Click to open the beat editor"))}"><canvas id="rl-mini-wave" class="rl-mini-wave"></canvas><span class="rl-mini-lbl" id="rl-mini-lbl"></span></button><div class="rl-hits-top"><button type="button" class="btn small primary" id="rl-edit-beats">${ico("zap")}${esc(tr("Edit beats"))}</button><span class="sub">${esc(hits.length ? tr("{n} saved beats", { n: hits.length }) : tr("Auto beats"))}</span>${hits.length ? `<button type="button" class="btn small ghost" id="rl-tap-clear">${esc(tr("Clear"))}</button>` : ""}</div><small class="sub">${esc(hits.length ? tr("Saved for this song — reused in every reel.") : tr("Open the waveform editor to skip, auto-detect, or fine-tune exact drops."))}</small>`;
    $("#rl-reord", hitsEl).onchange = (e) => { const cur = curMusic(); if (cur) { cur.reorderClips = e.target.checked; keepReel(); } };
    const openEd = () => openBeatEditor(active, activeInfo?.name || clipName(active.path), () => { list(); paintHits(); });
    $("#rl-edit-beats", hitsEl).onclick = openEd;
    $("#rl-mini-wrap", hitsEl).onclick = openEd;
    if ($("#rl-tap-clear", hitsEl)) $("#rl-tap-clear", hitsEl).onclick = () => { setSongHits(active.path, []); list(); paintHits(); };
    paintMiniWave();
    if (!SONG_WAVE_CACHE.has(active.path)) {
      const targetPath = active.path;
      invoke("analyze_song_beats", { path: targetPath })
        .then((res) => {
          SONG_WAVE_CACHE.set(targetPath, res);
          const nowM = curMusic(), nowA = nowM?.songs[activeIdx] || nowM?.songs[0];
          if (hitsEl.isConnected && nowA?.path === targetPath) paintMiniWave();
        })
        .catch(() => {
          const wrap = $("#rl-mini-wrap", hitsEl);
          if (wrap) { wrap.dataset.failed = "1"; paintMiniWave(); }
        });
    }
  };
  au.ontimeupdate = () => paintMiniWave();
  if (endBox) endBox.onchange = () => { const m = curMusic(); if (m) { m.matchEnd = endBox.checked; keepReel(); } };
  if (syncBox) syncBox.onchange = () => { const m = curMusic(); if (m) { m.syncBeats = syncBox.checked; keepReel(); paintHits(); } };
  function paint() {
    const m = curMusic();
    paintQueue();
    const selPaths = new Set((m?.songs || []).map((s) => s.path));
    $$("[data-song]", menu).forEach((b) => {
      const p = b.dataset.song;
      const on = p ? selPaths.has(p) : !m;
      b.setAttribute("aria-pressed", on);
      const badge = $(".sg-num", b);
      if (p) {
        const idx = (m?.songs || []).findIndex((s) => s.path === p);
        if (idx >= 0) {
          if (badge) badge.textContent = idx + 1;
          else b.insertAdjacentHTML("afterbegin", `<i class="sg-num">${idx + 1}</i>`);
        } else if (badge) badge.remove();
      }
    });
    $("#rl-on").hidden = !m;
    if (!m) { if (hitsEl) hitsEl.hidden = true; au.pause(); au.removeAttribute("src"); au._path = null; return; }
    const active = m.songs[activeIdx] || m.songs[0];
    const now = songs.find((s) => s.path === active?.path);
    $("#rl-now").textContent = $("#rl-now").title = now?.name || "";
    $("#rl-mine").hidden = !m.songs.some((entry) => !songs.find((s) => s.path === entry.path)?.mood);
    bal.value = m.balance;
    if (endBox) endBox.checked = effectiveMatchEnd(m);
    if (syncBox) syncBox.checked = !!m.syncBeats;
    if (au._path !== active.path || !au.src) {
      au._path = active.path;
      au.src = fileSrc(active.path);
      const d = SONG_DUR.get(active.path);
      at.max = d != null ? Math.max(0, d - 1).toFixed(1) : Math.max(active.from, 0);
    }
    at.value = active.from; time(); paintHits();
  }
  const toggleSong = (path) => {
    if (!path) { r.music = null; activeIdx = 0; keepReel(); paint(); return; }
    const m = curMusic() || { songs: [], balance: 0.5 };
    const idx = m.songs.findIndex((s) => s.path === path);
    if (idx >= 0) {
      m.songs.splice(idx, 1);
      r.music = m.songs.length ? m : null;
      if (activeIdx >= m.songs.length) activeIdx = Math.max(0, m.songs.length - 1);
    } else {
      m.songs.push({ path, from: 0 });
      r.music = m;
      activeIdx = m.songs.length - 1;
      probeSongDur(path, paintQueue);
    }
    keepReel(); paint();
  };
  // The list: a click adds or removes the song from the playlist, the button before it previews it.
  function list() {
    const m = curMusic();
    const row = (s) => {
      const idx = (m?.songs || []).findIndex((x) => x.path === s.path);
      const hc = songHitsOf(s.path).length;
      const badge = hc ? `<span class="sg-beats" title="${esc(tr("{n} saved beats", { n: hc }))}">${ico("zap")}${hc}</span>` : "";
      return `<div class="sg"><button class="sg-play" data-try="${esc(s.path)}" data-name="${esc(s.name)}">${ico("play", "solid")}</button><button class="sg-pick" data-song="${esc(s.path)}" aria-pressed="${idx >= 0}">${idx >= 0 ? `<i class="sg-num">${idx + 1}</i>` : ""}<span class="sg-name">${esc(s.name)}</span>${badge}</button></div>`;
    };
    const part = (name, all) => (all.length ? `<h4>${name}</h4>${all.map(row).join("")}` : "");
    const moods = [...new Set(songs.map((s) => s.mood).filter(Boolean))], top = menu.scrollTop;
    menu.innerHTML = `<div class="sg"><button class="sg-pick" data-song="" aria-pressed="${!m}">${esc(tr("No music"))}</button></div>${part(esc(tr("Your files")), songs.filter((s) => !s.mood))}${moods.map((md) => part(esc(md), songs.filter((s) => s.mood === md))).join("")}
      <div class="sg-do"><button class="btn small" id="sg-add">${ico("plus")}${esc(tr("Add a file"))}</button><button class="btn small" id="sg-dir">${ico("folder-open")}${esc(tr("Open my music folder"))}</button></div>`;
    menu.scrollTop = top; playing();
    $$("[data-song]", menu).forEach((b) => (b.onclick = () => toggleSong(b.dataset.song)));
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
    await syncSongBeats();
    const m = curMusic();
    if (m) {
      const keptSongs = m.songs.filter((entry) => songs.some((s) => s.path === entry.path));
      if (keptSongs.length !== m.songs.length) {
        r.music = keptSongs.length ? { ...m, songs: keptSongs } : null;
        if (activeIdx >= keptSongs.length) activeIdx = Math.max(0, keptSongs.length - 1);
        keepReel();
      }
    }
    if (menu.isConnected) { list(); paint(); }
  };
  au.onloadedmetadata = () => {
    const m = curMusic(), active = m?.songs[activeIdx];
    if (!active || !isFinite(au.duration)) return;
    SONG_DUR.set(active.path, au.duration);
    at.max = Math.max(0, au.duration - 1).toFixed(1);
    at.value = active.from;
    time();
    paintQueue();
  };
  au.onplay = au.onpause = () => { hear.innerHTML = au.paused ? `${ico("play")}Listen` : `${ico("square", "solid")}Stop`; };
  file.onchange = async () => {
    const f = file.files[0]; file.value = ""; if (!f) return;
    $("#sg-add").disabled = true; adding = true;
    try {
      const s = await invoke("add_music", new Uint8Array(await f.arrayBuffer()), { headers: { name: encodeURIComponent(f.name) } });
      const m = curMusic() || { songs: [], balance: 0.5 };
      if (!m.songs.some((x) => x.path === s.path)) { m.songs.push({ path: s.path, from: 0 }); activeIdx = m.songs.length - 1; }
      r.music = m; keepReel(); await load(); $("[aria-pressed=true]", menu)?.scrollIntoView({ block: "nearest" });
    } catch (e) { toast(esc(e?.message || e)); }
    adding = false; if ($("#sg-add")) $("#sg-add").disabled = false;
  };
  // Listening starts where the music will; dragging the bar moves along.
  const from = () => { au.currentTime = +at.value; };
  hear.onclick = () => { if (!au.paused) au.pause(); else { tryIt.pause(); from(); au.play().catch(() => toast("That song can't be played here.")); } };
  at.oninput = () => {
    const m = curMusic(), active = m?.songs[activeIdx]; if (!active) return;
    at.value = active.from; time(); keepReel(); paintCoverage(); paintMiniWave(); if (!au.paused) from();
  };
  bal.oninput = () => { const m = curMusic(); if (m) { m.balance = +bal.value; keepReel(); } };
  await load();
  // Files put into the folder by hand show up when the window is back.
  const back = () => { if (!menu.isConnected) { wireMusic.paintCoverage = null; window.removeEventListener("focus", back); } else if (!adding) load(); };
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
  const effects = reelEffects(r), style = reelStyle(r), impacts = !!r.impacts, elims = (i) => (effects && !i.plain ? elimsOf(i).map(Math.round) : []);
  // One clip keeps its map and time in the name of the file.
  if (on.length === 1) { const [i] = on; await invoke("render_clip", { id: i.id || null, path: i.path || null, fromMs: Math.round(i.from), toMs: Math.round(i.to), title, scene: scenes[0], pictures, music: reelMusic(r), effects, elimsMs: elims(i), plain: !!i.plain, captions: said[0], style, impacts }); return; }
  await invoke("render_reel", { items: on.map((i, n) => ({ id: i.id || null, path: i.path || null, from_ms: Math.round(i.from), to_ms: Math.round(i.to), scene: huds.indexOf(hudOf(i.mode)), elims_ms: elims(i), plain: !!i.plain, captions: said[n] })), title: title || "Reel", scenes, pictures, effects, music: reelMusic(r), style, impacts });
}
