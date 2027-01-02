"use strict";
// The Videos page: every clip and reel you've made, from the clips folder. What
// a file doesn't say about itself (what it was made from, whether you posted
// it) is remembered here, by its name.

// ------------------------------------------------------------- what's known about them
// By file name: { made: "clip" | "reel", maps, weapons, from, posted, yt, night }. `from`
// is the reel as it was, to open it again; `posted` is when you said so, and `yt`
// is { at, id } once the app published it (see ytOf). `night` is the
// matches a reel of the night is from: the first and last one's start.
const VIDEOS_KEY = "vs.videos", VIDEOS_FROM = 60; // how many keep their reel: matches don't keep their footage forever either
let _usedCache = null;
const videoNotes = () => (state.videoNotes ||= kept(VIDEOS_KEY));
function keepVideos() {
  _usedCache = null;
  const all = videoNotes();
  Object.values(all).filter((v) => v.from).slice(0, -VIDEOS_FROM).forEach((v) => delete v.from);
  if (keepAll(VIDEOS_KEY, all, 5000)) return;
  // No room: what was posted matters more than opening a reel again.
  Object.values(all).forEach((v) => delete v.from); keepAll(VIDEOS_KEY, all, 5000);
}
const clipName = (p) => p.split(/[\\/]/).pop();
const clipMatch = (c) => (c.dated ? (state.sessions || []).find((s) => c.at_ms >= s.started_ms && c.at_ms <= (s.ended_ms ?? s.started_ms)) : null);
const videoTitleOf = (file, v) => v?.from?.title?.trim() || file.replace(/\.mp4$/i, "").replace(/ - \d{4}-\d{2}-\d{2} \d{2}-\d{2}-\d{2}( \(\d+\))?$/, "");
// Map every source highlight/clip key to the saved videos that used it.
function usedMap() {
  if (_usedCache) return _usedCache;
  const map = new Map();
  for (const [file, v] of Object.entries(videoNotes())) {
    const keys = new Set();
    if (Array.isArray(v?.used)) for (const k of v.used) if (k) keys.add(k);
    if (Array.isArray(v?.from?.items)) for (const i of v.from.items) if (i?.key) keys.add(i.key);
    if (!keys.size) continue;
    const entry = { file, title: videoTitleOf(file, v), posted: !!v.posted };
    for (const k of keys) {
      let arr = map.get(k);
      if (!arr) { arr = []; map.set(k, arr); }
      arr.push(entry);
    }
  }
  return (_usedCache = map);
}
const usedIn = (key) => (key ? usedMap().get(key) || [] : []);
function usedNoteHtml(used) {
  if (!used?.length) return "";
  const links = used.map((u) => `<a class="st-link" href="${videoLink(u.file)}">${esc(u.title)}</a>`).join(", ");
  return `<p class="cn-used">${ico("check")}<span>${esc(tr("Used in"))}: ${links}</span></p>`;
}
// What to remember of a reel once its video is there.
function videoAbout(r) {
  const some = (list) => [...new Set(list.filter(Boolean))];
  return { made: r.items.length > 1 ? "reel" : "clip", maps: some(r.items.map((i) => i.map)), weapons: some(r.items.flatMap((i) => i.weapons || [])),
    used: some(r.items.map((i) => i.key)),
    from: structuredClone({ items: r.items, title: r.title, layout: r.layout, effects: reelEffects(r), captions: !!r.captions, music: r.music }) };
}
// A new file, even if there was one by that name before.
function videoMade(path, about) { const all = videoNotes(), n = clipName(path); delete all[n]; if (about) all[n] = about; keepVideos(); }
// One was renamed (to) or deleted. Reels made with it follow.
function videoMoved(path, to) {
  const all = videoNotes(), n = clipName(path), v = all[n];
  delete all[n]; if (v && to) all[clipName(to.path)] = v;
  for (const x of Object.values(all)) {
    if (x.from) x.from.items = itemsMoved(x.from.items, path, to);
    if (Array.isArray(x.used)) x.used = x.used.flatMap((k) => (k !== path ? [k] : to ? [to.path] : []));
  }
  keepVideos();
}
function setPosted(path, on, yt = null) {
  const all = videoNotes(), v = (all[clipName(path)] ||= {});
  if (on) v.posted = Date.now(); else delete v.posted;
  if (yt) v.yt = yt;
  keepVideos(); paintVideos();
}
const SHAPE_ICONS = { tall: "rectangle-vertical", wide: "rectangle-horizontal", other: "square" };
const VIDEO_SHAPES = { tall: "Vertical", wide: "Wide", other: "Square and 4:5" };
// Everything the page shows and filters by. Videos from before this was
// remembered are worked out: a reel's name has a time but no map, and a clip's
// weapons are those of the moments in it.
function videoFacts(c) {
  const v = videoNotes()[clipName(c.path)] || {}, m = clipMatch(c), ar = c.width / c.height, end = c.at_ms + (c.length_ms || 0);
  return {
    kind: v.made || (c.dated && !c.map && !m ? "reel" : "clip"),
    shape: !ar ? "" : ar < 0.7 ? "tall" : ar > 1.2 ? "wide" : "other",
    maps: v.maps?.length ? v.maps : c.map ? [c.map] : [],
    weapons: v.weapons || [...new Set((m?.moments || []).filter((x) => x.to_ms - 4000 > c.at_ms && x.to_ms - 4000 <= end).flatMap((x) => x.weapons || []).filter(Boolean))],
    posted: v.posted, from: v.from, usedCount: usedIn(c.path).length,
  };
}

// ------------------------------------------------------------- the page
// #/videos/<file name> opens that one.
async function renderVideos(name) {
  const gen = nav.gen;
  setPage(`<div class="page wide" id="videos-page">
    <div class="clips-h"><div><h1>${esc(tr("Videos"))}</h1><p id="clips-sum"></p></div><button class="btn" id="open-clips">${ico("folder-open")}${esc(tr("Open folder"))}</button></div>
    <div class="vd-f" id="vd-f"></div><div id="clip-grid" class="clip-grid"></div>${clipBox}</div>`);
  wireClipBox();
  $("#open-clips").onclick = async () => {
    const dir = (await getSettingsCached().catch(() => null))?.recordings_dir;
    if (dir) invoke("open_path", { path: `${dir.replace(/[\\/]+$/, "")}\\clips` }).catch((e) => toast(esc(e)));
  };
  await loadSessions();
  if (!nav.isCurrent(gen)) return;
  await loadClips();
  if (!nav.isCurrent(gen) || !name || !$("#videos-page")) return;
  history.replaceState(null, "", "#/videos"); // so the same link works again
  const c = state.clips?.find((x) => clipName(x.path) === name);
  if (c) playClip(c); else toast(esc(tr("That video is gone.")));
}
// Reads the folder again and redraws the list. A clip that is playing goes on.
async function loadClips() {
  if (!$("#videos-page")) return;
  try { state.clips = ((await invoke("list_clips")) || []).sort((a, b) => b.made_ms - a.made_ms); } catch (e) { toast(`${esc(tr("Couldn't read your videos:"))} ${esc(e)}`); return; }
  paintVideos();
}
function paintVideos() {
  const grid = $("#clip-grid"); if (!grid || !state.clips) return;
  const all = state.clips.map((c) => ({ c, f: videoFacts(c) })), now = (state.videoFilter ||= {});
  // Only what these videos have, and only when there's a choice.
  const some = (list) => [...new Set(list)].filter(Boolean), names = (list) => some(list).sort().map((x) => [x, x]);
  const maps = some(all.flatMap(({ f }) => f.maps)).map((m) => [m, mapLook(m).title]).sort((a, b) => a[1].localeCompare(b[1]));
  const kinds = some(all.map(({ f }) => f.kind)), shapes = Object.entries(VIDEO_SHAPES).filter(([k]) => all.some(({ f }) => f.shape === k)), posted = all.filter(({ f }) => f.posted).length, usedAny = all.filter(({ f }) => f.usedCount > 0).length;
  const filters = [
    { key: "kind", label: "Kind", any: "Clips and reels", list: kinds.length > 1 ? [["clip", "Clips"], ["reel", "Reels"]] : [], fits: (f, v) => f.kind === v },
    { key: "weapon", label: "Weapon", any: "Every weapon", list: names(all.flatMap(({ f }) => f.weapons)), fits: (f, v) => f.weapons.includes(v) },
    { key: "map", label: "Map", any: "Every map", list: maps, fits: (f, v) => f.maps.includes(v) },
    { key: "posted", label: "Posted", any: "Posted or not", list: posted && posted < all.length ? [["no", "Not posted yet"], ["yes", "Posted"]] : [], fits: (f, v) => !!f.posted === (v === "yes") },
    { key: "used", label: "Usage", any: "Used or not", list: usedAny && usedAny < all.length ? [["no", "Not used yet"], ["yes", "Used in a video"]] : [], fits: (f, v) => (f.usedCount > 0) === (v === "yes") },
  ].filter((x) => { const ok = x.list.length > 1 || x.list.some(([k]) => k === now[x.key]); if (!x.list.some(([k]) => k === now[x.key])) now[x.key] = ""; return ok; });
  if (!shapes.some(([k]) => k === now.shape)) now.shape = "";
  const shown = all.filter(({ f }) => (!now.shape || f.shape === now.shape) && filters.every((x) => !now[x.key] || x.fits(f, now[x.key]))), fewer = shown.length < all.length;
  $("#clips-sum").textContent = all.length ? `${fewer ? `${shown.length} of ` : ""}${plural(all.length, "video")}, ${gb(shown.reduce((n, { c }) => n + c.bytes, 0))}.` : "";

  const bar = $("#vd-f"), had = bar.contains(document.activeElement) ? document.activeElement.dataset : null;
  bar.innerHTML = (shapes.length > 1 ? `<div class="ed-seg" role="group" aria-label="${esc(tr("Shape"))}">${[["", "All"], ...shapes].map(([k, n]) => `<button data-shape="${k}" aria-pressed="${(now.shape || "") === k}">${k ? ico(SHAPE_ICONS[k]) : ""}${esc(tr(n))}</button>`).join("")}</div>` : "")
    + filters.map((x) => `<select data-by="${x.key}" aria-label="${esc(tr(x.label))}"><option value="">${esc(tr(x.any))}</option>${x.list.map(([k, n]) => `<option value="${esc(k)}" ${k === now[x.key] ? "selected" : ""}>${esc(x.key === "kind" || x.key === "posted" || x.key === "used" ? tr(n) : n)}</option>`).join("")}</select>`).join("");
  $$("[data-shape]", bar).forEach((b) => (b.onclick = () => { now.shape = b.dataset.shape; paintVideos(); }));
  $$("[data-by]", bar).forEach((s) => (s.onchange = () => { now[s.dataset.by] = s.value; paintVideos(); }));
  if (had) $$("button, select", bar).find((x) => (had.by ? x.dataset.by === had.by : x.dataset.shape === had.shape))?.focus();

  grid.classList.toggle("tall", now.shape === "tall");
  grid.innerHTML = shown.map(({ c, f }) => {
    const w = when(c.made_ms), item = clipItem(c), where = f.maps.length > 1 ? plural(f.maps.length, "map") : f.maps.length ? mapLook(f.maps[0]).title : "", used = usedIn(c.path);
    const usedBadge = used.length ? `<span class="pk-used" title="${esc(`${tr("Used in")}: ${used.map((u) => u.title).join(", ")}`)}">${ico("check")}${esc(used.length > 1 ? tr("Used ({n})", { n: used.length }) : tr("Used"))}</span>` : "";
    return `<button class="ccard vd ${f.shape}" data-path="${esc(c.path)}"><span class="cc-v">${item ? stillTag(c.path, Math.min(2000, c.length_ms / 2), c.made_ms) : ""}<i>${item ? clock(itemMs(item)) : esc(tr("Can't be read"))}</i>${ytGoing() && state.ytNow.path === c.path ? `<span class="vd-p">${ico("upload")}${esc(tr("Uploading"))}</span>` : f.posted ? `<span class="vd-p">${ico("check")}${esc(tr(ytOf(c.path) ? "On YouTube" : "Posted"))}</span>` : ""}${usedBadge}</span>
      <span class="cc-b"><b>${esc(c.title)}</b><small>${esc([tr(f.kind === "reel" ? "Reel" : "Clip"), where, f.weapons.length > 2 ? plural(f.weapons.length, "weapon") : f.weapons.join(", ")].filter(Boolean).join(", "))}</small><small>${w.day} ${w.time}</small></span></button>`;
  }).join("") || (all.length ? `<section class="soon">${ico("search", "big")}<p>${esc(tr("None of your videos fit these filters."))}</p><div class="row"><button class="btn" id="vd-all">${esc(tr("Show all"))}</button></div></section>`
    : `<section class="soon">${ico("clapperboard", "big")}<p>${esc(tr("The clips and reels you make show up here. Pick your best moments in Highlights, or open a match and press C to cut a clip."))}</p><div class="row"><a class="btn primary" href="#/highlights">${ico("sparkles")}${esc(tr("Open Highlights"))}</a></div></section>`);
  $$(".vd", grid).forEach((b, i) => (b.onclick = () => playClip(shown[i].c)));
  if ($("#vd-all")) $("#vd-all").onclick = () => { state.videoFilter = {}; paintVideos(); };
  loadStills(grid);
}

// ------------------------------------------------------------- one of them
// A saved clip as a part of a reel; null if its file can't be read.
function clipItem(c) {
  if (c.length_ms == null) return null;
  return withCut({ key: c.path, mode: clipMatch(c)?.mode, path: c.path, from: 0, to: c.length_ms, name: c.title, map: c.map, weapons: videoFacts(c).weapons, why: [c.map && mapLook(c.map).title, tr("Your clip")].filter(Boolean).join(", "), still: c.path, stillMs: Math.min(2000, c.length_ms / 2) });
}
// The reel it was made from, without the clips whose footage is gone.
function reelBehind(c) {
  const { from } = videoFacts(c); if (!from) return null;
  const items = from.items.filter((i) => (i.id ? state.sessions?.some((s) => s.id === i.id && !s.footage_deleted) : state.clips.some((x) => x.path === i.path)));
  return items.length ? { ...structuredClone(from), items, lost: from.items.length - items.length } : null;
}
function reopenReel({ items, lost, ...how }) {
  how.effects = reelEffects(how);
  delete how.transitions; delete how.slow; delete how.zoom;
  setReel(structuredClone(items), lost ? tr("Your reel is back, without {n} whose footage is gone.", { n: plural(lost, "clip") }) : tr("Your reel is back the way you made it."), how);
  location.hash = "#/highlights";
}

// The box a moment or a video plays in, on the pages that have one.
const clipBox = `<dialog id="clip-now" class="clip-now" aria-label="Clip playing"></dialog>`;
function wireClipBox() {
  const box = $("#clip-now");
  box.setAttribute("aria-label", tr("Clip playing"));
  box.addEventListener("close", () => { if (!box.open) closeClip(); });
  box.onclick = (e) => { if (e.target === box) closeClip(); };
}
function closeClip() {
  const box = $("#clip-now"); if (!box) return;
  // Lets go of the file, so it can be renamed or deleted.
  if (box._film) { box._film.destroy(); box._film = null; }
  const v = $("video", box); if (v) letGo(v);
  ytButton = () => {}; copyOpen = null; box.innerHTML = ""; if (box.open) box.close();
}
async function playClip(c, at = 0, play = true) {
  const item = clipItem(c), long = item?.id ? await footageOf(item.id, item.from, item.to) : []; // made longer than its file
  const box = $("#clip-now"); if (!box) return;
  closeClip();
  const w = when(c.made_ms), m = clipMatch(c), f = videoFacts(c), reel = reelBehind(c), part = item && !item.id && itemMs(item) < c.length_ms - 1 ? `#t=${item.from / 1000},${item.to / 1000}` : "";
  const where = f.maps.length > 1 ? plural(f.maps.length, "map") : f.maps.length ? mapLook(f.maps[0]).title : "", used = usedIn(c.path);
  box.innerHTML = `${long.length ? `<div class="cn-v"></div>` : `<video controls playsinline src="${esc(fileSrc(c.path) + part)}"></video>`}
    <div class="cn-b"><form id="cn-form"><input id="cn-title" type="text" maxlength="60" value="${esc(c.title)}" aria-label="${esc(tr("Video title"))}"><button class="btn primary" id="cn-save" hidden>${ico("check")}${esc(tr("Rename"))}</button></form>
      <p>${where ? esc(where) + ". " : ""}${w.day}, ${w.time}. ${item ? clock(itemMs(item)) + ", " : ""}${gb(c.bytes)}.</p>
      ${usedNoteHtml(used)}
      ${item ? `<div class="row"><span class="cn-yt" id="cn-yt"></span>${COPY_BOX}<button class="btn" id="cn-edit" title="${esc(tr(reel ? "Opens the reel it was made from" : "Change where it starts and ends"))}">${ico("pencil")}${esc(tr(reel ? "Edit again" : "Edit"))}</button><button class="btn" id="cn-reel" data-key="${esc(c.path)}"></button></div>${COPY_SAID}
      <label class="switch"><input type="checkbox" id="cn-posted" ${f.posted ? "checked" : ""}><span>${esc(tr("Posted"))}</span></label>` : ""}
      <div class="row cn-more"><button class="btn" id="cn-show">${ico("folder-open")}${esc(tr("Show in folder"))}</button>${m && f.kind === "clip" ? `<a class="btn" href="#/game/${encodeURIComponent(m.id)}">${ico("swords")}${esc(tr("Open the match"))}</a>` : ""}<button class="btn" id="cn-del">${ico("trash-2")}${esc(tr("Delete"))}</button><button class="btn" id="cn-close">${ico("x")}${esc(tr("Close"))}</button></div></div>`;
  const seek = long.length ? clipPlayer($(".cn-v", box), long, item.from, item.to) : null, v = $("video", box);
  viewerSound(v);
  if (seek) seek(item.from, play);
  else { if (at) v.currentTime = at; if (play) v.play().catch(() => {}); }
  v.onerror = () => { if (v.getAttribute("src") && !$(".cn-bad", box)) v.insertAdjacentHTML("afterend", `<p class="cn-bad">${esc(tr("This video can't be played. The file may be damaged or gone."))}</p>`); };
  const title = $("#cn-title"), save = $("#cn-save");
  title.oninput = () => (save.hidden = !title.value.trim() || title.value.trim() === c.title);
  title.onkeydown = (e) => { if (e.key === "Escape" && !save.hidden) { e.preventDefault(); title.value = c.title; save.hidden = true; title.blur(); } };
  $("#cn-form").onsubmit = async (e) => {
    e.preventDefault();
    if (save.hidden) return;
    const t = v.currentTime, going = !v.paused, name = title.value.trim();
    closeClip();
    let path = c.path;
    try { path = await invoke("rename_clip", { path, title: name }); } catch (err) { toast(esc(err)); }
    await loadClips();
    const now = state.clips.find((x) => clipName(x.path) === clipName(path));
    if (now && now.path !== c.path) { clipMoved(c.path, now); paintVideos(); }
    if (now && $("#clip-now")) playClip(now, t, going);
  };
  $("#cn-show").onclick = () => invoke("reveal_file", { path: c.path }).catch((e) => toast(esc(e)));
  $("#cn-close").onclick = closeClip;
  $$(".cn-used a", box).forEach((a) => (a.onclick = () => closeClip()));
  if (item) {
    ytButton = ytButtonFor(c, $("#cn-yt")); ytButton();
    wireCopy(c, item);
    $("#cn-posted").onchange = (e) => { setPosted(c.path, e.target.checked); ytButton(); };
    $("#cn-reel").onclick = () => { if (inReel(item)) toggleReel(item); else { closeClip(); addToReel(item); } };
    $("#cn-edit").onclick = () => {
      if (reel) { closeClip(); reopenReel(reel); return; }
      editClip(item, () => {
        if (!cutsNow()[c.path]) return;
        toast(`${esc(tr("Saved. Put it in your reel to make a video of it."))} <button class="btn small primary" id="vd-make">${ico("list-plus")}${esc(tr("Add to reel"))}</button>`, 12000);
        $("#vd-make").onclick = () => { $("#toast").hidden = true; const i = clipItem(c); if (!inReel(i)) setReel([...getReel().items, i]); location.hash = "#/highlights"; };
      });
    };
  }
  $("#cn-del").onclick = async () => {
    if (!(await confirmModal({ title: tr("Delete video?"), message: tr('Delete "{title}"? It goes to the Recycle Bin.', { title: c.title }), confirmLabel: tr("Delete"), danger: true }))) return;
    closeClip();
    try { await invoke("delete_clip", { path: c.path }); clipMoved(c.path); toast(esc(tr("Video moved to the Recycle Bin."))); } catch (err) { toast(esc(err)); }
    loadClips();
  };
  markPicks(); box.showModal(); v.focus();
}
