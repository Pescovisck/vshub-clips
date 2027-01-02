"use strict";
// Importing videos made with other recorders. They come in as one pile and are
// sorted while you watch: a full match goes with your matches and into your
// stats, a clip goes to your highlights. Either can be moved by hand.

const SIGNS = { result: "how it ended", scoreboard: "the scoreboard", clock: "the match clock" };
const NO_MATCH = { short: "Three minutes or less", no_match: "No full match in it", pieces: "Clips put together" };
const andList = (l) => (l.length > 1 ? `${l.slice(0, -1).join(", ")} ${tr("and")} ${l[l.length - 1]}` : l[0] || "");
const IM_FIRST = 12;
const imState = { all: {}, fix: null };

// How much of the PC importing takes. It can be changed at any time.
const LEVELS = [["light", "Light", "Leaves most of your PC for other things"], ["balanced", "Balanced", "Uses about half of your PC"], ["full", "Fast", "Uses all of your PC"]];
async function setLevel(level) {
  let now; try { now = await invoke("set_old_level", { level }); } catch (e) { toast(esc(e)); return; }
  if (state.settings) state.settings.import_level = level;
  if ($("#f-level")) $("#f-level").value = level;
  if (state.old) state.old.now = now;
  importBar(now);
}
// Rounded to what can be known of it.
function timeLeft(ms) {
  if (ms == null) return "";
  const m = ms / 60e3, n = m < 10 ? Math.ceil(m) : m < 60 ? Math.round(m / 5) * 5 : Math.round(m / 10) * 10, h = Math.floor(n / 60);
  return m < 1 ? tr("less than a minute left") : tr("about {t} left", { t: [h && `${h} h`, n % 60 && `${n % 60} min`].filter(Boolean).join(" ") });
}

const videoDay = (ms) => new Date(ms).toLocaleDateString(i18n.locale(), { dateStyle: "medium" });
// A match from a video that says nothing about how you play: cut short, or it isn't known.
const uncounted = (s) => !!s.video && !s.video.counts;
const videoTag = (s) => (s.video ? `<span class="v-tag" title="${esc(s.video.name)}">${ico("video")}${esc(tr("From a video"))}</span>` : "");

// All, recorded by this app, or from videos: for Matches and Stats.
const SOURCES = [["", "All matches"], ["app", "Recorded by VSHUB Clips"], ["video", "From your videos"]];
const fromSource = (k) => (s) => !k || (k === "video") === !!s.video;
const anyVideo = (list) => (list || []).some((s) => s.video);
const sourceSelect = (id, on) => `<select id="${id}" aria-label="${esc(tr("Where the matches are from"))}">${SOURCES.map(([k, t]) => `<option value="${k}" ${k === on ? "selected" : ""}>${esc(tr(t))}</option>`).join("")}</select>`;

// The one way in, the same on every page that has it.
const importLink = (cls = "") => `<a class="btn ${cls}" href="#/import">${ico("folder-open")}${esc(tr("Import videos"))}</a>`;

// Under the menu on every page while videos are read, and once more when all of
// them are. The import page itself says it all, so it isn't there.
const imBar = { now: null, done: null, was: 0 };
function importBar(now) {
  if (now) {
    const o = imBar;
    if (now.waiting) o.done = null;
    else if (o.was) { o.done = {}; importDone(o.done); }
    o.was = now.waiting; o.now = now;
  }
  const el = $("#im-bar"), n = imBar.now, done = imBar.done, on = !!(n?.waiting || done?.text) && !location.hash.startsWith("#/import");
  if (location.hash.startsWith("#/import") && done?.text) imBar.done = null; // seen
  el.hidden = !on; if (!on) return;
  const kind = !n.waiting ? "done" : !n.held && !n.at_once && noName() ? "name" : "on";
  // Drawn once and then only filled in, so a click isn't lost between two updates.
  if (el.dataset.kind !== kind) {
    el.dataset.kind = kind;
    el.innerHTML = `<a href="#/${kind === "name" ? "settings" : "import"}">${ico(kind === "done" ? "check" : "folder-open")}<b></b><span></span><em>${{ on: "Watch them being sorted", name: "Open settings", done: "See where they went" }[kind]}${ico("chevron-right")}</em></a>`
      + (kind !== "done" ? `${kind === "on" ? `<label class="im-lv">PC use<select id="im-level">${LEVELS.map(([k, t, why]) => `<option value="${k}" title="${why}">${t}</option>`).join("")}</select></label>` : ""}<button class="btn small" id="im-hold"></button><div class="meter" role="progressbar" aria-label="Videos read" aria-valuemin="0"><div></div></div>` : `<button class="icon-btn" id="im-shut" title="Close" aria-label="Close">${ico("x")}</button>`);
    if ($("#im-hold")) $("#im-hold").onclick = async () => {
      let v; try { v = await invoke("pause_old", { on: imBar.now.held !== "paused" }); } catch (e) { toast(esc(e)); return; }
      if (state.old) state.old = v;
      importBar(v.now);
    };
    if ($("#im-level")) $("#im-level").onchange = (e) => setLevel(e.target.value);
    if ($("#im-shut")) $("#im-shut").onclick = () => { imBar.done = null; importBar(); };
  }
  const say = (q, t) => { const x = $(q, el); if (x.textContent !== t) x.textContent = t; };
  if (kind === "done") { say("b", "Your videos are sorted"); say("span", done.text); return; }
  const read = n.total - n.waiting, bar = $(".meter", el), hold = $("#im-hold"), held = n.held === "paused";
  say("b", held ? "Import paused" : "Importing your videos");
  // The time left goes first: a narrow window cuts off the end.
  const left = !n.held && n.at_once ? timeLeft(n.left_ms) : "";
  say("span", left ? `${read} of ${n.total} read, ${left}.` : `${read} of ${n.total} read. ${held ? "" : oldLine(n)}`.trim());
  $("div", bar).style.width = `${((read + n.progress) / Math.max(1, n.total) * 100).toFixed(1)}%`;
  bar.setAttribute("aria-valuemax", n.total); bar.setAttribute("aria-valuenow", read);
  const level = $("#im-level"); if (level && document.activeElement !== level) level.value = n.level;
  hold.hidden = n.held === "viewer";
  if (hold.dataset.held !== `${held}`) { hold.dataset.held = `${held}`; hold.innerHTML = held ? `${ico("play")}Continue` : `${ico("pause")}Pause`; }
}
async function importDone(done) {
  let v; try { v = await invoke("old_recordings"); } catch { return; }
  const n = (k) => v.videos.filter((x) => x.bucket === k), found = fullMatches(v.videos), ask = found.filter(imAsks).length;
  done.text = `${plural(found.length, "full match", "full matches")} and ${plural(n("clip").length, "clip")}.${ask ? ` ${ask === 1 ? "One match needs" : `${ask} matches need`} an answer from you.` : ""}`;
  if (imBar.done === done) importBar();
}
// Matches that came in while their list is on screen, a few at a time.
function listsSoon() { listsSoon._t ||= setTimeout(() => { listsSoon._t = 0; refreshLists(); }, 4000); }

const fullMatches = (videos) => videos.filter((v) => v.bucket === "match").flatMap((v) => v.found.filter((f) => f.is_match).map((f) => ({ v, f })));
// What only the player can say about a match: 2 = how it ended, 1 = its mode or map.
const imAsks = ({ f }) => (f.twin ? 0 : !f.summary.video.said.end && !f.summary.result ? 2 : !f.mode || !f.map ? 1 : 0);

async function renderImport() {
  const gen = nav.gen;
  imState.fix = null; imState.all = {};
  setPage(`<div class="page wide" id="import"><div class="clips-h"><div><h1>${esc(tr("Import your videos"))}</h1><p>${esc(tr("Add a folder of THE FINALS videos from any recorder. The app tells full matches from clips and puts each where it belongs."))}</p></div></div><div id="old-status"></div><div id="im"></div></div>`);
  await loadOld();
  if (!nav.isCurrent(gen)) return;
  paintImport();
}

// What's still to be sorted, and the two places it can go.
function paintImport() {
  const el = $("#im"); if (!el) return;
  const o = state.old, on = o?.folders.length;
  if (on) wireOldStatus(); else $("#old-status").innerHTML = "";
  const cap = el._drawn ? Motion.capture(el) : null, videos = o?.videos || [];
  el._drawn = true;
  const busy = new Map(o?.now.reading || []);
  const waiting = videos.filter((v) => v.state === "waiting").sort((a, b) => busy.has(b.id) - busy.has(a.id) || a.length_ms - b.length_ms);
  const matches = fullMatches(videos).sort((a, b) => imAsks(b) - imAsks(a) || b.f.started_ms - a.f.started_ms);
  const clips = videos.filter((v) => v.bucket === "clip").sort((a, b) => b.at_ms - a.at_ms), ask = matches.filter(imAsks).length;
  const some = (k, list, row) => `<div class="im-l">${list.slice(0, imState.all[k] ? list.length : IM_FIRST).map(row).join("")}</div>${list.length > IM_FIRST && !imState.all[k] ? `<button class="btn" data-all="${k}">${ico("chevron-down")}Show all ${list.length}</button>` : ""}`;
  const bucket = (k, icon, name, n, where, link, body, none) => `<section class="im-b ${k}" aria-label="${name}"><header>${ico(icon)}<div><h2>${name}</h2><span>${where}</span></div><b data-tick="im-${k}">${n}</b></header>${n ? link : ""}${n ? body : `<p class="im-none">${none}</p>`}</section>`;
  el.innerHTML = (on ? "" : `<section class="im-start"><h2>${esc(tr("Bring what you already recorded"))}</h2><p>${esc(tr("Videos from Steam, NVIDIA, OBS, Medal or any other recorder will do, as long as the game's own display is visible. They stay where they are. This app never changes, moves or deletes them."))}</p><button class="btn primary" id="im-add">${ico("folder-open")}${esc(tr("Pick a folder"))}</button></section>`)
    + (waiting.length ? `<section class="im-w" aria-label="${esc(tr("Being sorted"))}"><h2 class="sect">${esc(tr("Being sorted"))}</h2><div class="im-pile">${waiting.slice(0, 6).map((v) => `<div class="im-v ${busy.has(v.id) ? "on" : ""}" data-fk="v:${esc(v.id)}" data-v="${esc(v.id)}"><span class="im-s">${stillTag(v.path, Math.min(v.length_ms / 2, 30e3))}<i>${clock(v.length_ms)}</i></span><small title="${esc(v.name)}">${esc(v.name)}</small><span class="im-p"><i></i></span></div>`).join("")}${waiting.length > 6 ? `<div class="im-more">${esc(tr("and {n} more", { n: waiting.length - 6 }))}</div>` : ""}</div></section>` : "")
    + `<div class="im-two">
      ${bucket("match", "swords", tr("Full matches"), matches.length, tr("Go to your matches and stats"), `<div class="im-h"><a class="btn small" href="#/matches" data-to="video">${ico("swords")}${esc(tr("See them in Matches"))}</a>${ask ? `<span class="im-ask">${ico("circle-question-mark")}${esc(tr(ask === 1 ? "One needs an answer from you" : "{n} need an answer from you", { n: ask }))}</span>` : ""}</div>`, some("match", matches, matchRow), esc(tr(waiting.length ? "Matches show up here as they're found." : "Matches played from start to finish go here.")))}
      ${bucket("clip", "sparkles", tr("Clips"), clips.length, tr("Go to your highlights"), `<div class="im-h"><a class="btn small" href="#/highlights" data-to="old">${ico("sparkles")}${esc(tr("See them in Highlights"))}</a></div>`, some("clip", clips, clipRow), esc(tr(waiting.length ? "Clips show up here as they're found." : "Videos cut around a moment go here.")))}</div>`;
  if (cap) Motion.flip(cap);
  loadStills(el); importProgress(); wireImport(el);
}

// What can be said about a match from a video, the same here and on its own
// page: its map and mode, how it ended, and that it's no match at all.
function matchAsks({ f }, fix) {
  const s = f.summary, askEnd = !f.twin && !s.result && !s.video.said.end, open = (x) => !f.twin && (!x || fix);
  // As the player said it, or else as it was read.
  const end = s.video.said.end || { victory: "won", out: "lost" }[s.result];
  const pick = (what, now, groups, none) => {
    const other = now && !groups.some((g) => g[1].includes(now)) ? `<option selected>${esc(now)}</option>` : "";
    return `<select data-say="${what}" data-id="${esc(f.id)}" aria-label="${none}"><option value="">${none}</option>${other}${groups.map(([t, l]) => `<optgroup label="${esc(t)}">${l.map((x) => `<option value="${esc(x)}" ${x === now ? "selected" : ""}>${esc(MAP_TITLE[x] || x)}</option>`).join("")}</optgroup>`).join("")}</select>`;
  };
  return {
    askEnd,
    map: open(f.map) ? pick("map", f.map, state.game?.maps || [], "Which map?") : "",
    mode: open(f.mode) ? pick("mode", f.mode, state.game?.modes || [], "Which mode?") : "",
    end: askEnd || (fix && !f.twin) ? `<div class="im-q" role="group" aria-label="How it ended"><span>${askEnd ? "The end couldn't be read. Did you win?" : "How did it end?"}</span>${[["won", "Won"], ["lost", "Lost"], ["cut", "It's not the whole match"]].map(([k, t]) => `<button class="btn small" data-end="${k}" data-id="${esc(f.id)}" aria-pressed="${end === k}">${t}</button>`).join("")}</div>` : "",
    fix: f.twin ? "" : `<button class="btn small" data-fix="${esc(f.id)}" aria-pressed="${!!fix}">${fix ? `${ico("check")}Done` : `${ico("pencil")}Correct`}</button>`,
  };
}
const toClip = (v) => `<button class="btn small" data-place="clip" data-v="${esc(v.id)}" title="Keep it for highlights only">${ico("arrow-right")}It's a clip</button>`;
const toMatch = (v) => `<button class="btn small" data-place="match" data-v="${esc(v.id)}" title="Put it in your matches and stats">${ico("arrow-left")}It's a match</button>`;
const TWIN = { recorded: "You already have this one: the app recorded it too. It counts once." };
function wireAsks(el, send) {
  $$("[data-say]", el).forEach((x) => (x.onchange = () => { if (x.value) send("say_old_match", { id: x.dataset.id, said: { [x.dataset.say]: x.value } }, null, `[data-fix="${x.dataset.id}"]`); }));
  $$("[data-end]", el).forEach((b) => (b.onclick = () => send("say_old_match", { id: b.dataset.id, said: { end: b.dataset.end } }, null, `[data-fix="${b.dataset.id}"]`)));
  $$("[data-place]", el).forEach((b) => (b.onclick = () => send("place_old_video", { id: b.dataset.v, to: b.dataset.place }, b.dataset.place === "clip" ? "Moved to your clips. It's out of your matches and stats." : "Moved to your matches.")));
}

// The same on the match's own page, under its title.
async function videoAsks(id) {
  if (!state.old) await loadOld();
  const box = $("#from-video"); if (!box || state.report?.view.session.id !== id) return;
  const v = state.old?.videos.find((x) => x.found.some((f) => f.id === id)), f = v?.found.find((x) => x.id === id);
  if (!f) return;
  const r = state.report, a = f.is_match ? matchAsks({ v, f }, r.fix) : null;
  const note = !a ? "This one is in your clips, so it's not in your matches and stats." : f.twin ? TWIN[f.twin] || "This match is in another of your videos too. It counts once." : f.summary.video.said.end === "cut" ? "Not a whole match, so it stays out of your stats." : a.map || a.mode ? r.fix ? "Pick what's right." : "The app couldn't read all of this one." : a.askEnd ? "" : "Is something wrong here? You can correct it.";
  box.innerHTML = `<section class="fv${a?.askEnd || (a && imAsks({ v, f })) ? " ask" : ""}" aria-label="About this match">${ico("video")}<div class="fv-b">${note ? `<span>${note}</span>` : ""}${a && (a.map || a.mode) ? `<div class="im-m">${a.map}${a.mode}</div>` : ""}${a?.end || ""}</div><div class="fv-d">${a ? a.fix + toClip(v) : toMatch(v)}</div></section>`;
  if ($("[data-fix]", box)) $("[data-fix]", box).onclick = () => { r.fix = !r.fix; videoAsks(id).then(() => $("[data-fix]", box)?.focus()); };
  wireAsks(box, async (cmd, args, done, focus) => {
    let view; try { state.old = await invoke(cmd, args); view = blueVsRed(await invoke("get_session", { id })); } catch (e) { toast(esc(e)); return; }
    if (state.report !== r) return;
    r.view = view; drawReport("edit"); await videoAsks(id);
    if (focus) $(focus)?.focus(); if (done) toast(done);
  });
}

function matchRow({ v, f }) {
  const s = f.summary, said = s.video.said, fix = imState.fix === f.id, a = matchAsks({ v, f }, fix), askEnd = a.askEnd;
  const map = a.map || `<b>${esc(mapLook(f.map)?.title || "Unknown map")}</b>`, mode = a.mode || `<span>${f.mode ? modeName(s) : "Unknown mode"}</span>`;
  const note = f.twin ? TWIN[f.twin] || "This match is in another of your videos too. It counts once." : said.end === "cut" ? "Not a whole match, so it stays out of your stats." : askEnd ? "" : v.moved ? "You put it here." : `Known by ${andList(v.signs.map((k) => SIGNS[k]).filter(Boolean))}.`;
  return `<div class="im-r ${f.twin ? "twin" : ""}" data-fk="v:${esc(v.id)}${f === v.found[0] ? "" : esc(f.id)}">
    <button class="im-t" data-game="${esc(f.id)}" aria-label="Open this match">${thumb({ id: f.id, map: f.map })}</button>
    <div class="im-n"><div class="im-m">${map}${mode}</div><small>${videoDay(f.started_ms)}, ${plural(s.totals.elims, "elim")}, ${plural(s.totals.deaths, "death")}</small>${note ? `<small>${note}</small>` : ""}
      ${a.end}</div>
    ${askEnd ? "" : resultBadge(s)}
    <div class="im-do">${a.fix}${toClip(v)}</div></div>`;
}
function clipRow(v) {
  const f = v.found[0], m = f && [...f.moments].sort((a, b) => b.score - a.score)[0], long = v.signs.some((k) => k !== "short");
  const why = v.moved ? "You put it here" : NO_MATCH[v.signs[0]] || "";
  return `<div class="im-r" data-fk="v:${esc(v.id)}"><span class="im-s">${m ? stillTag(m.path, m.still_ms) : stillTag(v.path, v.length_ms / 2)}<i>${clock(v.length_ms)}</i></span>
    <div class="im-n"><b>${esc(m ? momentName({ ...m, s: f }) : "No highlights found")}</b><small>${[f?.map && mapLook(f.map).title, videoDay(v.at_ms)].filter(Boolean).map(esc).join(", ")}</small>${long || v.moved ? `<small>${why}.</small>` : ""}</div>
    <div class="im-do">${toMatch(v)}</div></div>`;
}

function wireImport(el) {
  const send = async (cmd, args, done, focus) => {
    try { state.old = await invoke(cmd, args); } catch (e) { toast(esc(e)); return; }
    paintImport(); if (focus) $(focus)?.focus(); if (done) toast(done);
  };
  if ($("#im-add")) $("#im-add").onclick = addOldFolder;
  $$("[data-all]", el).forEach((b) => (b.onclick = () => { imState.all[b.dataset.all] = true; paintImport(); }));
  $$("[data-game]", el).forEach((b) => (b.onclick = () => { location.hash = `#/game/${encodeURIComponent(b.dataset.game)}`; }));
  $$("[data-to]", el).forEach((a) => (a.onclick = () => { if (a.dataset.to === "old") state.hlFrom = "old"; else state.maFrom = "video"; }));
  $$("[data-fix]", el).forEach((b) => (b.onclick = () => { imState.fix = imState.fix === b.dataset.fix ? null : b.dataset.fix; paintImport(); $(`[data-fix="${b.dataset.fix}"]`)?.focus(); }));
  wireAsks(el, send);
}

// How far each video being read is, without drawing the page again.
function importProgress() {
  const busy = new Map(state.old?.now.reading || []);
  $$("#im .im-v").forEach((x) => { const p = busy.get(x.dataset.v); x.classList.toggle("on", p != null); $(".im-p i", x).style.width = `${((p || 0) * 100).toFixed(0)}%`; });
}
