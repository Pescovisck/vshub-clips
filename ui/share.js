"use strict";
// Copying a clip for a chat: one button in a video's box makes a small copy and
// puts it on the clipboard. The app's side is share.rs, which knows how big a
// file Discord takes and how sharp a clip of some length can be.

// The button and the line under it, for the video that's open.
const COPY_BOX = `<span class="cn-yt" id="cn-copy"><button class="btn" id="cn-copy-go" title="Makes a copy small enough for Discord and puts it on the clipboard. Your video stays as it is.">${ico("copy")}<span></span></button><button class="btn" id="cn-copy-stop" title="Stop" aria-label="Stop making the copy">${ico("square", "solid")}</button></span>`;
const COPY_SAID = `<p id="cn-said" role="status" hidden></p>`;
const copyGoing = (key) => !!state.exporting?.copy && state.exporting.id === key;
let copyOpen = null; // the key of the video whose box is open
function copyPaint() {
  const go = $("#cn-copy-go"); if (!go || !copyOpen) return;
  const on = copyGoing(copyOpen), stop = $("#cn-copy-stop"), had = document.activeElement === stop;
  $("span", go).textContent = on ? `Making a small copy ${Math.round(state.exporting.p * 100)}%` : "Copy for Discord";
  go.disabled = !!state.exporting; stop.hidden = !on;
  if (had && !on) go.focus();
}
// What happened, under the buttons, or as a toast if that video isn't open anymore.
function copySay(key, html, path) {
  const line = copyOpen === key ? $("#cn-said") : null, show = path ? ` <button class="btn small" id="copy-show">${ico("folder-open")}Show in folder</button>` : "";
  if (line) { line.innerHTML = html + show; line.hidden = !html; } else if (html) toast(html + show, 12000);
  if (path) $("#copy-show").onclick = () => invoke("reveal_file", { path }).catch((e) => toast(esc(e)));
}
function wireCopy(c, item) {
  copyOpen = item.key;
  $("#cn-copy-stop").onclick = () => invoke("cancel_export").catch(() => {});
  $("#cn-copy-go").onclick = async () => {
    if (state.exporting) return;
    state.exporting = { id: item.key, copy: true, p: 0 }; copySay(item.key, ""); savingPaint();
    if (copyGoing(item.key)) $("#cn-copy-stop").focus();
    try { await invoke("copy_clip", { key: item.key, id: item.id || null, path: item.path || null, fromMs: Math.round(item.from), toMs: Math.round(item.to), title: c.title, map: c.map ? mapLook(c.map).title : null }); }
    catch (e) { state.exporting = null; savingPaint(); copySay(item.key, `Couldn't copy it: ${esc(e)}`); }
  };
  copyPaint();
}
function copyBoot() {
  listen("copy", (e) => {
    const { key, progress, done, error } = e.payload;
    state.exporting = done || error ? null : { id: key, copy: true, p: progress };
    savingPaint();
    if (done) {
      const rough = done.rough ? " It's a long clip for that size, so it looks rough. A shorter one would be sharper." : "";
      if (done.pasteable) copySay(key, `<b>Copied.</b> Press Ctrl+V in Discord to send it (${gb(done.bytes)}).${rough}`);
      else copySay(key, `The small copy is ready, but another program is using the clipboard. Drag the file into Discord instead.${rough}`, done.path);
    } else if (error === "cancelled") copySay(key, "Stopped. Nothing was copied.");
    else if (error) copySay(key, `Couldn't copy it: ${esc(error)}.`);
  });
}
