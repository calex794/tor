"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");
const SITE = "http://127.0.0.1:3098";
const S3 = "http://127.0.0.1:9000";
const f = JSON.parse(fs.readFileSync(0, "utf8"));
assert.equal(process.env.GITHUB_ACTIONS, "true");
for (const value of [f.chapter, f.version, f.purchase]) assert.match(value, /^[1-9]\d*$/);
assert.match(f.buyer, /^[A-Za-z0-9_-]{43}$/);
if (f.layer !== null) assert.match(f.layer, /^[A-Za-z0-9_-]{43}$/);
const path = "/api/v1/reader/chapters/" + f.chapter + "/delivery-grants";
const witness = "PACK catalog member 2 😀";
const direct = f.direct === true;
assert(!(direct && (f.failure || f.layer !== null)));

async function open(browser, layer, viewport) {
  const context = await browser.newContext({ viewport });
  try {
    await context.addCookies([{
      url: SITE, name: "tor-dev-session", value: layer ? f.layer : f.buyer,
      httpOnly: true, sameSite: "Strict"
    }]);
    const page = await context.newPage();
    let external = 0, posts = 0, bad = false, verified = 0;
    page.on("request", r => {
      const u = new URL(r.url());
      if (u.origin !== SITE) {
        external++;
        if (!direct || u.origin !== S3 || !u.pathname.endsWith(".enc") || r.method() !== "GET") bad = true;
      }
      if (u.origin === SITE && u.pathname === path) {
        posts++;
        if (r.method() !== "POST" || (r.headers().accept === "text/plain") === direct) bad = true;
      }
    });
    page.on("response", r => {
      if (new URL(r.url()).pathname !== path) return;
      const h = r.headers();
      if (f.failure) {
        if (r.status() !== 503) bad = true;
      } else if (direct && r.status() === 200 &&
          h["cache-control"] === "private, no-store" &&
          /^application\/json\b/i.test(h["content-type"] || "")) {
        verified++;
      } else if (!direct && r.status() === 200 && h["x-tor-paid-chapter-id"] === f.chapter &&
          h["x-tor-paid-version-id"] === f.version &&
          h["cache-control"] === "private, no-store" &&
          h["content-type"] === "text/plain; charset=utf-8") {
        verified++;
      } else bad = true;
    });
    const target = layer ? "/read/layer/" + f.chapter :
      "/read/paid/" + f.chapter + "?purchase_id=" + f.purchase;
    const shell = await page.goto(SITE + target);
    assert.equal(shell.status(), 200);
    assert(!(await shell.text()).includes(witness));
    assert.equal(await page.locator("[data-paid-verified-source='1']").count(), direct ? 0 : 1);
    if (!layer) assert.equal(await page.locator("[data-paid-chapter-reader]")
      .getAttribute("data-expected-version"), direct ? null : f.version);
    const article = layer ? "[data-layer-content]" : "[data-paid-content]";
    const status = layer ? "[data-layer-status]" : "[data-paid-status]";
    await page.waitForFunction(({status, article, failure}) => {
      const marker = document.querySelector(status);
      const content = document.querySelector(article);
      if (!marker || !content) return false;
      return failure ? marker.textContent.includes("Не удалось открыть главу") :
        marker.textContent === "" && content.querySelector(".reader-piece__text");
    }, {status, article, failure: f.failure}, {timeout: 30000});
    if (f.failure) assert.equal(await page.locator(article).innerText(), "");
    else {
      const blocks = page.locator(article + " .reader-piece__text");
      assert.equal(await blocks.count(), 1);
      assert.equal((await blocks.innerText()).trim(), witness);
    }
    assert.equal(posts, 1);
    assert.equal(bad, false);
    assert.equal(external, direct ? 1 : 0);
    assert.equal(verified, f.failure ? 0 : 1);
  } finally { await context.close(); }
}

async function run() {
  const browser = await chromium.launch({ headless: true });
  try {
    await open(browser, false, { width: 1440, height: 900 });
    if (!f.failure) {
      await open(browser, false, { width: 390, height: 844 });
      if (f.layer !== null) {
        await open(browser, true, { width: 1440, height: 900 });
        await open(browser, true, { width: 390, height: 844 });
      }
    }
    console.log(f.failure ? "DROP_U_PAID_SOURCE_BROWSER_DENIED" : "DROP_U_PAID_SOURCE_BROWSER_FULL");
  } finally { await browser.close(); }
}
run().catch(() => { console.error("DROP-U selected paid browser failed"); process.exitCode = 1; });
