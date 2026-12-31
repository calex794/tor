"use strict";
const assert = require("node:assert/strict");

const assets = {
  paid: "paid-reader.mjs",
  layer: "layer-reader.mjs",
  "layer-free": "layer-free-reader.mjs",
  admin: "odmen-reader.mjs",
  free: "free-s3-reader.js",
};

// Replay the actual Rust response in fresh contexts. Do not replay cookies,
// issue new grants, or count additional chapter opens against the fixture.
module.exports = async function checkReaderFailure(browser, response, kind, expectedSource) {
  const url = response.url();
  const origin = new URL(url).origin;
  const html = await response.text();
  const csp = response.headers()["content-security-policy"];
  const asset = "/assets/" + assets[kind];
  assert.ok(assets[kind] && new URL(url).hostname === "127.0.0.1");
  for (const mode of ["disabled", "network", "execution"]) {
    const page = await browser.newPage({ javaScriptEnabled: mode !== "disabled",
      serviceWorkers: "block" });
    try {
      let intercepted = 0, failed = false, threw = false, deliveries = 0;
      const isTarget = u => u.origin === origin && u.pathname === asset;
      page.on("pageerror", error => { if (error.message === "NOJS-02") threw = true; });
      page.on("requestfailed", req => { if (isTarget(new URL(req.url()))) failed = true; });
      await page.route("**/*", route => {
        const request = route.request();
        const target = new URL(request.url());
        if (request.isNavigationRequest() && request.url() === url) {
          return route.fulfill({ contentType: "text/html; charset=utf-8", body: html,
            headers: csp ? { "content-security-policy": csp } : {} });
        }
        if (isTarget(target)) {
          intercepted++;
          if (mode === "network") return route.abort("failed");
          return route.fulfill({ contentType: "application/javascript",
            body: 'throw new Error("NOJS-02");' });
        }
        if (target.origin === origin && target.pathname.startsWith("/assets/") &&
            request.method() === "GET") return route.continue();
        if (target.origin !== origin || /^\/api\/v1\/(reader|chapters|me\/progress)\//.test(target.pathname)) {
          deliveries++;
        }
        return route.abort();
      });
      await page.goto(url, { waitUntil: "load" });
      if (mode !== "disabled") assert.equal(intercepted, 1, kind + " loader missing");
      assert.equal(failed, mode === "network", kind + " network witness");
      assert.equal(threw, mode === "execution", kind + " execution witness");
      const content = page.locator(kind === "free" ? "#chapter-text" : "[data-" + kind + "-content]");
      const status = kind === "free" ? content.locator('p[role="status"]') :
        page.locator("[data-" + kind + "-status]");
      assert.ok(await status.isVisible(), kind + " " + mode);
      assert.match(await status.innerText(), /JavaScript/);
      if (expectedSource) {
        const link = status.getByRole("link", { name: "Открыть текст без JavaScript", exact: true });
        assert.ok(await link.isVisible());
        assert.equal(await link.getAttribute("href"), expectedSource);
      } else {
        assert.equal(await status.locator("a").count(), 0);
        assert.equal(await page.locator('a[href*="/free-grant"],a[href*="/free-source"]').count(), 0);
        assert.ok((await content.innerText()).trim() === "", "protected text must remain absent");
      }
      assert.equal(deliveries, 0, "unexpected grant, object download or progress");
    } finally {
      await page.close();
    }
  }
};
