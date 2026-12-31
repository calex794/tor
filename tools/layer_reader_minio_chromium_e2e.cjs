// D-05/H: Chromium runs the actual Layer browser module against a real
// PG-authorized Rust shell and a real private MinIO ciphertext grant.
// All bearer URLs/DEKs stay in the disposable runner fixture and process.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const http = require("node:http");
const path = require("node:path");
const { chromium } = require("playwright");

const SITE = "http://127.0.0.1:3098";
const fixturePath = process.env.TOR_PAID_GRANT_FIXTURE_PATH;
assert(fixturePath && process.env.RUNNER_TEMP &&
  path.resolve(fixturePath).startsWith(path.resolve(process.env.RUNNER_TEMP) + path.sep),
"Reader fixture must remain inside the disposable CI directory");
const fixture = JSON.parse(fs.readFileSync(fixturePath, "utf8"));
const html = fixture.layer_reader_html;
const grant = fixture.layer_grant;
const chapter = grant.chapter_id;
assert(typeof html === "string" && html.includes("data-layer-chapter-reader") &&
  html.includes('data-chapter-id="' + chapter + '"'));
assert(!html.includes(fixture.expected_layer_markdown) &&
  !html.includes(grant.content.dek_b64u) && !html.includes("data-purchase-id"));
const csrf = html.match(/data-csrf-token="([A-Za-z0-9_-]{43})"/)?.[1];
assert(csrf, "Layer shell must provide server-generated CSRF token");

assert(typeof fixture.reader_script === "string" && fixture.reader_script.length > 0,
  "missing actual Rust paid reader script");
const scripts = {
  "/assets/paid-reader.mjs":
    Buffer.from(fixture.reader_script, "utf8"),
  "/assets/paid-comments.mjs":
    fs.readFileSync("crates/web/assets/paid-comments.mjs"),
  "/assets/layer-reader.mjs":
    fs.readFileSync("crates/web/assets/newboo-layer-reader.mjs"),
};
const {siteCss, newbooCss} = require("./reader_fixture_css.cjs");

function send(reply, code, body, type, extra = {}) {
  reply.writeHead(code, {
    "content-type": type,
    "cache-control": "no-store",
    "x-content-type-options": "nosniff",
    "referrer-policy": "no-referrer",
    ...extra,
  });
  reply.end(body);
}
function receive(req) {
  return new Promise((resolve, reject) => {
    let raw = "";
    req.on("data", chunk => {
      raw += chunk.toString("utf8");
      if (raw.length > 512) {
        req.destroy();
        reject(new Error("Unexpected request size"));
      }
    });
    req.on("end", () => resolve(raw));
    req.on("error", reject);
  });
}
let access = true;
let grantCalls = 0;
let unexpectedProgress = 0;
const server = http.createServer(async (req, reply) => {
  try {
    const url = new URL(req.url, SITE);
    if (req.method === "GET" && url.pathname === "/read/layer/" + chapter) {
      send(reply, 200, html, "text/html; charset=utf-8", {
        "content-security-policy": fixture.layer_reader_csp,
      });
    } else if (req.method === "GET" && url.pathname === "/assets/appearance.js") {
      assert.equal(url.search, "?reader=1");
      send(reply, 200, fs.readFileSync("crates/web/assets/newboo-free-reader.js"),
        "application/javascript; charset=utf-8");
    } else if (req.method === "GET" && scripts[url.pathname]) {
      send(reply, 200, scripts[url.pathname], "application/javascript; charset=utf-8");
    } else if (req.method === "GET" && url.pathname === "/assets/site.css") {
      send(reply, 200, siteCss, "text/css; charset=utf-8");
    } else if (req.method === "GET" && url.pathname === "/assets/site-ui.css") {
      send(reply, 200, newbooCss, "text/css; charset=utf-8");
    } else if (req.method === "POST" &&
      url.pathname === "/api/v1/reader/chapters/" + chapter + "/delivery-grants") {
      assert.equal(req.headers.origin, SITE);
      assert.equal(req.headers["x-csrf-token"], csrf);
      assert.equal(req.headers["content-type"], "application/json");
      assert.deepEqual(JSON.parse(await receive(req)), { source: "layer" });
      grantCalls++;
      if (access) send(reply, 200, JSON.stringify(grant), "application/json");
      else send(reply, 403, "", "text/plain");
    } else if (url.pathname.includes("/progress/purchased")) {
      unexpectedProgress++;
      send(reply, 403, "", "text/plain");
    } else {
      send(reply, 404, "", "text/plain");
    }
  } catch {
    // Never log a cookie, signed URL, key or chapter plaintext.
    send(reply, 503, "", "text/plain");
  }
});

let phase = "startup";

async function run() {
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(3098, "127.0.0.1", resolve);
  });
  const browser = await chromium.launch({ headless: true });
  try {
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
    phase = "initial-admission";
    const response = await page.goto(SITE + "/read/layer/" + chapter);
    assert.equal(response.status(), 200);
    await page.waitForFunction(() =>
      document.querySelector("[data-layer-status]")?.textContent === "" &&
      document.querySelector("[data-layer-content]")?.textContent.length > 0,
      null, { timeout: 20000 });
    const visible = await page.locator("[data-layer-content]").textContent();
    assert(visible.includes(fixture.expected_layer_markdown.split("\n\n")[0]));
    assert.equal(await page.locator("[data-purchase-id]").count(), 0);
    assert.equal(await page.locator("[data-paid-completion]").count(), 0);
    assert.equal(grantCalls, 1);
    await require("./reader_script_failure.cjs")(browser, response, "layer");
    phase = "toc-open-layout";
    const toc = page.locator("[data-layer-toc]");
    assert.equal(await toc.count(), 1, "Layer navigation must exist");
    assert.equal(await toc.locator('[data-toc-state="current"]').count(), 1,
      "current D-granted edition must be identified");
    assert.equal(await toc.locator("[data-purchase-id]").count(), 0,
      "Layer navigation must never claim a direct purchase");
    await toc.locator("summary").click();
    assert(await toc.evaluate(element => element.open), "Layer TOC did not open");
    assert(await toc.locator("[data-layer-toc-close]").isVisible(),
      "Layer modal must have independent close control");
    const geometry = await toc.locator("[data-layer-toc-modal]").evaluate(element => {
      const rect = element.getBoundingClientRect();
      return {
        left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom,
        width: document.documentElement.clientWidth,
        height: window.innerHeight,
        columns: getComputedStyle(element.querySelector("[data-layer-toc-list]"))
          .gridTemplateColumns.split(" ").length,
      };
    });
    assert(geometry.left >= 0 && geometry.right <= geometry.width + 1 &&
      geometry.top >= 0 && geometry.bottom <= geometry.height + 1 &&
      geometry.columns === 3, "Layer TOC modal must fit the desktop viewport");
    phase = "toc-dismiss-focus";
    await toc.locator("[data-layer-toc-close]").click();
    assert(!(await toc.evaluate(element => element.open)), "Layer modal did not close");
    assert(await toc.locator("summary").evaluate(
      element => element === document.activeElement
    ), "Layer modal did not restore focus");
    await toc.locator("summary").click();
    await page.keyboard.press("Escape");
    assert(!(await toc.evaluate(element => element.open)),
      "Escape must close Layer navigation");
    phase = "reader-surface";
    await require("./reader_surface_contract.cjs")(page, "layer");
    assert.equal(await page.locator(".chapter-navigation").count(), 0,
      "unavailable TOC must leave no empty or invented navigation");
    assert.equal(await page.evaluate(() => sessionStorage.length), 0);
    phase = "bookmark-resume";
    await page.locator("#layer-p-1").click();
    await page.locator("[data-reader-bookmark]").click();
    assert(await page.evaluate(() => {
      const key = sessionStorage.key(0);
      return sessionStorage.length === 1 && /^tor\.layer\.v1\.[a-f0-9]{64}\.\d+$/.test(key) &&
        sessionStorage.getItem(key) === "1:0";
    }), "only an opaque scope and numeric offset may persist");
    await page.evaluate(() => window.scrollTo(0, 0));
    await page.reload();
    await page.waitForFunction(() =>
      document.querySelector("[data-layer-content]")?.dataset.layerProgressRestored === "1");
    assert.equal(grantCalls, 2, "resume requires fresh Layer admission");

    // Keep the tab cursor and revoke admission before the next grant POST.
    phase = "revoked-admission";
    access = false;
    const revoked = page;
    await revoked.reload();
    await revoked.locator("[data-layer-status]").filter({
      hasText: "Доступ к главе недоступен",
    }).waitFor({ timeout: 10000 });
    assert.equal(await revoked.locator("[data-layer-content]").textContent(), "");
    assert.equal(await revoked.locator("[data-reader-bookmark]").count(), 0);
    assert.equal(grantCalls, 3);
    assert.equal(unexpectedProgress, 0,
      "Layer must not fabricate a direct purchase to save progress");
    await revoked.close();
  } finally {
    await browser.close();
    await new Promise(resolve => server.close(resolve));
  }
}

run().catch(() => {
  // Only a fixed phase label: never print grants, cookies or plaintext.
  console.error("LAYER_READER_BROWSER_FAILED phase=" + phase);
  process.exitCode = 1;
  server.close();
});
