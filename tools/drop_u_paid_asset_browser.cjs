"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");

const SITE = "http://127.0.0.1:3098";
const f = JSON.parse(fs.readFileSync(0, "utf8"));
assert.equal(process.env.GITHUB_ACTIONS, "true");
for (const value of [f.chapter, f.version]) assert.match(value, /^[1-9]\d*$/);
if (f.purchase !== null) assert.match(f.purchase, /^[1-9]\d*$/);
assert.match(f.token, /^[A-Za-z0-9_-]{43}$/);
assert.match(f.asset, /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/);
const base = "/api/v1/reader/chapters/" + f.chapter;
const textPath = base + "/delivery-grants";
const imagePath = base + "/assets/" + f.asset + "/delivery-grants";
const layer = f.purchase === null;
const provenance = layer ? { source: "layer" } : { purchase_id: f.purchase };

async function open(browser, viewport) {
  const context = await browser.newContext({ viewport });
  try {
    await context.addCookies([{
      url: SITE, name: "tor-dev-session", value: f.token, httpOnly: true, sameSite: "Strict"
    }]);
    const page = await context.newPage();
    if (f.scale_assets) {
      await require("./client_perf_real_paid_media.cjs").verifyScale(page, f, viewport);
      return;
    }
    let external = 0, textPosts = 0, imagePosts = 0, bad = false, verified = 0, denied = 0;
    page.on("request", r => {
      const u = new URL(r.url()), h = r.headers();
      if (u.origin !== SITE) external++;
      if (layer && u.pathname.startsWith("/api/v1/me/progress/purchased")) bad = true;
      if (u.pathname === textPath) {
        textPosts++;
        if (r.method() !== "POST" || h.accept !== "text/plain" ||
            h["x-tor-paid-assets"] !== "same-origin-v1") bad = true;
      }
      if (u.pathname === imagePath) {
        imagePosts++;
        if (r.method() !== "POST" || h.accept !== "image/png, image/jpeg, image/webp" ||
            h["x-tor-paid-version-id"] !== f.version ||
            JSON.stringify(r.postDataJSON()) !== JSON.stringify(provenance)) bad = true;
      }
    });
    page.on("response", r => {
      const u = new URL(r.url()), h = r.headers();
      if (u.pathname === textPath && (r.status() !== 200 ||
          h["x-tor-paid-assets"] !== "same-origin-v1" ||
          h["x-tor-paid-version-id"] !== f.version)) bad = true;
      if (u.pathname !== imagePath) return;
      if (f.failure) {
        if (r.status() === 503) denied++; else bad = true;
      } else if (r.status() === 200 && h["content-type"] === "image/png" &&
          h["cache-control"] === "private, no-store" &&
          h["cross-origin-resource-policy"] === "same-origin" &&
          h["x-tor-paid-object-id"] === f.asset &&
          h["x-tor-paid-version-id"] === f.version &&
          /^[0-9a-f]{64}$/.test(h["x-tor-paid-asset-sha256"] || "")) {
        verified++;
      } else bad = true;
    });
    const target = layer ? "/read/layer/" + f.chapter :
      "/read/paid/" + f.chapter + "?purchase_id=" + f.purchase;
    const shell = await page.goto(SITE + target);
    assert.equal(shell.status(), 200);
    assert(!(await shell.text()).includes("Paid image witness"));
    const article = layer ? "[data-layer-content]" : "[data-paid-content]";
    const frame = page.locator(article + " .reader-content__image-frame");
    await frame.waitFor({ timeout: 30000 });
    assert.equal(await frame.count(), 1);
    await frame.scrollIntoViewIfNeeded();
    await page.waitForFunction(({ article, failure }) => {
      const el = document.querySelector(article + " .reader-content__image-frame");
      if (!el) return false;
      if (failure) return el.classList.contains("is-error");
      const image = el.querySelector("img");
      return el.classList.contains("is-loaded") && image?.naturalWidth === 1 &&
        image?.naturalHeight === 1 && image.src.startsWith("blob:");
    }, { article, failure: f.failure }, { timeout: 30000 });
    assert.equal(await frame.locator("img").count(), f.failure ? 0 : 1);
    assert.match(await page.locator(article).innerText(), /Paid image witness/);
    assert.match(await page.locator(article).innerText(), /evil\.invalid/);
    assert.equal(await page.locator(article + " script, " + article + " iframe").count(), 0);
    assert.equal(await page.evaluate(() => globalThis.__paidImageXss), undefined);
    if (layer) assert.equal(await page.locator(article + " .reader-save-button").count(), 0);
    assert.equal(external, 0);
    assert.equal(textPosts, 1);
    assert.equal(imagePosts, 1);
    assert.equal(verified, f.failure ? 0 : 1);
    assert.equal(denied, f.failure ? 1 : 0);
    assert.equal(bad, false);
  } finally { await context.close(); }
}

async function run() {
  const browser = await chromium.launch({ headless: true });
  try {
    await open(browser, { width: 1440, height: 900 });
    if (!f.failure) await open(browser, { width: 390, height: 844 });
    console.log(f.scale_assets ? "CLIENT_PERF_REAL_PAID_MEDIA_OK" :
      f.failure ? "DROP_U_PAID_RASTER_BROWSER_DENIED" : "DROP_U_PAID_RASTER_BROWSER_FULL");
  } finally { await browser.close(); }
}
run().catch(() => { console.error("DROP-U paid raster browser failed"); process.exitCode = 1; });
