"use strict";
// Highlights from videos made with other recorders. They're read in the
// background (import.js shows that), and their moments go into a reel like any
// other. The videos themselves are never changed, moved or deleted.

const WEAPON_LENGTHS = [[60e3, "1 min"], [180e3, "3 min"], [300e3, "5 min"], [600e3, "10 min"], [0, "All clips"]];
const WEAPON_LEN_KEY = "vs.weaponLen";
function getWeaponLen() {
  if (state.weaponLen == null) {
    let v = 600e3;
    try { const raw = localStorage.getItem(WEAPON_LEN_KEY); if (raw != null && WEAPON_LENGTHS.some(([ms]) => ms === Number(raw))) v = Number(raw); } catch {}
    state.weaponLen = v;
  }
  return state.weaponLen;
}
function setWeaponLen(ms) {
  state.weaponLen = WEAPON_LENGTHS.some(([x]) => x === ms) ? ms : 600e3;
  try { localStorage.setItem(WEAPON_LEN_KEY, String(state.weaponLen)); } catch {}
}
// Elims on their own only matter in a video about their weapon.
const SOLO_SCORE = 5;

const filterUnused = (matches) => (state.hideUsed ? matches.map((s) => ({ ...s, moments: (s.moments || []).filter((m) => !usedIn(`${s.id}@${m.from_ms}`).length) })) : matches);

function hlControlsRow(usedCount, weaponHtml = "") {
  const showToggle = usedCount > 0 || state.hideUsed;
  const right = weaponHtml || showToggle
    ? `<div class="hl-bar-right">${weaponHtml}${showToggle ? `<button type="button" class="btn hl-unused" id="mo-unused" aria-pressed="${!!state.hideUsed}">${ico("eye-off")}${esc(tr("Hide used ({n})", { n: usedCount }))}</button>` : ""}</div>`
    : "";
  return `<div class="hl-bar">${sourcePicker()}${right}</div>`;
}
function wireHlControls(el, all) {
  wireSource(el);
  if ($("#mo-unused")) $("#mo-unused").onclick = () => { state.hideUsed = !state.hideUsed; paintMoments(all); $("#mo-unused")?.focus(); };
}

// A match in an old video, as if it were one of the player's list.
const oldMatches = (view) => (view?.videos || []).flatMap((v) => v.found.filter((f) => f.twin !== "recorded").map((f) => ({ ...f, ended_ms: f.started_ms, old: true, file: v.name, group: v.group })));
async function loadOld() { try { state.old = await invoke("old_recordings"); importBar(state.old.now); } catch (e) { state.old = null; toast(esc(e)); } }

const sourcePicker = () => `<div class="seg hl-from" role="radiogroup" aria-label="${esc(tr("Where the moments are from"))}">${[["", "Your matches"], ["old", "From your videos"]].map(([k, t]) => { const on = (state.hlFrom || "") === k; return `<button type="button" role="radio" data-from="${k}" aria-checked="${on}" class="${on ? "active" : ""}">${esc(tr(t))}</button>`; }).join("")}</div>`;
function wireSource(el) {
  $$("[data-from]", el).forEach((b) => (b.onclick = async () => {
    if ((state.hlFrom || "") === b.dataset.from) return;
    state.hlFrom = b.dataset.from;
    if (state.hlFrom && !state.old) await loadOld();
    paintMoments(); $(`[data-from="${state.hlFrom}"]`)?.focus();
  }));
}

// Draws whichever page shows them.
const oldAgain = (all) => { if ($("#im")) paintImport(); else paintMoments(all); };
async function addOldFolder() {
  let n; try { n = await invoke("add_old_folder"); } catch (e) { toast(esc(e), 8000); return; }
  if (n == null) return;
  await loadOld(); oldAgain();
  toast(n ? `${plural(n, "video")} added.` : "There's nothing new in that folder.");
}

// Videos to read, and to go through again for another name.
const toGo = () => state.old.now.waiting + (state.old.now.again || 0);
const noName = () => !state.settings?.player_name;
// What the reading is doing, while there's something left to read.
function oldLine(now, file) {
  const why = { paused: "Paused.", game: "Waiting for THE FINALS to close.", viewer: "Finals Replay is recording, so this app can't read them now. Close it and start VSHUB Clips again." }[now.held];
  const left = timeLeft(now.left_ms), end = left ? `, ${left}.` : ".";
  return why || (now.at_once > 1 ? `Reading ${now.at_once} at once${end}` : now.at_once ? `Reading ${file || "one"}${end}` : noName() ? "Set your in-game name in Settings first." : "Starting soon.");
}

// Below the title: the folders, and how far the reading is. On Highlights only
// what's new for it: the bar at the top tells the rest there.
function oldStatus() {
  if (!$("#im")) return state.oldNew ? `<div class="old-new"><button class="btn small primary" id="old-new">${ico("sparkles")}Show what was found since</button></div>` : "";
  const { now, videos, folders } = state.old, read = videos.filter((v) => v.state !== "waiting").length, bad = videos.filter((v) => v.state === "failed");
  const file = now.id && videos.find((v) => v.id === now.id)?.name;
  const left = now.waiting, line = left ? oldLine(now, file) : `All ${plural(videos.length, "video")} read.`;
  return `<section class="old-s" aria-label="Old recordings">
    <div class="old-l"><div class="old-t"><b>${left ? `${read} of ${videos.length} videos read` : line}</b>${left ? `<span class="sub">${esc(line)}</span>` : ""}</div>
      ${left && now.held !== "viewer" ? `<button class="btn small" id="old-pause">${state.old.paused ? `${ico("play")}Continue` : `${ico("pause")}Pause`}</button>` : ""}
      <button class="btn small" id="old-add">${ico("plus")}Add a folder</button></div>
    ${left ? `<div class="meter"><div style="width:${(((read + (now.id ? now.progress : 0)) / Math.max(1, videos.length)) * 100).toFixed(1)}%"></div></div>` : ""}
    ${left && now.held !== "viewer" ? `<div class="old-lv"><span id="old-lv">How much of your PC it uses</span><div class="ed-seg" role="group" aria-labelledby="old-lv">${LEVELS.map(([k, t, why]) => `<button data-level="${k}" aria-pressed="${k === now.level}" title="${why}">${t}</button>`).join("")}</div><span class="sub">${LEVELS.find((l) => l[0] === now.level)?.[2] || ""}.</span></div>` : ""}
    ${state.oldNew ? `<div class="old-new"><button class="btn small primary" id="old-new">${ico("sparkles")}Show what was found since</button></div>` : ""}
    ${(state.old.maybe || []).slice(0, 1).map(([n, c]) => `<div class="old-who" role="group" aria-label="Another name of yours"><span>${ico("circle-question-mark")}<span>Did you play as <b>${esc(n)}</b>? ${c === 1 ? "A video looks" : `${c} videos look`} like yours under that name.</span></span><button class="btn small primary" data-me="1">Yes, that's me</button><button class="btn small" data-me="">No</button></div>`).join("")}
    ${$("#im") ? `<details${state.oldOpen ? " open" : ""}><summary>${plural(folders.length, "folder")}${bad.length ? `, ${plural(bad.length, "video")} couldn't be read` : ""}</summary>
      ${folders.map((f, i) => `<div class="old-f"><span title="${esc(f)}">${esc(f)}</span><button class="btn small" data-off="${i}" title="The videos stay where they are">${ico("x")}Take off the list</button></div>`).join("")}
      ${bad.map((v) => `<p class="sub">${esc(v.name)}: ${esc(v.error || "it can't be opened")}</p>`).join("")}
      <form class="old-n" id="old-names"><label for="old-n">Other names you've played under</label><div><input id="old-n" type="text" value="${esc((state.old.names || []).join(", "))}" placeholder="Separate them with commas" autocomplete="off" spellcheck="false"/><button class="btn small">${ico("check")}Save</button></div><span class="sub">For videos from before you changed your name in the game. Your elims under any of them count as yours.</span></form>
      <p class="sub">Your videos are only read. This app never changes, moves or deletes them.</p></details>` : ""}</section>`;
}
function wireOldStatus(tick) {
  const box = $("#old-status"); if (!box) return;
  if (tick && box.matches(":active")) return; // a button is being pressed: it has to be there when it's let go
  const on = box.contains(document.activeElement) && document.activeElement, back = on && (on.id ? `#${on.id}` : on.dataset.level ? `[data-level="${on.dataset.level}"]` : null);
  // It's drawn again as the reading goes on: what's being typed stays.
  const typed = $("#old-n"), draft = typed && typed.value !== typed.defaultValue ? typed.value : null, at = typed && document.activeElement === typed ? [typed.selectionStart, typed.selectionEnd] : null;
  box.innerHTML = oldStatus();
  if (draft != null) $("#old-n").value = draft;
  if (at) { $("#old-n").focus(); $("#old-n").setSelectionRange(...at); }
  else if (back) $(back)?.focus();
  $$("[data-level]", box).forEach((b) => (b.onclick = async () => { await setLevel(b.dataset.level); wireOldStatus(); }));
  if ($("#old-add")) $("#old-add").onclick = addOldFolder;
  if ($("#old-pause")) $("#old-pause").onclick = async () => { try { state.old = await invoke("pause_old", { on: !state.old.paused }); importBar(state.old.now); } catch (e) { toast(esc(e)); } wireOldStatus(); $("#old-pause")?.focus(); };
  if ($("#old-new")) $("#old-new").onclick = async () => { state.oldNew = false; await loadOld(); paintMoments(true); };
  $$("[data-me]", box).forEach((b) => (b.onclick = async () => {
    const [name] = state.old.maybe[0], before = toGo();
    try { state.old = await invoke("say_old_name", { name, mine: !!b.dataset.me }); } catch (e) { toast(esc(e)); return; }
    const n = toGo() - before;
    oldAgain(); toast(!b.dataset.me ? "Okay, not you." : n > 0 ? `Saved. Counting your elims again in ${plural(n, "video")}.` : "Saved.");
  }));
  if (!$("details", box)) return;
  $("details", box).ontoggle = (e) => { state.oldOpen = e.target.open; };
  $("#old-names").onsubmit = async (e) => {
    e.preventDefault();
    const names = $("#old-n").value.split(","), before = toGo();
    try { state.old = await invoke("set_old_names", { names }); } catch (x) { toast(esc(x)); return; }
    const n = toGo() - before;
    $("#old-n").value = $("#old-n").defaultValue;
    oldAgain(); toast(n > 0 ? `Saved. Checking ${plural(n, "video")} for that name.` : "Saved.");
  };
  $$("[data-off]", box).forEach((b) => (b.onclick = async () => {
    const at = state.old.folders[+b.dataset.off], n = state.old.videos.filter((v) => v.folder === at && v.bucket === "match").length;
    if (n && !(await confirmModal({ title: tr("Remove folder?"), message: tr("{matches} from this folder will leave your matches and stats, with what you corrected in them. The videos stay where they are.", { matches: n === 1 ? tr("One full match") : tr("{n} full matches", { n }) }), confirmLabel: tr("Take off the list"), danger: true }))) return;
    try { state.old = await invoke("remove_old_folder", { folder: state.old.folders[+b.dataset.off] }); } catch (e) { toast(esc(e)); return; }
    oldAgain(); toast("Folder taken off the list. Its videos are still where they were.");
  }));
}
// How the reading goes, told by the app.
function oldNow(now) {
  importBar(now);
  const o = state.old; if (!o) return;
  // Videos gone through again are only shown once all of them were.
  const next = now.waiting !== o.now.waiting || (!now.again && !!o.now.again), first = !momentsOf(oldMatches(o)).length;
  o.now = now;
  if ($("#im")) {
    if (!next) { wireOldStatus(true); importProgress(); return; }
    // One more was read: it goes where it belongs. Not while something is being picked.
    loadOld().then(() => { if (document.activeElement?.matches("#im select")) document.activeElement.onblur = () => paintImport(); else paintImport(); });
    return;
  }
  if (state.hlFrom !== "old" || !$("#old-status")) { if (next) { state.old = null; listsSoon(); } return; }
  if (!next) { wireOldStatus(true); return; }
  // Cards someone is looking at stay put until they ask for more.
  invoke("old_recordings").then((v) => {
    if (!$("#old-status")) return;
    if (first) { state.old = v; paintMoments(); } else { o.now = v.now; o.videos.forEach((x) => { const y = v.videos.find((z) => z.id === x.id); if (y) { x.state = y.state; x.error = y.error; } }); state.oldNew = true; wireOldStatus(); }
  }).catch(() => {});
}

// The elims in a moment, and how many of them the app isn't sure of.
const elimsIn = (s, from, to) => (s.elims || []).filter((e) => e.at_ms >= from && e.at_ms <= to);
function oldDoubt(m) {
  const n = m.s.old ? elimsIn(m.s, m.from_ms, m.to_ms).filter((e) => !e.sure).length : 0;
  return n ? [`${plural(n, "elim")} to check`] : [];
}
// Beside a moment being watched: its elims, to say which are right. `now` tells
// where the video is, `go` plays it from somewhere.
function oldElims(m, item, now, go) {
  const box = $("#cn-elims"), dlg = $("#clip-now");
  const draw = () => {
    const s = oldMatches(state.old).find((x) => x.id === m.s.id) || m.s, list = elimsIn(s, item.from, item.to), left = list.filter((e) => !e.gone).length;
    box.innerHTML = `<h3>${left ? plural(left, "elim") : "No elims"}</h3>
      ${list.map((e, i) => `<div class="cn-el${e.gone ? " gone" : ""}"><button class="cn-go" data-go="${i}" title="Play it">${clock(e.at_ms - item.from)}</button><span>${esc(e.weapon || "Unknown weapon")}${e.sure ? "" : `<small>Is this an elim?</small>`}</span>
        ${e.gone ? `<button class="btn small" data-fix="${i}" data-real="">${ico("undo-2")}Put back</button>` : `${e.sure ? "" : `<button class="btn small" data-fix="${i}" data-real="1" >Yes</button>`}<button class="btn small" data-fix="${i}" data-real="0" ${e.sure ? `aria-label="Not an elim" title="Not an elim">${ico("x")}` : ">No"}</button>`}</div>`).join("")}
      <button class="btn small" id="cn-more" title="Stop the video where it happens first">${ico("plus")}Add an elim here</button>`;
    $$("[data-go]", box).forEach((b) => (b.onclick = () => go(Math.max(item.from, list[+b.dataset.go].at_ms - 2000))));
    $$("[data-fix]", box).forEach((b) => (b.onclick = () => say(list[+b.dataset.fix].at_ms, { 1: true, 0: false }[b.dataset.real] ?? null)));
    $("#cn-more").onclick = () => say(Math.round(now()), true);
  };
  const say = async (at_ms, real) => {
    try { state.old = await invoke("fix_old_elim", { id: m.s.id, atMs: at_ms, real }); } catch (e) { toast(esc(e)); return; }
    if (!$("#cn-elims")) return;
    draw(); $("#cn-more").focus();
    const s = oldMatches(state.old).find((x) => x.id === m.s.id), is = s && momentsOf([s]).filter((x) => x.from_ms < item.to && x.to_ms > item.from).sort((a, b) => b.score - a.score)[0];
    if (is) { $(".cn-b h2", dlg).textContent = momentName(is); $(".cn-b p", dlg).firstChild.data = `${momentWhy(is)}.`; }
    // The cards behind it change once it's closed.
    dlg.onclose = () => { dlg.onclose = null; if (state.hlFrom === "old" && $("#old-status")) paintMoments.again?.(); };
  };
  draw();
}

// The best moments with a weapon, up to the chosen duration (or all of them when 0),
// in the order they happened.
function pickWeaponItems(list, maxMs) {
  const all = momentsOf(list);
  if (!maxMs) return [...all].sort((a, b) => a.from_ms - b.from_ms).map(momentItem);
  let ms = 0;
  return [...all]
    .sort((a, b) => b.score - a.score)
    .filter((m) => { const len = itemMs(momentItem(m)); if (ms === 0 || ms + len <= maxMs) { ms += len; return true; } return false; })
    .sort((a, b) => a.from_ms - b.from_ms)
    .map(momentItem);
}
function weaponReel(list, weapon, maxMs = getWeaponLen()) {
  const items = pickWeaponItems(list, maxMs);
  setReel(items, getReel().items.length ? tr("Your reel now has the best with {weapon}.", { weapon }) : "", { title: tr("Best of {name}", { name: weapon }) });
  reelStep(0);
}
function weaponVideoBar(list, weapon) {
  const len = getWeaponLen(), picked = pickWeaponItems(list, len), pickedMs = picked.reduce((n, i) => n + itemMs(i), 0);
  const sum = len === 0
    ? tr("Adds all {n} ({t}) to your reel.", { n: plural(picked.length, "clip"), t: clock(pickedMs) })
    : tr("Puts the best {n} ({t}) in your reel.", { n: plural(picked.length, "clip"), t: clock(pickedMs) });
  return `<div class="panel old-w"><button type="button" class="btn primary" id="old-reel">${ico("sparkles")}${esc(tr("Make a video with {weapon}", { weapon }))}</button><div class="seg small" id="old-len" role="radiogroup" aria-label="${esc(tr("Length"))}">${WEAPON_LENGTHS.map(([ms, lbl]) => `<button type="button" role="radio" data-len="${ms}" aria-checked="${ms === len}" class="${ms === len ? "active" : ""}">${esc(tr(lbl))}</button>`).join("")}</div><span class="sub" id="old-len-sum">${esc(sum)}</span></div>`;
}
function wireWeaponVideoBar(el, list, weapon, redraw) {
  if ($("#old-reel", el)) $("#old-reel", el).onclick = () => weaponReel(list, weapon, getWeaponLen());
  $$("#old-len button", el).forEach((b) => (b.onclick = () => { const v = +b.dataset.len; setWeaponLen(v); redraw(); $(`#old-len button[data-len="${v}"]`)?.focus(); }));
}

function paintOld(el, all) {
  const o = state.old, none = !o || !o.folders.length, head = () => `<div class="clips-h"><div><h1>${esc(tr("Highlights"))}</h1><p>${esc(tr("Click the ones you want in your reel, pick a layout and create the video."))}</p></div>${none ? "" : importLink()}</div>`;
  if (none) {
    el.innerHTML = `${head()}${hlControlsRow(0)}<section class="old-e"><h2>${esc(tr("Use videos you already have"))}</h2><p>${esc(tr("Import a folder of THE FINALS videos. The app finds your elims, team wipes and wins in them, and which weapon each one was with. Full matches join your matches and stats too."))}</p>${importLink("primary")}</section>`;
    wireHlControls(el, all); return;
  }
  const every = oldMatches(o), time = new Map();
  for (const m of momentsOf(every)) for (const w of new Set((m.weapons || []).filter(Boolean))) time.set(w, (time.get(w) || 0) + momentMs(m));
  const arms = [...time].sort((a, b) => b[1] - a[1]);
  if (!time.has(state.oldArm)) state.oldArm = "";
  const arm = state.oldArm, baseList = arm ? withWeapon(every, arm) : every.map((s) => ({ ...s, moments: s.moments.filter((m) => m.score > SOLO_SCORE) }));
  const usedCount = momentsOf(baseList).filter((m) => usedIn(momentItem(m).key).length > 0).length;
  const list = filterUnused(baseList);
  const groups = [...Map.groupBy(list.filter((s) => s.moments.length), (s) => s.group)].sort((a, b) => a[0].localeCompare(b[0]));
  const shown = groups.slice(0, all ? groups.length : 4);
  const emptyHidden = !groups.length && state.hideUsed && usedCount > 0;
  const armHtml = arms.length ? `<select id="old-arm" aria-label="${esc(tr("Weapon"))}"><option value="">${esc(tr("Every weapon"))}</option>${arms.map(([w, ms]) => `<option value="${esc(w)}" ${w === arm ? "selected" : ""}>${esc(w)}, ${clock(ms)}</option>`).join("")}</select>` : "";
  el.innerHTML = head()
    + hlControlsRow(usedCount, armHtml)
    + `<div id="old-status"></div>`
    + (arm && momentsOf(list).length ? weaponVideoBar(list, arm) : "")
    + (emptyHidden ? `<div class="empty"><p>${esc(tr("All highlights here are already used in videos."))}</p><button type="button" class="btn small" id="mo-show-used">${esc(tr("Show used highlights"))}</button></div>` : "")
    + shown.map(([g, l], i) => {
      const ms = momentsOf(l), keys = [...new Set(ms.map((m) => momentItem(m).key))], bestN = bestOf(l).length;
      return `<section class="night" data-g="${i}"><div class="night-h"><h2>${esc(g)}</h2><span class="sub">${esc(plural(ms.length, "moment"))}</span><div class="night-acts">${bestN > 1 && bestN < keys.length ? `<button class="btn small ghost" data-best="${i}">${ico("sparkles")}${esc(tr("Pick the best {n}", { n: bestN }))}</button>` : ""}${keys.length ? `<button type="button" class="btn small ghost" data-all="${i}" data-keys="${esc(keys.join("\n"))}">${ico("list-plus")}${esc(tr("Add all {n}", { n: keys.length }))}</button>` : ""}</div></div><div class="clip-grid"></div></section>`;
    }).join("")
    + (groups.length > shown.length ? `<div class="row more"><button class="btn" id="mo-more">${ico("chevron-down")}${esc(tr("Show {n}", { n: plural(groups.length - shown.length, "more folder") }))}</button></div>` : "");
  wireHlControls(el, all); wireOldStatus();
  if (arm && momentsOf(list).length) wireWeaponVideoBar(el, list, arm, () => paintMoments(all));
  shown.forEach(([g, l], i) => {
    const ms = momentsOf(l);
    momentGrid($(`[data-g="${i}"] .clip-grid`, el), ms.sort((a, b) => b.score - a.score));
    const best = $(`[data-best="${i}"]`, el); if (best) best.onclick = () => openReelOf(l, `Best of ${g}`);
    const addAll = $(`[data-all="${i}"]`, el); if (addAll) addAll.onclick = () => addGroupToReel(ms, g);
  });
  markPicks();
  if ($("#mo-show-used")) $("#mo-show-used").onclick = () => { state.hideUsed = false; paintMoments(all); };
  if ($("#old-arm")) $("#old-arm").onchange = (e) => { state.oldArm = e.target.value; paintMoments(all); $("#old-arm")?.focus(); };
  if ($("#mo-more")) $("#mo-more").onclick = () => paintMoments(true);
}
