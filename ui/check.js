"use strict";
// The recording check: records a few seconds the way a match is, plays them
// back, and says what works and what to do about the rest. It's the last step
// of the first setup, and in Settings after that. app/src/check.rs does the
// recording and grades each part with a code; the words for the codes are here.

const CHECK_PARTS = [["picture", "Picture", "video"], ["sound", "Game sound", "volume-2"], ["mic", "Microphone", "mic"], ["reading", "Reading the screen", "file-text"]];
// Each code: what was found, then what to do about it, then a page of Windows' Settings that helps.
const CHECK_WORDS = {
  picture: {
    ok: () => ["Recorded and plays back."],
    folder: () => ["The recordings folder can't be written to.", "Pick another folder under Storage in Settings."],
    minimized: () => ["THE FINALS stayed minimized.", "Set the game's window mode to Borderless, so it stays on screen when you switch to another window. Then check again."],
    no_picture: () => ["The window gave no picture.", "Set the game's window mode to Borderless and check again. If it stays like this, restart your PC."],
    black: () => ["The recording is black.", "Set the game's window mode to Borderless and check again."],
    unplayable: () => ["The recording doesn't play back.", "Update your graphics driver, then check again."],
    encoder: () => ["The video couldn't be written.", "Update your graphics driver and make sure the drive isn't full. A lower recording quality can help too."],
  },
  sound: {
    ok: () => ["Recorded."],
    off: () => ["Off in Settings, so your videos have no sound."],
    untested: () => ["Not checked, because there was no recording."],
    missing: () => ["The recording has no sound.", "Pick the speakers or headset you listen on as Windows' output device, then check again.", "sound"],
    silent: (game) => ["Nothing was playing.", `The app records what plays on Windows' output device. ${game ? "Turn the game's sound up" : "Turn your sound up"}, make sure that device is the one you listen on, and check again.`, "sound"],
  },
  mic: {
    ok: () => ["It heard you."],
    off: () => ["Off. Turn it on under Audio in Settings if you want your voice in your videos."],
    untested: () => ["Not checked, because there was no recording."],
    not_opened: () => ["Windows didn't let the app use a microphone.", "Plug it in, and let desktop apps use your microphone in Windows' privacy settings.", "microphone"],
    muted: () => ["It's on, but no sound came from it.", "Check that it isn't muted, on the microphone itself or in Windows, then check again.", "sound"],
    quiet: () => ["It's on, but it hardly heard anything.", "Say something while it records. If you did, pick another microphone or turn its volume up under Audio in Settings."],
  },
  reading: {
    menu: () => ["Read the game's menu. Your matches, elims and scores are found this way."],
    app: () => ["Windows can read text on this PC."],
    untested: () => ["Not checked, because there was no recording."],
    no_language: () => ["Windows can't read text yet.", "Add English (United States) to Windows' languages, then restart the app.", "language"],
    not_english: () => ["Windows reads text on this PC, but not in English.", "Matches are read in English. Add English (United States) to Windows' languages, then restart the app.", "language"],
    nothing: () => ["No text was found.", "Go to the game's main menu and check again."],
    not_menu: () => ["It reads text, but this isn't a menu it knows.", "The game has to be in English. Go to its main menu and check again."],
  },
};

// The rows for a report, and the headline: the worst of them decides.
function checkSummary(report, game) {
  const rows = CHECK_PARTS.map(([key, name, icon]) => {
    const { grade, code, detail } = report[key];
    const [text, fix, page] = (CHECK_WORDS[key][code] || (() => ["Something went wrong."]))(game);
    return { key, name, icon, grade, text, fix, page, detail };
  });
  const bad = rows.some((r) => r.grade === "bad"), look = rows.some((r) => r.grade === "look");
  const title = bad ? "Something needs fixing" : look ? "It records, with something to look at" : game ? "Recording works" : "Recording works on this PC";
  return { rows, title, bad };
}

function showCheck({ setup = false } = {}) {
  if ($(".check-dlg")) return;
  const el = document.createElement("div"), from = document.activeElement;
  el.className = "setup-back";
  el.innerHTML = `<div class="setup check-dlg" role="dialog" aria-modal="true" aria-labelledby="ck-title" tabindex="-1"><h1 id="ck-title"></h1><div id="ck-body"></div><div class="row setup-actions" id="ck-actions"></div></div>`;
  document.body.appendChild(el);
  let open = true, timer = null, tune = null, step = "";
  const title = $("#ck-title"), body = $("#ck-body"), actions = $("#ck-actions");
  const quiet = () => { clearTimeout(timer); tune?.close().catch(() => {}); tune = null; };
  const close = () => {
    if (!open) return;
    open = false; quiet();
    invoke("check_stop").catch(() => {});
    el.classList.add("out");
    setTimeout(() => el.remove(), 180);
    from?.isConnected && from.focus();
  };
  const button = (id, label, cls, on) => { const b = document.createElement("button"); b.className = `btn ${cls}`; b.id = id; b.innerHTML = label; b.onclick = on; return b; };
  const act = (...list) => { actions.replaceChildren(list[0], Object.assign(document.createElement("span"), { className: "spacer" }), ...list.slice(1)); };

  // Before it starts: what it will record, which follows the game opening and closing.
  const intro = () => {
    step = "intro";
    title.textContent = "Check your recording";
    body.innerHTML = `<p class="ck-lead">The app records 6 seconds, plays them back and tells you if anything needs fixing. The recording is deleted when you close this.</p><p class="ck-on" id="ck-on" aria-live="polite"></p>`;
    act(button("ck-skip", setup ? "Skip" : "Close", "ghost", close), button("ck-go", `${ico("video")}Start the check`, "primary", start));
    follow(true);
    setTimeout(() => $("#ck-go")?.focus(), 50);
  };
  const follow = (first) => {
    if (!open || step !== "intro") return;
    const s = state.status, game = !!s?.game_running, live = !!s?.live, mic = state.settings?.record_audio !== false && state.settings?.record_mic;
    const say = mic ? " Say something while it records, to try your microphone." : "";
    const text = live ? "You're in a match. The check can start when it's over."
      : game ? `<b>THE FINALS is open.</b> Go to its main menu, then come back here and start.${say}`
      : `<b>THE FINALS isn't open.</b> You can still check picture, sound and text with this window. To check the game too, open it first.${say}`;
    const on = $("#ck-on");
    if (first || on.dataset.text !== text) { on.dataset.text = text; on.innerHTML = `${ico(game ? "gamepad-2" : "app-window")}<span>${text}</span>`; }
    $("#ck-go").disabled = live;
    timer = setTimeout(follow, 500);
  };

  // With the game closed there may be nothing to hear, so the app plays a few soft notes.
  const play = () => {
    try {
      tune = new AudioContext();
      [0, 1, 2, 3, 4, 5, 6, 7].forEach((i) => {
        const o = tune.createOscillator(), g = tune.createGain(), t = tune.currentTime + 0.3 + i * 0.8;
        o.frequency.value = [262, 330, 392, 523][i % 4];
        g.gain.setValueAtTime(0, t); g.gain.linearRampToValueAtTime(0.12, t + 0.04); g.gain.exponentialRampToValueAtTime(0.001, t + 0.7);
        o.connect(g).connect(tune.destination); o.start(t); o.stop(t + 0.75);
      });
    } catch { tune = null; }
  };

  const start = async () => {
    quiet(); step = "run";
    const mic = state.settings?.record_audio !== false && state.settings?.record_mic;
    title.textContent = "Recording…";
    // The moving bar also gives the recorder new pictures of this window to record.
    body.innerHTML = `<div class="ck-run"><p class="ck-lead" id="ck-now" aria-live="polite">Starting…</p><div class="ck-bar"><i></i></div>
      <div class="ck-meters">${CHECK_PARTS.filter(([k]) => k === "sound" || (k === "mic" && mic)).map(([k, n, i]) => `<div class="ck-meter">${ico(i)}<span>${n}</span><b><i id="ck-m-${k}"></i></b></div>`).join("")}</div></div>`;
    act(button("ck-stop", "Cancel", "ghost", close));
    el.firstElementChild.focus();
    try { await invoke("check_start"); } catch (e) { if (open) { intro(); toast(esc(e)); } return; }
    if (open) poll(mic, false);
  };
  const poll = async (mic, heard) => {
    const p = await invoke("check_progress").catch(() => null);
    if (!open || step !== "run") return;
    if (p) {
      if (!p.game && !heard && p.step === "recording") { play(); heard = true; }
      const now = { waiting: "THE FINALS is minimized. Go back to it, and the check starts by itself.", recording: `Recording ${p.game ? "THE FINALS" : "this window"} for 6 seconds.${mic ? " Say something." : ""}`, looking: "Looking at the recording…" }[p.step];
      if (now && $("#ck-now").textContent !== now) $("#ck-now").textContent = now;
      title.textContent = p.step === "waiting" ? "Waiting for the game" : p.step === "looking" ? "Almost done" : "Recording…";
      for (const k of ["sound", "mic"]) { const m = $(`#ck-m-${k}`); if (m) m.style.transform = `scaleX(${p.step === "recording" ? p[k] : 0})`; }
      if (p.step === "done" && p.report) return done(p);
    }
    timer = setTimeout(() => poll(mic, heard), 100);
  };

  const done = ({ report, game }) => {
    quiet(); step = "done";
    const sum = checkSummary(report, game), mark = { good: "check", look: "triangle-alert", bad: "x", off: "minus" };
    title.textContent = sum.title;
    body.innerHTML = `${report.path ? `<video class="ck-video" src="${esc(fileSrc(report.path))}" controls playsinline aria-label="The test recording"></video>` : ""}
      <ul class="ck-list">${sum.rows.map((r) => `<li class="${r.grade}"><span class="ck-mark">${ico(mark[r.grade])}</span><div><b>${r.name}</b><p>${r.text}</p>${r.fix ? `<p class="fix">${r.fix}</p>` : ""}${r.detail && r.grade === "bad" ? `<p class="why">${esc(r.detail)}</p>` : ""}</div>${r.page ? `<button class="btn small" data-page="${r.page}">${ico("external-link")}Windows settings</button>` : ""}</li>`).join("")}</ul>
      ${game || sum.bad ? "" : `<p class="ck-next">${ico("gamepad-2")}<span>This used the app's own window. Once THE FINALS is open, check the game too, with Check recording in Settings.</span></p>`}`;
    $$("[data-page]", body).forEach((b) => (b.onclick = () => invoke("open_windows_settings", { page: b.dataset.page }).catch((e) => toast(esc(e)))));
    act(button("ck-again", `${ico("refresh-cw")}Check again`, "ghost", start), button("ck-done", `${ico("check")}Done`, "primary", close));
    $("#ck-done").focus();
  };

  el.addEventListener("keydown", (e) => {
    if (e.key === "Escape") { e.stopPropagation(); close(); }
    // Tab stays inside.
    if (e.key === "Tab") {
      const all = $$("button:not(:disabled), video", el), first = all[0], last = all[all.length - 1];
      if (e.shiftKey && (document.activeElement === first || document.activeElement === el.firstElementChild)) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
    }
  });
  intro();
}
