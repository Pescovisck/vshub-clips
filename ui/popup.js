"use strict";
// Lightweight non-activating post-match rating popup (EAC-safe corner card).

const tauriApi = window.__TAURI__ || {};
const invoke = tauriApi.core?.invoke || (() => Promise.reject(new Error("Tauri API unavailable")));
const listen = tauriApi.event?.listen || (() => Promise.resolve(() => {}));

const FEEL_SCALE = [
  [1, "Rough"],
  [2, "Tough"],
  [3, "Okay"],
  [4, "Good"],
  [5, "Great"],
];

const FEEL_TAGS = [
  ["great_fights", "Great fights"],
  ["unbalanced_lobby", "Unbalanced lobby"],
  ["frustrating_weapon", "Frustrating weapon"],
  ["leaver", "Leaver"],
];

// Explicit state machine: "idle" | "awaiting_rating" | "rated"
const popup = {
  phase: "idle",
  generation: null,
  data: null,
  feeling: null,
  tags: new Set(),
  hovered: false,
  closeTimer: null,
};

function clearCloseTimer() {
  if (popup.closeTimer != null) {
    clearTimeout(popup.closeTimer);
    popup.closeTimer = null;
  }
}

function dismissPopup(generation = null) {
  clearCloseTimer();
  invoke("close_feel_popup", { generation }).catch(() => {});
}

function fitHeight() {
  requestAnimationFrame(() => {
    const card = document.getElementById("card");
    if (!card) return;
    card.style.minHeight = "0";
    const h = Math.max(120, Math.min(280, Math.ceil(card.getBoundingClientRect().height) + 4));
    card.style.minHeight = "";
    invoke("resize_feel_popup", { height: h }).catch(() => {});
  });
}

function scheduleClose(ms) {
  clearCloseTimer();
  if (popup.hovered || popup.phase === "idle") return;
  const expectedGen = popup.generation;
  popup.closeTimer = setTimeout(() => {
    popup.closeTimer = null;
    if (popup.generation === expectedGen) dismissPopup(expectedGen);
  }, ms);
}

function renderPopup(data) {
  if (!data) return;
  clearCloseTimer();
  popup.phase = "awaiting_rating";
  popup.generation = data.generation ?? null;
  popup.data = data;
  popup.feeling = null;
  popup.tags.clear();

  document.getElementById("pp-title").textContent = tr("How did this match feel?");
  const parts = [];
  if (data.map) parts.push(data.map);
  if (data.mode) parts.push(tr(data.mode));
  if (data.result === "victory") parts.push(tr("Won"));
  else if (data.result === "out" || data.result === "defeat") parts.push(tr("Knocked out"));
  parts.push(`${data.elims}/${data.deaths}`);
  document.getElementById("pp-sub").textContent = parts.join(" · ");

  const row = document.getElementById("pp-feel");
  row.innerHTML = FEEL_SCALE.map(([n, lbl]) => `<button class="fb" data-n="${n}"><b>${n}</b><span>${tr(lbl)}</span></button>`).join("");
  row.querySelectorAll(".fb").forEach((b) => {
    b.onclick = async () => {
      if (popup.generation !== (data.generation ?? null)) return;
      const n = Number(b.dataset.n);
      popup.phase = "rated";
      popup.feeling = n;
      row.querySelectorAll(".fb").forEach((x) => x.classList.toggle("on", Number(x.dataset.n) === n));
      if (!data.preview) {
        await invoke("set_session_feeling", { id: data.id, feeling: n, tags: [...popup.tags], source: "popup" }).catch(() => {});
      }
      if (popup.generation !== (data.generation ?? null)) return;
      const saved = document.getElementById("pp-saved");
      saved.hidden = false;
      saved.textContent = data.preview ? tr("Preview saved") : tr("Saved — optional reason:");
      document.getElementById("pp-tags").hidden = false;
      fitHeight();
      scheduleClose(6000);
    };
  });

  const tagsEl = document.getElementById("pp-tags");
  tagsEl.hidden = true;
  tagsEl.innerHTML = FEEL_TAGS.map(([k, lbl]) => `<button class="tg" data-tag="${k}">${tr(lbl)}</button>`).join("");
  tagsEl.querySelectorAll(".tg").forEach((b) => {
    b.onclick = async () => {
      if (popup.phase !== "rated" || popup.generation !== (data.generation ?? null)) return;
      const k = b.dataset.tag;
      if (popup.tags.has(k)) popup.tags.delete(k);
      else popup.tags.add(k);
      b.classList.toggle("on", popup.tags.has(k));
      if (!data.preview && popup.feeling != null) {
        await invoke("set_session_feeling", { id: data.id, feeling: popup.feeling, tags: [...popup.tags], source: "popup" }).catch(() => {});
      }
      scheduleClose(2500);
    };
  });

  document.getElementById("pp-saved").hidden = true;
  fitHeight();
  scheduleClose(20000);
}

(async function init() {
  document.getElementById("pp-close").onclick = () => dismissPopup(null);
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") dismissPopup(null);
  });
  const card = document.getElementById("card");
  card.onmouseenter = () => { popup.hovered = true; clearCloseTimer(); };
  card.onmouseleave = () => { popup.hovered = false; scheduleClose(popup.phase === "rated" ? 4000 : 10000); };
  try {
    const s = await invoke("get_settings");
    if (typeof i18n !== "undefined") i18n.set(s?.language || "en");
  } catch {}
  document.getElementById("pp-title").textContent = tr("How did this match feel?");
  try {
    await listen("feel-popup-data", (e) => renderPopup(e.payload));
  } catch {}
  const initial = await invoke("get_feel_popup_data").catch(() => null);
  if (initial && (popup.generation == null || (initial.generation ?? 0) >= popup.generation)) {
    renderPopup(initial);
  }
  document.fonts?.ready.then(() => fitHeight());
})();
