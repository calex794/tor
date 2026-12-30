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
const flow = fixture.flow === true;
const restricted = fixture.restricted === true;
const flowPath = "/api/v1/flow/observations";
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
    let flowStarts = 0, flowAcks = 0, flowProgress = 0, badFlow = 0, earlyFlow = 0;
    let confirmedOffer = false, savedProgressRequests = 0;
    const expectFlow = flow;
    page.on("request", request => {
      if (saved && new URL(request.url()).pathname.startsWith("/api/v1/me/progress/")) {
        savedProgressRequests++;
      }
      if (new URL(request.url()).pathname !== flowPath || request.method() !== "POST") return;
      const content = request.headers()["content-type"];
      if (content === "application/vnd.tor.reading+json") {
        flowStarts++;
        if (!confirmedOffer) earlyFlow++;
        const guestToken = request.headers()["x-tor-reading-guest"];
        if (session ? guestToken !== undefined : !/^[A-Za-z0-9_-]{43}$/.test(guestToken || "")) badFlow++;
        if (!expectFlow || request.postDataJSON()?.action !== "start" || request.headers().referer) badFlow++;
      }
    });
    page.on("response", response => {
      const url = new URL(response.url());
      const status = response.status();
      const method = response.request().method();
      if (url.origin === SITE && url.pathname === grant && method === "GET" && status === 200) {
        grants++;
        if (saved || !session) {
          confirmedOffer = /^[A-Za-z0-9_-]{75}$/.test(response.headers()["x-tor-reading-offer"] || "");
        }
      }
      if (url.origin === SITE && url.pathname === ack && method === "POST") {
        confirmations++;
        confirmedOffer = status === 204 &&
          /^[A-Za-z0-9_-]{75}$/.test(response.headers()["x-tor-reading-offer"] || "");
      }
      if (url.origin === SITE && url.pathname === flowPath && method === "POST") {
        const request = response.request();
        const content = request.headers()["content-type"];
        if (content === "application/vnd.tor.reading+json") {
          if (status !== 200 || !expectFlow) badFlow++;
        } else if (content === "application/octet-stream") {
          const bytes = request.postDataBuffer();
          if (bytes?.[0] === 3) {
            if (!expectFlow || status !== 204 || !confirmedOffer || bytes.length%52!==0 ||
                bytes.length>572 || request.headers().referer) badFlow++;
            else {
              flowAcks++;
              for (let at=0; at<bytes.length; at+=52) flowProgress |= bytes.readUInt16LE(at+50);
            }
          }
        }
      }
      if (url.origin === S3 && method === "GET" && status === 200 &&
          url.pathname.endsWith(".enc")) downloads++;
      if (url.origin === SITE && /\/free-(?:grant|source-plan|pack-source)$/.test(url.pathname)) legacy++;
    });
    const path = saved ? archive : current;
    const response = await page.goto(SITE + path);
    assert.equal(response.status(), 200);
    assert.equal(new URL(page.url()).pathname, path);
    assert.equal(response.headers()["cache-control"], "no-store");
    const shell = await response.text();
    assert(!shell.includes(fixture.text));
    assert(!shell.includes('name="tor-reading-offer"'));
    const article = page.locator(restricted ? "#chapter-text[data-free-same-origin]" :
      "#chapter-text[data-free-cipher-origin]");
    assert.equal(await article.count(), 1);
    assert.equal(await article.getAttribute("data-free-cipher-origin"), restricted ? null : S3);
    if (restricted) {
      assert.match(response.headers()["content-security-policy"], /connect-src 'self';/);
      assert(!response.headers()["content-security-policy"].includes(S3));
    }
    assert.equal(await article.getAttribute("data-free-s3-version"), fixture.version);
    assert.equal(await article.getAttribute("data-free-s3-saved"), saved ? "1" : null);
    await page.waitForFunction(text => {
      const article = document.querySelector("#chapter-text");
      return article && text.split("\n\n").every(paragraph =>
        [...article.querySelectorAll("p")].some(node => node.textContent === paragraph));
    }, fixture.text, { timeout: 30000 });
    if (session && !saved) {
      await page.waitForFunction(() =>
        document.querySelector("#chapter-text")?.dataset.freeOpenConfirmed === "1",
      null, { timeout: 15000 });
    }
    if (saved) {
      assert.equal(await article.getAttribute("data-free-s3-csrf"), "");
      assert.equal(await article.getAttribute("data-free-progress-chapter"), null);
      assert.match(await article.getAttribute("data-flow-reading-csrf"), /^[A-Za-z0-9_-]{43}$/);
    }
    if (expectFlow) {
      assert.equal(confirmedOffer, true);
      await article.locator("span[data-md-start]").first().evaluate(el=>el.scrollIntoView({block:"center"}));
      // Wait for the real adaptive flush, not a fabricated client frame.
      // No clock acceleration, injected observer or mocked FLOW response.
      const end = Date.now()+45000;
      while (!badFlow && !(flowAcks>0 && flowProgress>0) && Date.now()<end) {
        await new Promise(resolve=>setTimeout(resolve,200));
      }
      assert.equal(flowStarts,1);
      assert.ok(flowAcks>0 && flowProgress>0);
      if (!restricted) console.log("FLOW_V3_ENCRYPTED_LIVE_BROWSER_OK");
    } else {
      assert.equal(flowStarts,0);
      assert.equal(flowAcks,0);
    }
    assert.equal(savedProgressRequests,0);
    assert.equal(earlyFlow,0);
    assert.equal(badFlow,0);
    assert.equal(grants, restricted ? 0 : 1);
    assert.equal(downloads, restricted ? 0 : 1);
    assert.equal(confirmations, session && !saved ? 1 : 0);
    assert.equal(legacy, restricted ? 1 : 0);
  } finally { await context.close(); }
}

async function run() {
  const browser = await chromium.launch({ headless: true });
  try {
    const desktop = { width: 1440, height: 900 };
    const mobile = { width: 390, height: 844 };
    if (restricted) {
      // Anonymous login-preview page must neither expose the full text
      // nor request a V3 grant. A missing prepared prefix is not a full read.
      const guest = await browser.newContext({viewport:desktop});
      try {
        const page = await guest.newPage();
        let starts = 0;
        page.on("request", req => {
          if (new URL(req.url()).pathname === flowPath &&
              req.headers()["content-type"] === "application/vnd.tor.reading+json") starts++;
        });
        const response = await page.goto(SITE + current);
        assert.equal(response.status(), 200);
        assert(!(await response.text()).includes(fixture.text));
        assert.equal(await page.locator('meta[name="tor-reading-offer"]').count(), 0);
        assert.equal(await page.locator('#chapter-text[data-free-s3-chapter]').count(), 0);
        assert.equal(starts, 0);
      } finally { await guest.close(); }
      await open(browser, mobile, fixture.session, false);
      console.log("FLOW_V3_RESTRICTED_LIVE_BROWSER_OK");
    } else if (fixture.saved) {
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
