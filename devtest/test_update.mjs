// Puts the player's data into the running app, or checks that it's still there,
// through WebView2's debugging port. Used by test_update.ps1.
// usage: node test_update.mjs put|check
import { chromium } from "playwright-core";

const what = process.argv[2];
let browser;
for (let i = 0; !browser; i++) {
  try { browser = await chromium.connectOverCDP("http://127.0.0.1:9222"); } catch (e) { if (i > 30) throw e; await new Promise((ok) => setTimeout(ok, 1000)); }
}
// The port can answer before the app's page is there.
let page;
for (let i = 0; !page; i++) {
  page = browser.contexts().flatMap((c) => c.pages())[0];
  if (!page) { if (i > 60) throw new Error("the app never opened its page"); await new Promise((ok) => setTimeout(ok, 1000)); }
}
await page.waitForFunction(() => (typeof newLook === "function" || typeof renderLayouts === "function") && document.querySelector("#app")?.childElementCount, null, { timeout: 60000 });

const said = await page.evaluate(async (what) => {
  const src = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
  const image = { id: "img1", name: "Channel", src, w: 1, h: 1 }, pages = typeof renderLayouts === "function", layers = pages || typeof edKeep === "function";
  const reel = { title: "Kept reel", shape: "tall", items: [{ key: "a@1", id: "a", from: 1000, to: 9000, name: "Kept", why: "", still: "x", stillMs: 0 }] };
  if (what === "put") {
    localStorage.setItem("vs.colour", "#FF5722");
    localStorage.setItem("vs.reel", JSON.stringify(reel));
    if (!layers) localStorage.setItem("vs.editor", JSON.stringify({ banner: true, bannerText: "Kestrel Cup", images: [image] }));
    else {
      await edOpened;
      const look = { ...(pages ? freshLook() : newLook("")), banner: true, bannerText: "Kestrel Cup", images: [image], name: "My channel" };
      if (pages) {
        localStorage.setItem("vs.reel", JSON.stringify({ ...reel, layout: "My channel" }));
        edStore.layouts.unshift({ id: "My channel", name: "My channel", look });
        if (!(await keepLayouts())) throw new Error("the layout wasn't stored");
      } else if (!(await edKeep("layouts", [{ name: "My channel", look }])) || !(await edKeep("first", "My channel"))) throw new Error("the layout wasn't stored");
      localStorage.setItem("test.layout", "1");
    }
    return ["stored"];
  }
  await edOpened;
  const bad = [], want = (name, ok) => { if (!ok) bad.push(name); };
  want("highlight color", localStorage.getItem("vs.colour") === "#FF5722");
  want("reel", JSON.parse(localStorage.getItem("vs.reel") || "{}").title === "Kept reel");
  // Since 0.3 layouts are on their own page. What 0.1 had made in the editor
  // without a name comes along as one.
  const layout = layoutOf(localStorage.getItem("test.layout") ? "My channel" : "last"), look = layout?.look;
  want("saved layout, and that the reel uses it", layout && reelLayout() === layout);
  want("banner in the layout", look?.banner && look.bannerText === "Kestrel Cup");
  want("image in the layout", look?.images[0]?.src === src);
  want("ready-made layouts", ED_READY.every((s) => layoutOf("ready-" + s)?.look.shape === s));
  return bad.length ? ["LOST: " + bad.join(", ")] : ["everything is there", await window.__TAURI__.core.invoke("app_version")];
}, what);
console.log(said.join(" "));
process.exit(said[0].startsWith("LOST") ? 1 : 0);
