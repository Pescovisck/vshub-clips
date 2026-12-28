"use strict";
// Captions: what you say in the clips of your reel, written on the video. The
// app hears the words by itself, on this PC; here they're shown, put right by
// hand and drawn. Off until it's turned on, as it needs a download.

// The words of each clip, by its key, on the clock of its start and end:
// { from, to (what was heard), asked (the language chosen, if any), alone, met
// (friends are numbered as in the rest of the reel), lines: [{ from, to, text, who,
// own, picked }] }. A line you changed is your own; without text it's one you took
// out. who is 0 for you and counts friends from 1; picked if you said so.
const CAP_KEY = "vs.words", CAP_LANG = "vs.words.lang";
// This much around the clip is heard too, so it can grow a little.
const CAP_ROOM = 3000;
const cap = { heard: null, bad: {}, now: null, loading: null, status: null };
const capHeard = () => (cap.heard ||= kept(CAP_KEY));
const capKeep = () => keepAll(CAP_KEY, capHeard(), 200);
const capLang = () => { try { return localStorage.getItem(CAP_LANG) || ""; } catch { return ""; } };
const capMb = () => Math.round((cap.status?.bytes || 190e6) / 1e6);
const capStatus = async () => (cap.status = await invoke("captions_status").catch(() => null));
// Everyone's color on the video: yours, then friends'.
const CAP_COLORS = ["#FFFFFF", "#FFE500", "#2EE6A0", "#FF8A4C", "#7CC4FF"];
const capColor = (l) => CAP_COLORS[l.who > 0 ? 1 + (l.who - 1) % (CAP_COLORS.length - 1) : 0];
const capWho = (n) => n > 0 ? `Friend ${n}` : "You";
// The most friends there are in the reel.
const capFriends = () => Math.max(0, ...getReel().items.flatMap((i) => capLines(i).map((l) => l.who || 0)));
const LANG_NAMES = new Intl.DisplayNames(["en"], { type: "language" });

// What was heard of a clip, if it's all of the clip.
function capOf(i) {
  const h = capHeard()[i.key];
  return h && h.from <= i.from + 50 && h.to >= i.to - 50 && h.asked === capLang() ? h : null;
}
// The lines that show in it: those that are mostly inside.
const capLines = (i) => (capHeard()[i.key]?.lines || []).filter((l) => l.text && Math.min(l.to, i.to) - Math.max(l.from, i.from) >= (l.to - l.from) / 2);
// When they show. One person says one thing at a time, and a line only stays on
// after its last word (up to half a second) until someone else starts: two show
// at once only when two really talk at once.
function capShown(i) {
  const lines = capLines(i).sort((a, b) => a.from - b.from);
  return lines.map((l, n) => {
    const next = lines.slice(n + 1), mine = next.find((m) => (m.who || 0) === (l.who || 0)), other = next.find((m) => m.from >= Math.max(l.to - 500, l.from + 500));
    return { l, from: l.from, to: Math.min(l.to, mine?.from ?? Infinity, other?.from ?? Infinity) };
  }).filter((s) => s.to > s.from);
}
// A clip was renamed or deleted.
function capMoved(path, to) { const all = capHeard(), h = all[path]; if (!h) return; delete all[path]; if (to) all[to.path] = h; capKeep(); }

// New lines next to the ones changed by hand, which stay.
function capMerge(old, lines) {
  // Friends' numbers can change when they're heard again: only you and them.
  const own = (old || []).filter((l) => l.own), friend = (l) => (l.was ?? l.who ?? 0) > 0;
  return [...own, ...lines.filter((l) => !own.some((o) => friend(o) === friend(l) && Math.min(o.to, l.to) - Math.max(o.from, l.from) >= Math.min(o.to - o.from, l.to - l.from) / 2))].sort((a, b) => a.from - b.from);
}
// What the app is asked about a clip.
function capAsk(i, from, to) {
  const b = i.base || baseOf(i), f = i.path && clipFrom()[clipName(i.path)];
  return { id: i.id || null, path: i.path || null, from_ms: from, to_ms: to, from_id: f?.id || null, ahead_ms: f ? Math.round(f.to - b.to) : null };
}
// Gives a friend the same number, and so the same color, in every clip.
async function capMeet() {
  const all = getReel().items.map((i) => ({ i, h: capHeard()[i.key] })).filter((c) => c.h?.lines.some((l) => l.who > 0));
  if (all.every((c) => c.h.met)) return;
  const lines = all.map((c) => c.h.lines.filter((l) => l.who > 0));
  const groups = await invoke("same_voices", { clips: all.map((c, n) => ({ clip: capAsk(c.i, c.h.from, c.h.to), lines: lines[n].map((l) => [Math.round(l.from), Math.round(l.to)]) })) }).catch(() => null);
  if (!groups) return;
  // Every group's lines vote for the number they had, in clips done before.
  const votes = {}, flat = lines.flatMap((ls, n) => ls.map((l, k) => ({ l, c: n, met: all[n].h.met || l.picked, was: l.who, g: groups[n][k] })));
  for (const x of flat) if (x.g != null && x.met) { const v = votes[x.g] ||= {}; v[x.was] = (v[x.was] || 0) + 1; }
  const number = {}, taken = new Set(), free = () => { let n = 1; while (taken.has(n) || flat.some((x) => x.met && x.was === n)) n++; return n; };
  for (const [g, v] of Object.entries(votes).sort((a, b) => Math.max(...Object.values(b[1])) - Math.max(...Object.values(a[1])))) {
    const best = Object.keys(v).map(Number).filter((n) => !taken.has(n)).sort((a, b) => v[b] - v[a])[0];
    if (best) taken.add(number[g] = best);
  }
  for (const x of flat) if (x.g != null && !number[x.g]) taken.add(number[x.g] = free());
  // Too short to tell: like the others in that clip it was heard with.
  for (const x of flat) if (!x.l.picked) x.l.who = number[x.g] ?? (x.met ? x.was : number[flat.find((y) => y.c === x.c && y.was === x.was && y.g != null)?.g] ?? x.was);
  for (const c of all) c.h.met = true;
  capKeep();
}
// Hears the clips of the reel that weren't yet, one after the other.
async function capWork() {
  const todo = () => (getReel().captions && cap.status?.ready ? getReel().items.find((i) => !capOf(i) && !cap.bad[i.key]) : null);
  if (cap.now) return cap.now;
  if (!todo()) return;
  cap.now = (async () => {
    for (let i; (i = todo());) {
      cap.on = i.key; capPaint();
      const asked = capLang(), b = i.base || baseOf(i);
      const from = Math.round(i.path ? Math.max(0, i.from - CAP_ROOM) : i.from - CAP_ROOM), to = Math.round(i.path && b.path ? Math.min(Math.max(b.to, i.to), i.to + CAP_ROOM) : i.to + CAP_ROOM);
      try {
        const got = await invoke("hear_clip", { clip: capAsk(i, from, to), language: asked || null });
        const all = capHeard(), was = all[i.key]; delete all[i.key];
        all[i.key] = { from, to, asked, alone: got.alone, language: got.language, lines: capMerge(was?.lines, got.lines) };
        capKeep();
      } catch (e) { cap.bad[i.key] = String(e?.message || e); }
    }
    await capMeet();
  })();
  await cap.now; cap.now = cap.on = null; capPaint();
}
// Resolves once every clip has its words, or says why not.
async function capReady() {
  if (!cap.status) await capStatus();
  if (!cap.status?.ready) throw new Error("Captions need their download first. Download it, or turn captions off.");
  cap.bad = {};
  await capWork();
  const bad = getReel().items.find((i) => !capOf(i));
  if (bad) throw new Error(`Couldn't write the captions of ${bad.name}. ${cap.bad[bad.key] || ""} Try again, or turn captions off.`);
}

// ------------------------------------------------------------- the download
// Gets what hears the words. From then on the app keeps your voice for them.
async function capGet(friends) {
  if (cap.loading != null) return;
  cap.loading = 0; capPaint();
  try {
    await invoke("get_captions_model", { friends }); await capStatus();
    if (friends) await capKeepFriends(true); else await capKeepVoice(true);
  } catch (e) { if (String(e?.message || e) !== "cancelled") toast(esc(e?.message || e), 10000); }
  cap.loading = null; capPaint(); capWork();
}
async function capKeepVoice(on) {
  const s = await invoke("get_settings");
  if (!!s.captions !== on) state.settings = state.settingsCache = await invoke("save_settings", { settings: { ...s, captions: on } });
}
async function capKeepFriends(on) {
  const s = await invoke("get_settings");
  if (!!s.captions_friends !== on) state.settings = state.settingsCache = await invoke("save_settings", { settings: { ...s, captions_friends: on } });
}
const capStop = () => invoke("stop_captions_model").catch(() => {});

// ------------------------------------------------------------- in the reel
const capPart = () => `<div class="rl-f rl-cap" id="rl-cap"><label class="switch"><input type="checkbox" id="cap-on"><span>Captions from your voice</span></label><p id="cap-n" role="status"></p><div class="row" id="cap-do"></div><div id="cap-fr" hidden><label class="switch"><input type="checkbox" id="cap-friends"><span>Friends on Discord too</span></label><p>New matches also keep what Discord plays, by itself on this PC, until the match's video goes. Tell your friends they're recorded. <span id="cap-fr-n"></span></p></div></div>`;
async function capWire() {
  const on = $("#cap-on"), r = getReel(); if (!on) return;
  on.checked = !!r.captions;
  on.onchange = async () => {
    r.captions = on.checked; keepReel(); cap.bad = {};
    if (!on.checked) { capPaint(); return; }
    await capStatus(); if (cap.status?.ready) await capKeepVoice(true).catch(() => {});
    capPaint(); capWork();
  };
  $("#cap-friends").onchange = async (e) => {
    const sw = e.target;
    if (!sw.checked) await capKeepFriends(false).catch(() => {});
    else if ((await capStatus())?.friends_ready) await capKeepFriends(true).catch(() => {});
    else await capGet(true);
    capPaint();
  };
  listenCap();
  if (r.captions) { await capStatus(); capPaint(); capWork(); }
}
let capListens = false;
function listenCap() {
  if (capListens) return; capListens = true;
  listen("captions-model", (e) => { if (cap.loading != null) { cap.loading = e.payload; capPaint(); } });
}
function capPaint() {
  cap.again?.(); capSetting();
  const box = $("#rl-cap"); if (!box) return;
  const r = getReel(), { items } = r, say = (text, buttons = "") => { const p = $("#cap-n"), d = $("#cap-do"); if (p.innerHTML !== text) p.innerHTML = text; if (d._b !== buttons) { d.innerHTML = d._b = buttons; wire(); } };
  const wire = () => {
    if ($("#cap-get")) $("#cap-get").onclick = () => capGet();
    if ($("#cap-stop")) $("#cap-stop").onclick = capStop;
    if ($("#cap-check")) $("#cap-check").onclick = () => capCheck(0);
    if ($("#cap-again")) $("#cap-again").onclick = () => { cap.bad = {}; capWork(); };
  };
  box.hidden = !items.length;
  const fr = $("#cap-fr"), sw = $("#cap-friends"); fr.hidden = !(r.captions && items.length && cap.status?.ready);
  if (cap.loading == null) sw.checked = !!state.settings?.captions_friends; sw.disabled = cap.loading != null;
  $("#cap-fr-n").textContent = cap.status?.friends_ready ? "" : `It needs a download of ${Math.round((cap.status?.friends_bytes || 43e6) / 1e6)} MB, once.`;
  if (!r.captions || !items.length) return say("");
  if (cap.loading != null) return say(`Downloading, ${Math.round(cap.loading * 100)}%. You can go on in the meantime.`, `<button class="btn small" id="cap-stop">${ico("square", "solid")}Stop</button>`);
  if (!cap.status) return say("");
  if (!cap.status.ready) return say(`This needs a download of ${capMb()} MB, once. The words are written on your PC, and from then on your voice is also kept there by itself, until the match's video goes.`, `<button class="btn small primary" id="cap-get">${ico("download")}Download</button>`);
  if (cap.now) return say(`Listening to ${esc(items.find((i) => i.key === cap.on)?.name || "your clips")}, ${plural(items.filter((i) => !capOf(i)).length, "clip")} to go.`);
  const bad = items.find((i) => cap.bad[i.key]);
  if (bad) return say(`${esc(bad.name)}: ${esc(cap.bad[bad.key])}`, `<button class="btn small" id="cap-again">${ico("rotate-ccw")}Try again</button>`);
  const lines = items.map((i) => capLines(i).length), n = lines.reduce((a, b) => a + b, 0), s = state.settings;
  const off = s && !(s.record_audio !== false && s.record_mic) ? ` Your microphone isn't recorded. <a href="#/settings">Turn it on in Settings</a> to get your voice in new matches.` : "";
  const mixed = items.some((i) => capHeard()[i.key]?.alone === false);
  const check = `<button class="btn small" id="cap-check">${ico("pencil")}Check the words</button>`;
  if (!n) return say(`Nobody was heard talking in these clips.${off}`, check);
  say(`${plural(n, "line")} in ${plural(lines.filter(Boolean).length, "clip")}.${mixed ? " Some come from all the sound of a clip, so they can be from the game or from other players." : ""}${off}`, check);
}

// ------------------------------------------------------------- checking the words
// The clips of the reel one by one, with their lines to change.
async function capCheck(n) {
  const items = getReel().items, i = items[n], box = $("#clip-now"); if (!i || !box) return;
  const chunks = i.path ? [{ path: i.path, start_ms: 0, end_ms: (i.base || i).to, exists: true }] : await footageOf(i.id, i.from, i.to);
  if (!chunks.length) { toast("The video of this clip is gone."); return; }
  closeClip();
  const langs = (cap.status?.languages || []).map((l) => [l, LANG_NAMES.of(l)]).sort((a, b) => a[1].localeCompare(b[1]));
  box.innerHTML = `<div class="cn-v"></div>
    <div class="cn-b cap-b"><h2>Check the words</h2>
      <div class="cap-n">${items.length > 1 ? `<button class="btn small" id="cap-prev" aria-label="Previous clip" ${n ? "" : "disabled"}>${ico("chevron-left")}</button>` : ""}<span><b>${esc(i.name)}</b>${items.length > 1 ? `<small>Clip ${n + 1} of ${items.length}</small>` : ""}</span>${items.length > 1 ? `<button class="btn small" id="cap-next" aria-label="Next clip" ${n < items.length - 1 ? "" : "disabled"}>${ico("chevron-right")}</button>` : ""}</div>
      <p id="cap-said" role="status"></p><div class="cap-list" id="cap-list"></div>
      <div class="row"><button class="btn small" id="cap-add">${ico("plus")}Add a line here</button><button class="btn small" id="cap-first" hidden>${ico("rotate-ccw")}Undo my changes</button></div>
      <label class="cap-lang" for="cap-lang">Language<select id="cap-lang"><option value="">Find out by itself</option>${langs.map(([l, name]) => `<option value="${l}" ${l === capLang() ? "selected" : ""}>${esc(name)}</option>`).join("")}</select></label>
      <div class="row"><button class="btn primary" id="cn-close">${ico("check")}Done</button></div></div>`;
  const host = $(".cn-v", box), seek = clipPlayer(host, chunks, i.from, i.to), v = $("video", host), now = () => i.from + +$("#cn-at").value;
  const over = document.createElement("div"); over.className = "cap-over"; host.prepend(over);
  const heard = () => capHeard()[i.key];
  const show = () => { if (!host.isConnected) return; const t = now(); over.innerHTML = capShown(i).filter((s) => s.from <= t && t < s.to).reverse().map(({ l }) => `<span style="color:${capColor(l)}">${esc(l.text)}</span>`).join(""); };
  v.addEventListener("timeupdate", show); v.addEventListener("seeked", show);
  const mine = (l) => { l.own = true; capKeep(); $("#cap-first").hidden = false; show(); };
  function list() {
    const h = heard(), lines = capLines(i), busy = !capOf(i) && !cap.bad[i.key];
    $("#cap-said").textContent = busy ? "Listening…" : cap.bad[i.key] || (!lines.length ? "Nobody was heard talking in this clip." : h?.alone === false ? "Your voice wasn't kept by itself here, so take out what others or the game say." : "");
    $("#cap-first").hidden = !h?.lines.some((l) => l.own); $("#cap-add").disabled = !h;
    const el = $("#cap-list"), friends = capFriends();
    // Who says it, once there's more than you.
    const who = (l) => friends || h?.lines.some((l) => l.who === 0) && state.settings?.captions_friends ? `<select class="cap-who" style="--who:${capColor(l)}" aria-label="Who says it">${[...Array(friends + 2).keys()].map((n) => `<option value="${n}" ${n === (l.who || 0) ? "selected" : ""}>${n > friends ? "Someone else" : capWho(n)}</option>`).join("")}</select>` : "";
    el.innerHTML = lines.map((l) => `<div class="cap-l"><button class="btn small" aria-label="Play from ${clock(l.from - i.from)}">${clock(Math.max(0, l.from - i.from))}</button><textarea rows="${l.text.length > 24 ? 2 : 1}" maxlength="90" aria-label="Line at ${clock(l.from - i.from)}">${esc(l.text)}</textarea>${who(l)}<button class="rl-x" aria-label="Take out this line" title="Take out">${ico("x")}</button></div>`).join("");
    $$(".cap-l", el).forEach((row, k) => {
      const l = lines[k], [play, out] = $$("button", row), text = $("textarea", row);
      const says = $("select", row);
      if (says) says.onchange = () => { l.was ??= l.who || 0; l.who = +says.value; l.picked = true; mine(l); list(); $$(".cap-who", el)[k]?.focus(); };
      play.onclick = () => seek(Math.max(i.from, l.from), true);
      text.onfocus = () => { if (v.paused) seek(Math.max(i.from, l.from) + 1, false); };
      text.oninput = () => { l.text = text.value.replace(/\s+/g, " ").trim(); mine(l); };
      text.onkeydown = (e) => { if (e.key === "Enter") { e.preventDefault(); const next = $$("textarea", el)[k + 1]; if (next) next.focus(); else text.blur(); } };
      out.onclick = () => { l.text = ""; mine(l); list(); ($$(".cap-l", el)[Math.min(k, lines.length - 2)]?.querySelector(".rl-x") || $("#cap-add")).focus(); };
    });
    show();
  }
  // Called whenever something was heard. Not over what's being typed.
  let sawAll = !!capOf(i);
  cap.again = () => { if (!host.isConnected) { cap.again = null; return; } const all = !!capOf(i) || !!cap.bad[i.key]; if (all !== sawAll) { sawAll = all; list(); } };
  $("#cap-add").onclick = () => {
    const h = heard(); if (!h) return;
    v.pause();
    // Behind the line that shows here, if any.
    const at = Math.min(now(), i.to - 500), from = Math.min(capLines(i).filter((l) => !(l.who > 0) && l.from <= at && l.to > at).reduce((t, l) => Math.max(t, l.to), at), i.to - 500), next = capLines(i).find((l) => l.from > from && !(l.who > 0)), l = { from, to: Math.min(from + 2000, i.to, next?.from ?? Infinity), text: "…", who: 0, own: true };
    h.lines.push(l); h.lines.sort((a, b) => a.from - b.from); mine(l); list();
    const t = $$(".cap-l textarea", box)[capLines(i).indexOf(l)]; t?.focus(); t?.select();
  };
  const again = () => { sawAll = false; list(); capWork(); };
  $("#cap-first").onclick = () => { delete capHeard()[i.key]; delete cap.bad[i.key]; capKeep(); again(); };
  $("#cap-lang").onchange = (e) => { try { localStorage.setItem(CAP_LANG, e.target.value); } catch {} cap.bad = {}; again(); };
  if ($("#cap-prev")) { $("#cap-prev").onclick = () => capCheck(n - 1); $("#cap-next").onclick = () => capCheck(n + 1); }
  $("#cn-close").onclick = closeClip;
  box.addEventListener("close", capPaint, { once: true });
  list(); box.showModal(); seek(i.from, false); $("#cn-play").innerHTML = `${ico("play")}Play`; capWork();
}

// ------------------------------------------------------------- on the video
// Where captions go in a layout: low in the game, but clear of whatever lies
// over it there. The middle of the line, the height it ends at, and the room.
function capPlace(f) {
  const game = f.pieces.find((p) => p.id === "game") || { x: 0, y: 0, w: 1, h: 1 }, over = f.pieces.slice(f.pieces.indexOf(game) + 1);
  const high = 2.5 * capSize(f) / f.H, least = game.y + game.h * 0.45;
  let end = game.y + game.h * (f.W < f.H * 1.2 ? 0.84 : 0.88);
  for (let again = true; again;) {
    again = false;
    for (const p of over) if (p.y < end && p.y + p.h > end - high && p.x < game.x + game.w * 0.85 && p.x + p.w > game.x + game.w * 0.15 && p.y - 0.01 > least + high) { end = p.y - 0.01; again = true; }
  }
  return { x: game.x + game.w / 2, y: end, w: Math.min(game.w * 0.9, 0.9) };
}
const capSize = (f) => Math.round(Math.min(f.W, f.H * 1.1) * 0.058);
// A line as a picture, on one row or two, and where it goes.
function capDraw(text, f, at, color) {
  const c = document.createElement("canvas"), g = c.getContext("2d"), room = at.w * f.W;
  let size = capSize(f), rows;
  const font = () => { g.font = `800 ${size}px "Geist", "Segoe UI", "Malgun Gothic", "Yu Gothic UI", "Microsoft YaHei UI", sans-serif`; };
  const wide = (t) => g.measureText(t).width + size * 0.5;
  for (;;) {
    font();
    if (wide(text) <= room) { rows = [text]; break; }
    // The two rows as even as they get. Without spaces it can break anywhere.
    const parts = text.includes(" ") ? text.split(" ").map((w, i, a) => [a.slice(0, i).join(" "), a.slice(i).join(" ")]) : [...text].map((_, i, a) => [a.slice(0, i).join(""), a.slice(i).join("")]);
    rows = parts.slice(1).sort((a, b) => Math.max(...a.map(wide)) - Math.max(...b.map(wide)))[0] || [text];
    if (rows.every((r) => wide(r) <= room) || size < 16) break;
    size = Math.floor(size * 0.92);
  }
  const step = size * 1.16, edge = size * 0.24;
  c.width = Math.ceil(Math.min(f.W, Math.max(...rows.map(wide)))); c.height = Math.ceil(step * rows.length + edge * 2);
  font(); g.textAlign = "center"; g.textBaseline = "alphabetic"; g.lineJoin = "round"; g.lineWidth = size * 0.22; g.strokeStyle = "#0D0D0D"; g.fillStyle = color;
  const each = (draw) => rows.forEach((r, i) => draw(r, c.width / 2, edge + step * i + size * 0.88));
  each((...a) => g.strokeText(...a)); each((...a) => g.fillText(...a));
  return { c, place: { x: at.x - c.width / f.W / 2, y: at.y - c.height / f.H, w: c.width / f.W, h: c.height / f.H } };
}
// The captions of a clip for the app to draw. Their pictures go with the rest.
async function capScene(i, f, pictures) {
  await document.fonts?.load('800 40px "Geist"').catch(() => {});
  const at = capPlace(f), out = [];
  for (const { l, from, to } of capShown(i)) {
    // The lowest place that's free.
    const { c, place } = capDraw(l.text, f, at, capColor(l)), now = out.filter((o) => o.to_ms > Math.round(from)).map((o) => o.place);
    const y = [at.y, ...now.map((p) => p.y - 0.004)].map((end) => end - place.h).sort((a, b) => b - a).find((y) => y >= 0 && now.every((p) => y >= p.y + p.h || y + place.h <= p.y));
    if (y == null) continue;
    place.y = y;
    out.push({ from_ms: Math.round(from), to_ms: Math.round(to), index: pictures.length, place });
    pictures.push(await base64(await new Promise((ok) => c.toBlob(ok, "image/png"))));
  }
  return out;
}

// ------------------------------------------------------------- in Settings
function capSetting() {
  const p = $("#f-words-n"); if (!p) return;
  p.textContent = cap.loading != null ? `Downloading, ${Math.round(cap.loading * 100)}%` : `Writes what you say on your reels. It's done on this PC, with a download of ${capMb()} MB, and keeps your voice by itself until the match's video goes.`;
}
// The switch: on gets the download, off takes it away again.
function wireCapSetting() {
  const sw = $("#f-words"), fr = $("#f-friends"); if (!sw) return;
  fr.addEventListener("change", async (e) => {
    e.stopPropagation();
    if (!fr.checked) return void await capKeepFriends(false);
    await capStatus();
    if (!cap.status?.ready) { fr.checked = false; toast("Turn on captions from your voice first."); return; }
    if (cap.status.friends_ready) await capKeepFriends(true); else await capGet(true);
    if (fr.isConnected) fr.checked = !!state.settings?.captions_friends;
  });
  listenCap(); capStatus().then(capSetting);
  sw.addEventListener("change", async (e) => {
    e.stopPropagation(); // it saves by itself
    if (sw.checked) { await capStatus(); if (cap.status?.ready) await capKeepVoice(true); else await capGet(); if (sw.isConnected) sw.checked = !!cap.status?.ready; }
    else { await capKeepVoice(false); await capKeepFriends(false); const f = $("#f-friends"); if (f) f.checked = false; await invoke("remove_captions_model").catch(() => {}); await capStatus(); const r = getReel(); r.captions = false; keepReel(); capSetting(); }
  });
}
