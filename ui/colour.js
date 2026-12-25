// The app's highlight colour: Versus Hub's, or one the player picks. The
// in-game scoreboard and the colours that mean something (elims, deaths,
// recording) never change.
const OWN_COLOURS = [["#FF5722", "Orange"], ["#E5234B", "Red"], ["#E84AA5", "Pink"], ["#8A4DFF", "Purple"], ["#0E8FD6", "Blue"], ["#12A594", "Teal"], ["#22FF98", "Green"], ["#FFE600", "Yellow"], ["#E8E8E8", "White"]];
const hexRgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
const rgbHex = (c) => "#" + c.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("").toUpperCase();
const mixRgb = (a, b, t) => a.map((v, i) => v + (b[i] - v) * t);
function luminance(c) {
  const [r, g, b] = c.map((v) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
const contrast = (a, b) => { const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
// Lightened just enough to stand out this much from the page's dark panels.
function atLeast(c, ratio) {
  let t = 0;
  while (contrast(mixRgb(c, [255, 255, 255], t), [23, 23, 23]) < ratio && t < 1) t += 0.04;
  return mixRgb(c, [255, 255, 255], Math.min(t, 1));
}
function colourVars(hex) {
  const dark = [13, 13, 13], white = [255, 255, 255];
  const fin = atLeast(hexRgb(hex), 2), light = contrast(fin, white) < 3.6;
  const ink = light ? dark : white;
  return {
    "--fin": rgbHex(fin), "--fin-2": rgbHex(mixRgb(fin, light ? dark : white, 0.16)), "--fin-dark": rgbHex(mixRgb(fin, dark, 0.35)),
    "--focus-top": rgbHex(ink), "--on-fin": rgbHex(ink), "--on-fin-2": rgbHex(light ? white : dark),
    // Outlines, picked things and small text on the dark page.
    "--pick": rgbHex(atLeast(fin, 5)),
    "--card": rgbHex(fin), "--card-ink": rgbHex(ink), "--card-ink-2": rgbHex(light ? white : dark), "--card-line": rgbHex(ink),
    "--stripe": rgbHex(mixRgb(fin, light ? dark : white, 0.4)),
    "--strip": "#262626", "--strip-ink": "#FFFFFF", "--strip-btn": "#0D0D0D",
  };
}
const ownColour = () => { try { const c = localStorage.getItem("vs.colour"); return /^#[0-9A-F]{6}$/i.test(c || "") ? c.toUpperCase() : null; } catch { return null; } };
function applyColour() {
  const root = document.documentElement.style, own = ownColour();
  for (const k of Object.keys(colourVars("#3822FF"))) root.removeProperty(k);
  if (own) for (const [k, v] of Object.entries(colourVars(own))) root.setProperty(k, v);
}
function pickColour(hex) {
  try { if (hex) localStorage.setItem("vs.colour", hex); else localStorage.removeItem("vs.colour"); } catch {}
  applyColour();
}
applyColour();

const colourRow = () => `<div class="colours" id="f-colour" role="radiogroup" aria-label="Highlight color">
  <button type="button" role="radio" data-c="" class="co-hub" title="Versus Hub" aria-label="Versus Hub"></button>
  ${OWN_COLOURS.map(([c, n]) => `<button type="button" role="radio" data-c="${c}" style="background:${c}" title="${n}" aria-label="${n}"></button>`).join("")}
  <input type="color" id="f-colour-own" title="Any other color" aria-label="Any other color"></div>`;
function wireColours() {
  const own = $("#f-colour-own");
  const show = () => {
    const on = ownColour(), known = !on || OWN_COLOURS.some(([c]) => c === on);
    $$("#f-colour button").forEach((b) => b.setAttribute("aria-checked", String(b.dataset.c === (on || ""))));
    own.value = (on || "#3822FF").toLowerCase(); own.classList.toggle("on", !known);
  };
  $$("#f-colour button").forEach((b) => (b.onclick = () => { pickColour(b.dataset.c || null); show(); }));
  own.oninput = () => { pickColour(own.value.toUpperCase()); show(); };
  own.onchange = (e) => e.stopPropagation(); // not one of the recorder's settings
  show();
}
