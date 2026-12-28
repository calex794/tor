// Real opt-in current image reader, not a synthetic HTML or image stub.
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");
const SITE = "http://127.0.0.1:3098";
const f = JSON.parse(fs.readFileSync(0, "utf8"));
assert.equal(process.env.GITHUB_ACTIONS, "true");
assert.match(f.chapter, /^[1-9]\d*$/);
assert.match(f.version, /^[1-9]\d*$/);
assert.match(f.asset, /^[0-9a-f-]{36}$/);
assert.match(f.token, /^[A-Za-z0-9_-]{43}$/);
assert(["open", "restricted", "saved"].includes(f.mode));
const saved = f.mode === "saved";
const restricted = f.mode === "restricted";
const pagePath = (saved ? "/me/library/saved/" : "/reader/") + f.chapter;
const imagePath = "/api/v1/chapters/" + f.chapter + "/free-assets/" + f.asset;
const imageUrl = imagePath + "?version_id=" + f.version + (saved ? "&mode=saved" : "");

async function full(browser, viewport) {
  const context = await browser.newContext({ viewport });
  try {
    if (restricted || saved) await context.addCookies([{
      url: SITE, name: "tor-dev-session", value: f.token, httpOnly: true, sameSite: "Strict"
    }]);
    const page = await context.newPage();
    let remote = 0, imageResponses = 0, invalidImage = false, bearer = 0;
    page.on("request", r => {
      if (new URL(r.url()).origin !== SITE) remote++;
      if (r.url().includes("/free-cipher-grant")) bearer++;
    });
    page.on("response", r => {
      const u = new URL(r.url());
      if (u.pathname === imagePath) {
        imageResponses++;
        const headers = r.headers();
        if (r.status() !== 200 || headers["cache-control"] !== "no-store" ||
            headers["content-type"] !== "image/png") invalidImage = true;
      }
    });
    const response = await page.goto(SITE + pagePath);
    assert.equal(response.status(), 200);
    assert.equal(response.headers()["cache-control"], "no-store");
    assert(response.headers()["content-security-policy"].includes("connect-src 'self';"));
    assert(!(await response.text()).includes("DROP-U image witness"));
    const article = page.locator("#chapter-text[data-free-asset-source='1']");
    assert.equal(await article.count(), 1);
    assert.equal(await article.getAttribute("data-free-s3-version"), f.version);
    assert.equal(await article.getAttribute("data-free-same-origin"), restricted ? "1" : null);
    assert.equal(await article.getAttribute("data-free-s3-saved"), saved ? "1" : null);
    await page.waitForFunction(() => document.querySelector("#chapter-text")?.textContent
      .includes("DROP-U image witness"), null, { timeout: 30000 });
    const img = article.locator("img");
    assert.equal(await img.count(), 1);
    await img.scrollIntoViewIfNeeded();
    await page.waitForFunction(() => {
      const node = document.querySelector("#chapter-text img");
      return node && node.complete && node.naturalWidth === 1 && node.naturalHeight === 1;
    }, null, { timeout: 30000 });
    assert.equal(await img.getAttribute("src"), imageUrl);
    assert.equal(await img.getAttribute("alt"), "Image");
    assert.equal(imageResponses, 1);
    assert.equal(invalidImage, false);
    assert.equal(remote, 0);
    assert.equal(bearer, 0);
  } finally { await context.close(); }
}

async function deniedGuest(browser) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    const response = await page.goto(SITE + pagePath);
    assert([200, 404].includes(response.status()));
    assert.equal(await page.locator("#chapter-text[data-free-asset-source]").count(), 0);
    assert(!(await page.locator("body").innerText()).includes(f.asset));
    const image = await context.request.get(SITE + imageUrl);
    assert.equal(image.status(), 404);
    assert.equal((await image.body()).length, 0);
  } finally { await context.close(); }
}

async function run() {
  const browser = await chromium.launch({ headless: true });
  try {
    await full(browser, { width: 1440, height: 900 });
    await full(browser, { width: 390, height: 844 });
    if (restricted) await deniedGuest(browser);
    console.log(saved ? "DROP_U_FREE_ASSET_CHROMIUM_SAVED_OK" : restricted ?
      "DROP_U_FREE_ASSET_CHROMIUM_RESTRICTED_OK" : "DROP_U_FREE_ASSET_CHROMIUM_OPEN_OK");
  } finally { await browser.close(); }
}
run().catch(() => { console.error("DROP-U image browser failed"); process.exitCode = 1; });
