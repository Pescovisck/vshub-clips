"use strict";
// What the app wasn't sure of in a match, one question at a time beside the
// video: its best guess to confirm, someone else to pick, or leave it. The
// answers teach the app (app/src/confirm.rs, taught.rs).

// The questions of the round on screen, or of the whole game.
const askShown = ({ view, matchIdx }, list = view.questions) => (list || []).filter((q) => matchIdx < 0 || q.round === matchIdx);
const isYou = (r, n) => !!n && n === playerName(r.view.session.matches[0] || {});

// The kill feed row in question, with a gap where the name goes.
function askRow(r, q) {
  const s = r.view.session, k = s.matches[q.round].kills?.[q.rows[0]], gap = `<b class="ask-gap">?</b>`;
  const name = (n, slot) => (isYou(r, n) ? "You" : nameHtml(n, slot));
  if (q.ask === "elim") return `You eliminated ${gap}`;
  if (q.ask === "death") return `${gap} eliminated you`;
  if (!k) return "";
  const verb = k.revive ? "revived" : "eliminated", a = name(k.killer, k.killer_team), b = isYou(r, k.victim) ? "you" : nameHtml(k.victim, k.victim_team);
  if (q.ask === "killer" || q.ask === "reviver") return `${gap} ${verb} ${b}`;
  if (q.ask === "victim" || q.ask === "revived") return `${a} ${verb} ${gap}`;
  return `${a} eliminated ${b}`;
}
const askTitle = (q) => {
  const g = q.guesses[0];
  if (g) return q.ask === "weapon" ? `Is this the ${esc(g.name)}?` : `Is this ${nameHtml(g.name, g.team)}?`;
  return { elim: "Who did you eliminate?", death: "Who eliminated you?", weapon: "Which weapon is this?" }[q.ask] || "Who is this?";
};

// A part of the frame at a moment, as a still. The game pins its feed to the
// right edge and the rest to the middle on screens of another shape.
function askPicture(r, q) {
  const p = q.picture, c = p && r.view.chunks.find((x) => x.exists && p.at_ms >= x.start_ms && p.at_ms < x.end_ms);
  if (!c) return "";
  return `<button class="ask-pic" title="Watch it"><video muted playsinline preload="auto" tabindex="-1" aria-hidden="true" src="${esc(`${fileSrc(c.path)}#t=${((p.at_ms - c.start_ms) / 1000).toFixed(2)}`)}"></video><span>${ICON.play}</span></button>`;
}
function placePicture(el, [x, y, w, h]) {
  const v = $("video", el);
  const place = () => {
    const k = 16 / 9 / (v.videoWidth / v.videoHeight || 16 / 9), W = w * k, X = x + w > 0.995 ? 1 - W : 0.5 + (x - 0.5) * k;
    v.style.cssText = `width:${100 / W}%;left:${(-100 * X) / W}%;top:${(-100 * y) / h}%`;
    el.style.aspectRatio = `${w * 16} / ${h * 9}`;
  };
  v.onloadedmetadata = place; place();
  v.onerror = () => (el.hidden = true);
}
// The icon as it was read: how white each of its 38 by 32 pixels was.
function drawIcon(c, text) {
  const b = atob(text), g = c.getContext("2d"), img = g.createImageData(38, 32);
  let top = 1;
  for (let i = 0; i < b.length; i++) top = Math.max(top, b.charCodeAt(i));
  for (let i = 0; i < 38 * 32; i++) img.data.set([255, 255, 255, (255 * b.charCodeAt(i)) / top], i * 4);
  g.putImageData(img, 0, 0);
}

// In the feed, in place of a name the app isn't sure of: its best guess, to confirm.
function askChip(it) {
  const v = state.report?.view; if (!v || v.live) return "";
  const s = v.session, mine = it.type !== "kill";
  const q = (v.questions || []).find((x) => x.ask !== "weapon" && x.guesses.length && (mine ? x.event === it.id : x.event == null && s.matches[x.round] === it.match && it.match.kills[x.rows[0]] === it.k));
  return q ? `${mine ? "" : " "}<button class="ask-q" data-ask="${esc(q.id)}" title="Not sure. Click to confirm">${esc(q.guesses[0].name)}?</button>` : "";
}

// The line above the feed.
function askBar(r) {
  const n = askShown(r).length;
  return n && !r.view.live ? `<button class="ask-bar" id="ask-open">${ico("circle-question-mark")}<b>${plural(n, "thing")} to confirm</b><span>Start${ico("chevron-right")}</span></button>` : "";
}
const hasAnswers = (r) => !r.view.live && (r.view.answered?.length || r.view.skipped?.length);

// Draws the panel over the feed, or the line that opens it.
function drawAsk(r) {
  const el = $("#ask"), box = $(".feedbox"); if (!el) return;
  const list = askShown(r), open = r.ask && !r.view.live;
  box.classList.toggle("asking", !!open);
  $$("video", el).forEach((v) => { v.onerror = null; letGo(v); });
  if (!open) {
    el.innerHTML = askBar(r);
    if ($("#ask-open")) $("#ask-open").onclick = () => { r.ask = { done: 0, view: "ask" }; drawAsk(r); };
    return;
  }
  if (r.ask.view === "answers") return drawAnswers(r, el);
  const q = list.find((x) => x.id === r.ask.first) || list[0];
  const close = () => { r.ask = null; drawAsk(r); };
  const head = (t) => `<div class="ask-h"><span>${t}</span><button class="ask-x" id="ask-close">${ico("arrow-left")}Back to feed</button></div>`;
  if (!q) {
    const later = askShown(r, r.view.skipped).length;
    el.innerHTML = `${head("")}<div class="ask-end"><b>That's everything.</b><p>${r.ask.done ? "Your answers also name the same misreads and icons in your other matches." : ""}${later ? ` ${plural(later, "question")} skipped.` : ""}</p>
      ${hasAnswers(r) ? `<button class="btn" id="ask-list">See your answers</button>` : ""}</div>`;
    $("#ask-close").onclick = close;
    if ($("#ask-list")) $("#ask-list").onclick = () => { r.ask.view = "answers"; drawAsk(r); };
    return;
  }
  const origin = reportRange()[2], g = q.guesses[0], weapon = q.ask === "weapon";
  el.innerHTML = `${head(`${r.ask.done + 1} of ${r.ask.done + list.length}`)}
    <div class="ask-c">
      <h3>${askTitle(q)}</h3>
      ${weapon && q.icon ? `<canvas class="ask-icon" width="38" height="32" role="img" aria-label="The icon as it was read"></canvas>` : ""}
      ${askPicture(r, q)}
      <p>${askRow(r, q)}<i>${clock(q.t_ms - origin)}</i></p>
      ${q.read ? `<p class="ask-read">Read as “${esc(q.read)}”</p>` : ""}
      ${weapon && q.rows.length > 1 ? `<p class="ask-read">Seen ${q.rows.length} times in this match</p>` : ""}
      ${g ? `<button class="btn primary" id="ask-yes">${ico("check")}Yes</button>` : ""}
      <div class="ask-pick" id="ask-pick" ${g ? "hidden" : ""}></div>
      <div class="ask-f">${g ? `<button id="ask-other" aria-expanded="false">${weapon ? "Something else" : "Someone else"}</button>` : "<span></span>"}<button id="ask-skip">Skip${ico("chevron-right")}</button></div>
    </div>`;
  if (weapon && q.icon) drawIcon($(".ask-icon", el), q.icon);
  const pic = $(".ask-pic", el);
  if (pic) { placePicture(pic, q.picture.rect); pic.onclick = () => footage.seek(q.picture.at_ms - LEAD(), true); }
  const say = (cmd, more) => askSay(r, cmd, { id: q.id, ...more });
  const is = (answer) => say("answer_question", { answer });
  $("#ask-close").onclick = close;
  $("#ask-skip").onclick = () => say("skip_question");
  if (g) $("#ask-yes").onclick = () => is(g.name);
  const pick = $("#ask-pick"), fill = () => (weapon ? pickWeapon(pick, q, is) : pickPlayer(pick, r, q, is));
  if (g) $("#ask-other").onclick = (e) => { pick.hidden = !pick.hidden; e.currentTarget.setAttribute("aria-expanded", !pick.hidden); if (!pick.hidden) fill(); };
  else fill();
  // The big picture shows the same moment, unless it's being watched.
  if (pic && footage && footage.v.paused) footage.seek(q.picture.at_ms, false);
}

// Everyone it can have been, by team; the likely ones first.
function pickPlayer(el, r, q, is) {
  const m = r.view.session.matches[q.round], me = playerName(m), k = m.kills?.[q.rows[0]];
  const mine = q.ask === "elim" || q.ask === "death";
  const not = mine ? [] : [["killer", "reviver"].includes(q.ask) ? k?.victim : k?.killer];
  const btn = (n, slot) => `<button class="wp-p" data-n="${esc(n)}"><i style="background:${teamRgb(slot)}"></i>${esc(n)}</button>`;
  const near = q.guesses.slice(1), teams = [];
  for (const t of [...(m.lobby?.teams || [])].sort((a, b) => (b.slot === q.team) - (a.slot === q.team))) {
    const who = t.players.filter((n) => !not.includes(n) && (q.ask !== "elim" || !t.own) && (!mine || n !== me) && !q.guesses.some((g) => g.name === n));
    if (who.length) teams.push(`<div class="wp-team"><div class="wp-th" style="color:${teamText(t.slot)}">${esc(t.own ? "Your team" : t.name || teamLabel(m, t.slot))}</div>${who.map((n) => btn(n, t.slot)).join("")}</div>`);
  }
  el.innerHTML = `${near.length ? `<div class="wp-team"><div class="wp-th">Could also be</div>${near.map((g) => btn(g.name, g.team)).join("")}</div>` : ""}${teams.join("") || (near.length ? "" : `<p class="ask-read">No players were read for this round.</p>`)}`;
  $$("[data-n]", el).forEach((b) => (b.onclick = () => is(b.dataset.n)));
}
// A weapon by name: the likely ones, then what you type.
async function pickWeapon(el, q, is) {
  const all = await invoke("list_weapons") || [];
  const near = q.guesses.slice(1).map((g) => g.name);
  el.innerHTML = `<input type="text" id="ask-w" placeholder="Type a weapon or gadget" aria-label="Weapon or gadget" maxlength="40" autocomplete="off" spellcheck="false"/><div class="ask-ws" id="ask-ws"></div>`;
  const box = $("#ask-w"), out = $("#ask-ws");
  const list = () => {
    const t = box.value.trim().replace(/\s+/g, " "), has = t.toLowerCase();
    const hit = has ? all.filter((w) => w.toLowerCase().includes(has)) : near.length ? near : all;
    const add = t && !all.some((w) => w.toLowerCase() === has);
    out.innerHTML = `${hit.map((w) => `<button class="wp-p" data-w="${esc(w)}">${esc(w)}</button>`).join("")}${add ? `<button class="wp-p new" data-w="${esc(t)}">Add “${esc(t)}”</button>` : ""}${t ? "" : `<button class="wp-p new" data-w="">Not a weapon</button>`}`;
    $$("[data-w]", out).forEach((b) => (b.onclick = () => is(b.dataset.w)));
  };
  box.oninput = list; list();
  box.onkeydown = (e) => { e.stopPropagation(); if (e.key === "Enter") $("[data-w]", out)?.click(); };
  box.focus({ preventScroll: true });
}

// Tell the app, and move on to the next one.
async function askSay(r, cmd, args) {
  if (r.ask?.busy) return;
  if (r.ask) r.ask.busy = true;
  let v;
  try { v = blueVsRed(await invoke(cmd, { sessionId: r.view.session.id, ...args })); }
  catch (e) { toast(esc(e)); return; }
  finally { if (r.ask) r.ask.busy = false; }
  if (state.report !== r) return;
  // One answer can settle several.
  if (r.ask && (cmd === "answer_question" || cmd === "skip_question")) r.ask.done += Math.max(1, askShown(r).length - askShown(r, v.questions).length);
  r.view = v;
  const t = footage?.abs(), playing = footage && !footage.v.paused;
  if (!drawReport("edit") && t != null) footage.seek(t, playing);
}

// What you answered, to take back, and what you skipped.
function drawAnswers(r, el) {
  const origin = reportRange()[2], list = askShown(r, r.view.answered), later = askShown(r, r.view.skipped).length;
  const what = { elim: "You eliminated", death: "Eliminated you", killer: "Got the elim", victim: "Went down", reviver: "Revived someone", revived: "Was revived" };
  el.innerHTML = `<div class="ask-h"><span>Your answers</span><button class="ask-x" id="ask-close">${ico("arrow-left")}Back to feed</button></div>
    <div class="ask-c">${later ? `<div class="ask-a"><div><b>${plural(later, "question")} skipped</b></div><button class="btn small" id="ask-again">${ico("circle-question-mark")}Ask again</button></div>` : ""}
    ${list.map((a, i) => `<div class="ask-a"><div><b>${esc(a.answer || "Not a weapon")}</b><small>${a.ask === "weapon" ? `Icon seen ${a.rows === 1 ? "once" : `${a.rows} times`}` : what[a.ask]}, ${clock(a.t_ms - origin)}</small></div><button class="btn small ghost" data-undo="${i}">${ico("undo-2")}Undo</button></div>`).join("") || (later ? "" : `<p class="ask-read">Nothing answered yet.</p>`)}</div>`;
  $("#ask-close").onclick = () => { r.ask = null; drawAsk(r); };
  if (later) $("#ask-again").onclick = () => { r.ask = { done: 0, view: "ask" }; askSay(r, "ask_skipped", {}); };
  $$("[data-undo]", el).forEach((b) => (b.onclick = () => askSay(r, "undo_answer", { id: list[Number(b.dataset.undo)].id })));
}

// Settings: how much it learned, and forgetting it.
async function wireTaught() {
  const el = $("#taught-n"), b = $("#taught-x"); if (!el) return;
  const [names, icons] = await invoke("taught_count") || [0, 0];
  el.textContent = names + icons ? tr("{names} and {icons}. Kept on this PC only.", { names: plural(names, "misread name"), icons: plural(icons, "weapon icon") }) : tr("Nothing yet. Confirm names and weapons on a match's page.");
  b.hidden = !(names + icons);
  let sure = false;
  b.textContent = tr("Forget all");
  b.onclick = async () => {
    if (!sure) { sure = true; b.textContent = tr("Forget all of it?"); setTimeout(() => { sure = false; b.textContent = tr("Forget all"); }, 4000); return; }
    try { await invoke("forget_taught"); } catch (e) { toast(esc(e)); return; }
    wireTaught();
  };
}
