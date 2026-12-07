// Disposable real Rust/PG/MinIO browser fixture. Secrets arrive via stdin;
// do not print URLs, grant values, session cookies or rendered text.
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");
const SITE = "http://127.0.0.1:3098";
const S3 = "http://127.0.0.1:9000";
const fixture = JSON.parse(fs.readFileSync(0, "utf8"));
assert.equal(process.env.GITHUB_ACTIONS, "true");
assert.match(fixture.chapter, /^[1-9]\d*$/);
assert.match(fixture.version, /^[1-9]\d*$/);
assert.match(fixture.session, /^[A-Za-z0-9_-]{43}$/);
assert.equal(typeof fixture.saved, "boolean");
const current = "/reader/" + fixture.chapter;
const archive = "/me/library/saved/" + fixture.chapter;
const grant = "/api/v1/chapters/" + fixture.chapter + "/free-cipher-grant";
const ack = "/api/v1/chapters/" + fixture.chapter + "/free-open";

async function open(browser, viewport, session, saved) {
  const context = await browser.newContext({ viewport });
  try {
    if (session) {
      await context.addCookies([{ url: SITE, name: "tor-dev-session",
        value: session, httpOnly: true, sameSite: "Strict" }]);
    }
    const page = await context.newPage();
    let grants = 0, downloads = 0, confirmations = 0, legacy = 0;
    page.on("response", response => {
      const url = new URL(response.url());
      const status = response.status();
      const method = response.request().method();
      if (url.origin === SITE && url.pathname === grant && method === "GET" && status === 200) grants++;
      if (url.origin === SITE && url.pathname === ack && method === "POST") confirmations++;
      if (url.origin === S3 && method === "GET" && status === 200 &&
          url.pathname.endsWith(".enc")) downloads++;
      if (url.origin === SITE && /\/free-(?:grant|source-plan|pack-source)$/.test(url.pathname)) legacy++;
    });
    const path = saved ? archive : current;
    const response = await page.goto(SITE + path);
    assert.equal(response.status(), 200);
    assert.equal(new URL(page.url()).pathname, path);
    assert.equal(response.headers()["cache-control"], "no-store");
    assert(!(await response.text()).includes(fixture.text));
    const article = page.locator("#chapter-text[data-free-cipher-origin]");
    assert.equal(await article.count(), 1);
    assert.equal(await article.getAttribute("data-free-cipher-origin"), S3);
    assert.equal(await article.getAttribute("data-free-s3-version"), fixture.version);
    assert.equal(await article.getAttribute("data-free-s3-saved"), saved ? "1" : null);
    await page.waitForFunction(text => {
      const article = document.querySelector("#chapter-text[data-free-cipher-origin]");
      return article && text.split("\n\n").every(paragraph =>
        [...article.querySelectorAll("p")].some(node => node.textContent === paragraph));
    }, fixture.text, { timeout: 30000 });
    if (session && !saved) {
      await page.waitForFunction(() =>
        document.querySelector("#chapter-text")?.dataset.freeOpenConfirmed === "1",
      null, { timeout: 15000 });
    }
    assert.equal(grants, 1);
    assert.equal(downloads, 1);
    assert.equal(confirmations, session && !saved ? 1 : 0);
    assert.equal(legacy, 0);
  } finally { await context.close(); }
}

async function run() {
  const browser = await chromium.launch({ headless: true });
  try {
    const desktop = { width: 1440, height: 900 };
    const mobile = { width: 390, height: 844 };
    if (fixture.saved) {
      await open(browser, desktop, fixture.session, true);
      await open(browser, mobile, fixture.session, true);
      console.log("DROP_U_CHROMIUM_SAVED_AFTER_PAID_OK");
    } else {
      await open(browser, desktop, null, false);
      await open(browser, mobile, fixture.session, false);
      console.log("DROP_U_CHROMIUM_CURRENT_GUEST_AND_CONFIRMED_PIN_OK");
    }
  } finally { await browser.close(); }
}
run().catch(() => { console.error("DROP-U browser fixture failed"); process.exitCode = 1; });
