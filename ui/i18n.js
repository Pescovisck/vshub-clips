"use strict";
// Lightweight client-side i18n for VSHUB Clips (English, Spanish, Brazilian Portuguese).
// Global helper is named `tr` (not `t`) so it never shadows local `const t = ...` variables.

window.LOCALES = window.LOCALES || {};

const i18n = (() => {
  const LANG_KEY = "vs.lang";
  const SUPPORTED = ["en", "es", "pt-BR"];

  function readPref() {
    try {
      const v = localStorage.getItem(LANG_KEY) || "";
      return SUPPORTED.includes(v) ? v : "en";
    } catch {
      return "en";
    }
  }

  function resolve(pref) {
    return pref && SUPPORTED.includes(pref) ? pref : "en";
  }

  let pref = readPref();
  let cur = resolve(pref);
  document.documentElement.lang = cur;

  function applyStatic() {
    document.querySelectorAll("[data-i18n]").forEach((el) => {
      el.textContent = tr(el.dataset.i18n);
      if (el.dataset.ico && typeof ico === "function") {
        el.insertAdjacentHTML("afterbegin", ico(el.dataset.ico));
      }
    });
    document.querySelectorAll("[data-i18n-title]").forEach((el) => {
      const val = tr(el.dataset.i18nTitle);
      el.setAttribute("title", val);
      if (el.hasAttribute("aria-label")) el.setAttribute("aria-label", val);
    });
    document.querySelectorAll("[data-i18n-aria]").forEach((el) => {
      el.setAttribute("aria-label", tr(el.dataset.i18nAria));
    });
  }

  function set(nextPref, rerender = true) {
    pref = SUPPORTED.includes(nextPref) ? nextPref : "en";
    try {
      localStorage.setItem(LANG_KEY, pref);
    } catch {}
    cur = resolve(pref);
    document.documentElement.lang = cur;
    applyStatic();
    if (rerender) {
      if (typeof renderPill === "function") renderPill();
      if (typeof route === "function") route();
    }
  }

  return {
    SUPPORTED,
    pref: () => pref,
    locale: () => cur,
    resolve,
    set,
    applyStatic,
  };
})();

function tr(key, vars = null) {
  const dict = window.LOCALES[i18n.locale()];
  let s = (dict && Object.prototype.hasOwnProperty.call(dict, key)) ? dict[key] : key;
  if (vars) {
    for (const [k, v] of Object.entries(vars)) {
      s = s.replaceAll(`{${k}}`, String(v));
    }
  }
  return s;
}

function trPlural(n, one, many) {
  return `${n} ${tr(n === 1 ? one : many)}`;
}
