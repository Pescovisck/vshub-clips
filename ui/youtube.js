"use strict";
// Publishing a saved clip to the player's YouTube channel: connecting it, one
// short form, and how the upload goes. The app's side is youtube.rs. In builds
// that can't publish, state.yt stays null and none of this shows.
// state.yt: { connected, test }. state.ytNow: the upload going on or just over,
// { path, name, p, waiting, stopping, video, error }.

const YT_SEE = [["private", "Private", "Only you can watch it. You can change this on YouTube later."], ["unlisted", "Unlisted", "Anyone with the link can watch it."], ["public", "Public", "Everyone can find and watch it."]];
const ytBytes = (s) => new TextEncoder().encode(s).length;
const ytDrafts = new Map();
// What the app published, remembered with the video (videos.js): { at, id }. YouTube
// lets apps keep a video's id for 30 days, and not after the channel is
// disconnected. Without it the video still counts as published.
const YT_KEEP = 30 * 86400e3;
const ytOf = (path) => { const v = videoNotes()[clipName(path)]; return (v?.posted && v.yt) || null; };
function ytForget(all = false) {
  const old = Object.values(videoNotes()).filter((v) => v.yt?.id && (all || Date.now() - v.yt.at > YT_KEEP));
  if (old.length) { old.forEach((v) => delete v.yt.id); keepVideos(); }
}
const ytOpen = (page, id = null) => invoke("youtube_open", { page, id }).catch((e) => toast(esc(e)));

async function ytRefresh() {
  try { state.yt = (await invoke("youtube_status")) || null; } catch { state.yt = null; }
  return state.yt;
}
const ytGoing = () => state.ytNow && !state.ytNow.video && !state.ytNow.error;

// The small button in the header while something goes up.
function ytChip() {
  ytButton();
  const b = $("#yt-btn"), n = state.ytNow; if (!b) return;
  b.hidden = !ytGoing(); if (b.hidden) return;
  $("span", b).textContent = b.title = n.waiting ? "YouTube: waiting for the connection" : `YouTube ${Math.floor(n.p * 100)}%`;
}
// The button in a video's box: Publish, how the upload goes, or the way to the
// video on YouTube. Then publishing it again is in the "..." menu.
let ytButton = () => {};
const ytButtonFor = (c, at) => {
  let shown = null;
  return () => {
    const going = ytGoing() && state.ytNow.path === c.path, had = ytOf(c.path), now = !state.yt ? "" : going ? "going" : had?.id ? "see" : had ? "studio" : "publish";
    if (now !== shown) {
      const main = (icon, text) => `<button class="btn primary" id="cn-yt-go">${ico(icon)}<span>${text}</span></button>`;
      at.innerHTML = { "": "", going: main("upload", ""), publish: main("upload", "Publish to YouTube"), see: main("external-link", "View on YouTube"), studio: main("external-link", "Open YouTube Studio") }[now]
        + (now === "see" || now === "studio" ? `<button class="btn" id="cn-yt-more" title="More options" aria-label="More options" popovertarget="cn-yt-menu">${ico("ellipsis")}</button><div class="cn-menu" id="cn-yt-menu" popover><button class="btn small ghost" id="cn-yt-again">${ico("upload")}Publish again</button></div>` : "");
      at.hidden = !now; shown = now;
      const go = $("#cn-yt-go", at), more = $("#cn-yt-menu", at);
      if (go) go.onclick = () => { if (now === "see") ytOpen("video", ytOf(c.path).id); else if (now === "studio") ytOpen("studio"); else publishClip(c); };
      if (more) {
        more.ontoggle = (e) => { if (e.newState !== "open") return; const r = $("#cn-yt-more", at).getBoundingClientRect(); more.style.left = `${Math.max(8, Math.min(r.left, innerWidth - more.offsetWidth - 8))}px`; more.style.top = `${r.bottom + 4}px`; };
        $("#cn-yt-again", at).onclick = () => publishClip(c);
      }
    }
    if (now === "going") $("#cn-yt-go span", at).textContent = `Uploading ${Math.floor(state.ytNow.p * 100)}%`;
    const posted = $("#cn-posted"); if (posted) posted.checked = !!videoFacts(c).posted;
  };
};
function ytBoot() {
  ytForget(); ytRefresh();
  $("#yt-btn").onclick = () => { if (state.ytNow) showPublish(state.ytNow.clip); };
  listen("youtube", (e) => {
    const ev = e.payload, n = state.ytNow; if (!n || n.path !== ev.path) return;
    Object.assign(n, { p: ev.progress, waiting: ev.waiting, video: ev.video, error: ev.error });
    if (ev.video) setPosted(ev.path, true, { at: Date.now(), id: ev.video.id }); else if (ev.error) paintVideos();
    ytChip();
    const here = $("#yt-dlg")?.dataset.path === ev.path;
    if (ev.video || ev.error) {
      if (ev.error) ytRefresh().then(() => here && ytPaint());
      if (!here) {
        if (ev.video) { toast(`${esc(n.name)} is on YouTube. <button class="btn small primary" id="yt-see">${ico("external-link")}Watch it there</button>`, 15000); $("#yt-see").onclick = () => ytOpen("video", ev.video.id); }
        else if (ev.error === "cancelled") toast("Stopped. Nothing was published.");
        else toast(`Couldn't publish ${esc(n.name)}: ${esc(ev.error)}`, 15000);
      }
    }
    if (here) ytPaint(); else if (ev.video) state.ytNow = null;
  });
}

// ------------------------------------------------------------- the dialog
// clip: { path, title, map }, a file in the clips folder.
let ytPaint = () => {};
async function showPublish(clip) {
  if ($("#yt-dlg") || !(await ytRefresh())) return;
  if (typeof closeClip === "function") closeClip();
  const box = document.createElement("dialog"); box.id = "yt-dlg"; box.className = "clip-now yt"; box.dataset.path = clip.path; box.setAttribute("aria-labelledby", "yt-h");
  box.innerHTML = `<video controls playsinline preload="metadata" src="${esc(fileSrc(clip.path))}"></video><div class="cn-b" id="yt-b"></div>`;
  document.body.appendChild(box);
  const v = $("video", box), body = $("#yt-b", box); viewerSound(v);
  let linking = false, problem = "", shown = "";
  // A half-filled form is still there when the dialog is opened again.
  const draft = ytDrafts.get(clip.path) || { title: clip.title.slice(0, 100), description: clip.map ? `THE FINALS, ${mapLook(clip.map).title}` : "THE FINALS", visibility: "private", kids: false };
  ytDrafts.set(clip.path, draft);
  const close = () => { if (linking) invoke("youtube_stop").catch(() => {}); v.pause(); v.removeAttribute("src"); v.load(); ytPaint = () => {}; box.remove(); };
  box.addEventListener("close", close);
  box.onclick = (e) => { const p = e.target.closest?.("[data-page]"); if (p) ytOpen(p.dataset.page); };
  const links = `<button class="lnk" data-page="terms">YouTube Terms of Service</button>`, own = `<button class="lnk" data-page="privacy">VSHUB Clips privacy policy</button>`, google = `<button class="lnk" data-page="google-privacy">Google's privacy policy</button>`;
  const test = () => (state.yt?.test ? `<p class="yt-bad">This is a test version. Videos go to a stand-in on this computer, not to YouTube.</p>` : "");

  function connectView() {
    body.innerHTML = `<h2 id="yt-h">Connect your YouTube channel</h2>${test()}
      <p>Google opens in your browser, where you pick the account and the channel. VSHUB Clips only asks for the permission to upload videos, and nothing goes up until you press Publish.</p>
      <p>You can disconnect at any time in Settings.</p>
      ${problem ? `<p class="yt-bad" role="alert">${esc(problem)}</p>` : ""}
      ${linking ? `<p role="status"><b>Finish in your browser.</b> This goes on by itself when you're done there.</p>` : ""}
      <div class="row">${linking ? "" : `<button class="btn primary" id="yt-link">${ico("link")}Connect YouTube</button>`}<button class="btn" id="yt-close">Cancel</button></div>
      <p class="yt-small">By connecting you agree to the ${links} and the ${own}. ${google} applies too.</p>`;
    if ($("#yt-link")) $("#yt-link").onclick = async () => {
      linking = true; problem = ""; ytPaint();
      try { await invoke("youtube_connect"); } catch (e) { problem = e === "cancelled" ? "" : String(e); }
      linking = false; await ytRefresh(); if (box.isConnected) ytPaint();
    };
  }

  function formView() {
    const had = ytOf(clip.path);
    body.innerHTML = `<form id="yt-form"><h2 id="yt-h">Publish to YouTube</h2>${test()}
      ${had ? `<p class="yt-bad">This video is already on your channel. Publish it again? That makes a second one.</p>` : ""}
      <label for="yt-title">Title</label><input type="text" id="yt-title" maxlength="100" value="${esc(draft.title)}">
      <label for="yt-desc">Description</label><textarea id="yt-desc" rows="4">${esc(draft.description)}</textarea>
      <h3 id="yt-vl">Who can watch it</h3><div class="ed-seg" role="group" aria-labelledby="yt-vl">${YT_SEE.map(([k, l]) => `<button type="button" data-see="${k}">${l}</button>`).join("")}</div><p id="yt-see-t"></p>
      <label class="switch"><input type="checkbox" id="yt-kids" ${draft.kids ? "checked" : ""}><span>This video is made for kids</span></label>
      <p class="yt-bad" id="yt-no" role="alert" hidden></p>
      <div class="row"><button class="btn primary" id="yt-go">${ico("upload")}${had ? "Publish again" : "Publish"}</button><button type="button" class="btn" id="yt-close">Cancel</button></div>
      <p class="yt-small">Publishing means the video follows the ${links}. Only post what you have the rights to, music too.</p></form>`;
    const title = $("#yt-title"), desc = $("#yt-desc"), no = $("#yt-no"), go = $("#yt-go");
    const wrong = () => (!title.value.trim() ? "Give the video a title." : /[<>]/.test(title.value + desc.value) ? "YouTube doesn't allow < and > in the title or description." : ytBytes(desc.value) > 5000 ? "The description is too long for YouTube." : "");
    const paint = () => {
      Object.assign(draft, { title: title.value, description: desc.value, kids: $("#yt-kids").checked });
      $$("[data-see]", body).forEach((b) => b.setAttribute("aria-pressed", b.dataset.see === draft.visibility));
      $("#yt-see-t").textContent = YT_SEE.find(([k]) => k === draft.visibility)[2];
      const w = wrong(); no.textContent = w || problem; no.hidden = !no.textContent; go.disabled = !!w || !!ytGoing();
      if (ytGoing()) { no.textContent = "Another video is going up. This one can go after it."; no.hidden = false; }
    };
    title.oninput = desc.oninput = $("#yt-kids").onchange = () => { problem = ""; paint(); };
    $$("[data-see]", body).forEach((b) => (b.onclick = () => { draft.visibility = b.dataset.see; paint(); }));
    $("#yt-form").onsubmit = async (e) => {
      e.preventDefault(); if (go.disabled) return;
      go.disabled = true; problem = "";
      state.ytNow = { path: clip.path, clip, name: title.value.trim(), p: 0, waiting: false, video: null, error: null };
      try { await invoke("youtube_publish", { path: clip.path, post: { title: title.value, description: desc.value, visibility: draft.visibility, made_for_kids: draft.kids } }); }
      catch (err) { state.ytNow = null; problem = String(err); }
      ytChip(); paintVideos(); if (box.isConnected) ytPaint();
    };
    paint();
  }

  function goingView(n) {
    if (shown !== "going") {
      body.innerHTML = `<h2 id="yt-h">Publishing to YouTube</h2>${test()}<p id="yt-name">${esc(n.name)}</p>
        <progress id="yt-bar" max="1" aria-labelledby="yt-h"></progress><p id="yt-how" role="status"></p>
        <div class="row"><button class="btn" id="yt-close">Close</button><button class="btn" id="yt-stop">${ico("square", "solid")}Stop</button></div>
        <p class="yt-small">It goes on when you close this. Quitting VSHUB Clips stops it, and then nothing is published.</p>`;
      $("#yt-stop").onclick = () => { n.stopping = true; ytPaint(); invoke("youtube_stop").catch(() => {}); };
    }
    const all = n.p >= 0.999;
    $("#yt-bar").value = n.p;
    $("#yt-how").textContent = n.stopping ? "Stopping…" : n.waiting ? "The connection is gone. Trying again…" : all ? "Sent. Waiting for YouTube…" : `${Math.floor(n.p * 100)}% sent`;
    $("#yt-stop").disabled = !!n.stopping || (all && !n.waiting);
  }

  function doneView(n) {
    const see = n.video.visibility, name = YT_SEE.find(([k]) => k === see)?.[1].toLowerCase(), other = name && see !== draft.visibility;
    body.innerHTML = `<h2 id="yt-h">It's on YouTube</h2>${test()}<p>${esc(n.name)} is up${n.video.channel ? ` on ${esc(n.video.channel)}` : ""}${name ? `, ${name}` : ""}. YouTube may need a few minutes before it plays in full quality.</p>
      ${other ? `<p class="yt-bad">You asked for ${draft.visibility}, but your channel's settings made it ${name}.</p>` : ""}
      <div class="row">${n.video.id ? `<button class="btn primary" id="yt-watch">${ico("external-link")}Watch it on YouTube</button>` : ""}<button class="btn" id="yt-close">Close</button></div>`;
    if ($("#yt-watch")) $("#yt-watch").onclick = () => ytOpen("video", n.video.id);
  }

  ytPaint = () => {
    const n = state.ytNow?.path === clip.path ? state.ytNow : null;
    // Something that went wrong leaves the form as it was, with the reason.
    if (n?.error) { problem = n.error === "cancelled" ? "Stopped. Nothing was published." : n.error; state.ytNow = null; ytChip(); return ytPaint(); }
    const next = n ? (n.video ? "done" : "going") : state.yt?.connected ? "form" : "connect";
    if (n?.video) { doneView(n); state.ytNow = null; ytPaint = () => {}; } else ({ going: goingView, form: formView, connect: connectView })[next](n);
    const fresh = shown !== next; shown = next;
    $("#yt-close").onclick = () => box.close();
    if (fresh && box.open) ($("#yt-title") || $(".btn", body)).focus();
  };
  ytPaint(); box.showModal(); ($("#yt-title") || $(".btn", body)).focus();
}

// From a saved clip. The file is what goes up, so a start or end that was
// changed afterwards has to be made into a video first.
function publishClip(c) {
  if (cutsNow()[c.path]) {
    toast(`You changed where this video starts and ends. Add it to the reel and press Create video, then publish that one.`, 10000);
    return;
  }
  showPublish({ path: c.path, title: c.title, map: c.map });
}

// ------------------------------------------------------------- settings
function ytRow(row, key) {
  if (!state.yt) return "";
  return row(key("YouTube", state.yt.connected ? "Connected. Nothing goes up until you press Publish on a video." : "Not connected. Press Publish on a video to connect your channel."),
    state.yt.connected ? `<button class="btn small ghost" id="yt-access">${ico("external-link")}See it at Google</button><button class="btn small ghost" id="yt-off">${ico("unlink")}Disconnect</button>` : `<button class="btn small ghost" id="yt-priv">Privacy policy</button>`);
}
function wireYtRow() {
  if ($("#yt-access")) $("#yt-access").onclick = () => ytOpen("access");
  if ($("#yt-priv")) $("#yt-priv").onclick = () => ytOpen("privacy");
  if ($("#yt-off")) $("#yt-off").onclick = async (e) => {
    e.target.disabled = true;
    try {
      const told = await invoke("youtube_disconnect"); ytForget(true);
      if (told) toast("YouTube is disconnected."); else { toast(`VSHUB Clips forgot your channel, but Google couldn't be reached. Remove the access there too. <button class="btn small primary" id="yt-there">Open Google</button>`, 20000); $("#yt-there").onclick = () => ytOpen("access"); }
    } catch (err) { toast(esc(err)); }
    await ytRefresh(); if (location.hash.startsWith("#/settings")) renderSettings();
  };
}
