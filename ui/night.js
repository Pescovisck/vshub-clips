"use strict";
// The reel of the night: when THE FINALS closes, one vertical video of the best
// moments of the matches since the last one. A setting, off until it's turned
// on. Nothing is made while the game is open, and nothing is ever published.

// From this score on a moment is a good one: two elims in a row, a win, a wipe.
const NIGHT_GOOD = 40, NIGHT_LEAST = 3;
const NIGHT_NAME = "Reel of the night";
// The game has to stay closed this long, for one that crashed or restarts.
const NIGHT_CALM = 30e3;
// How long to wait for the app to finish going over the last matches.
const NIGHT_WAIT = 5 * 60e3;
// A night from longer ago is over: nobody is waiting for its reel.
const NIGHT_FRESH = 24 * 3600e3;
// Matches up to this start time have had theirs.
const NIGHT_KEY = "vs.night";
const nightDone = () => { try { return Number(localStorage.getItem(NIGHT_KEY)) || 0; } catch { return 0; } };
const nightMark = (ms) => { try { localStorage.setItem(NIGHT_KEY, String(Math.max(ms, nightDone()))); } catch {} };
// `due`: the game closed (or the app started) and nobody has looked yet.
const night = { due: true, closed: 0 };

// Turned on: with the game open, tonight counts; otherwise from the next match.
function nightOn() { if (!state.status?.game_running) nightMark(Date.now()); }

// Called with every status, about once a second.
function nightTick() {
  const s = state.status; if (!s || !state.records) return;
  if (s.game_running) {
    night.due = true; night.closed = 0;
    // Someone is playing again: it's made when they're done.
    if (state.exporting?.night) { state.exporting.later = true; invoke("cancel_export").catch(() => {}); }
    return;
  }
  night.closed ||= Date.now();
  const t = Date.now() - night.closed;
  if (!night.due || !state.settings?.reel_of_night || t < NIGHT_CALM || (s.tidying && t < NIGHT_WAIT) || state.exporting || state.updateP != null) return;
  night.due = false;
  makeNight().catch((e) => nightFailed(e));
}

// The matches of the last play session that had no reel yet, and what's best
// in them. Null without enough good moments: more matches may bring them.
function nightPick(list, after) {
  const g = playSessions(list.filter((s) => !s.video && s.ended_ms != null && s.started_ms > after))[0];
  if (!g || Date.now() - g[0].ended_ms > NIGHT_FRESH) return null;
  const fresh = typeof usedIn === "function"
    ? g.map((s) => ({ ...s, moments: (s.moments || []).filter((m) => !usedIn(`${s.id}@${m.from_ms}`).length) }))
    : g;
  const best = bestOf(fresh, NIGHT_GOOD);
  return best.length < NIGHT_LEAST ? null : { from: g[g.length - 1].started_ms, to: g[0].started_ms, items: best.map(momentItem) };
}
// The layout the player's reels use if it's a vertical one, else one that is.
function nightLayout() {
  const tall = (x) => { if (!x) return false; const [w, h] = edSize(x.look); return w / h < 0.7; };
  return [layoutOf(getReel().layout), layoutOf("ready-tall"), ...edStore.layouts].find(tall) || readyLayout("tall");
}
// How big the footage is, from the first video that can be read.
async function footageSize(items) {
  for (const i of items) {
    const v = document.createElement("video"); v.muted = true; v.preload = "metadata";
    const size = await new Promise((ok) => { v.onloadedmetadata = () => ok(v.videoWidth ? [v.videoWidth, v.videoHeight] : null); v.onerror = () => ok(null); setTimeout(() => ok(null), 5000); v.src = fileSrc(i.still); });
    v.removeAttribute("src"); v.load();
    if (size) return size;
  }
  return null;
}
async function makeNight() {
  await edOpened; await loadSessions();
  const pick = nightPick(state.sessions, nightDone()); if (!pick) return;
  // Its own reel: the one the player is putting together stays as it is.
  const mine = getReel(), layout = nightLayout(), size = await footageSize(pick.items);
  let music = normMusic(mine.music);
  if (music) {
    const songs = await invoke("list_music").catch(() => []);
    const keptSongs = music.songs.filter((entry) => songs.some((s) => s.path === entry.path));
    music = keptSongs.length ? { ...music, songs: keptSongs } : null;
  }
  const r = { title: NIGHT_NAME, layout: layout.id, effects: reelEffects(mine), music, items: pick.items };
  // Someone started playing, or saves a video of their own: later.
  if (state.exporting || state.status?.game_running) { night.due = true; return; }
  const span = { from: pick.from, to: pick.to };
  state.exporting = { id: "reel", clip: true, reel: true, night: span, p: 0, about: { ...videoAbout(r), night: span } };
  reelSaving(); paintTonight();
  toast("Making your reel of the night from your best moments.");
  await sendReel(r, layout.look, NIGHT_NAME, size || [1920, 1080]);
}
// It didn't work out: say so once, and not again for the same matches.
function nightFailed(e) {
  const x = state.exporting; if (x?.night) { nightMark(x.night.to); state.exporting = null; }
  reelSaving(); paintTonight();
  toast(`Couldn't make the reel of the night: ${esc(e?.message || e)}`, 10000);
}
// The video is done, or was stopped. True when there's nothing more to say.
function nightEnd(ev, made) {
  if (!ev.path && made.later) { night.due = true; paintTonight(); return true; }
  nightMark(made.night.to); paintTonight();
  if (ev.path) toast(`Your reel of the night is ready. <a class="btn small primary" href="${videoLink(ev.path)}">${ico("play")}Watch it</a>`, 30000);
  else if (ev.error !== "cancelled") nightFailed(ev.error);
  else return false;
  return true;
}
const videoLink = (path) => `#/videos/${esc(encodeURIComponent(clipName(path)))}`;
// The newest one made from these matches, by its file's name.
function nightOf(g) {
  const first = g[g.length - 1].started_ms, last = g[0].started_ms;
  return Object.entries(videoNotes()).filter(([, v]) => v.night && v.night.to >= first && v.night.from <= last).map(([name]) => name).pop() || null;
}
