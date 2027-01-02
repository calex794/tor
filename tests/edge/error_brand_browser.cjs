"use strict";
const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function verifyBrand(page, theme) {
  const logo = await page.evaluate(async () => {
    const mark = document.querySelector(".brand-mark");
    const link = mark.closest(".brand");
    const background = getComputedStyle(mark).backgroundImage;
    const data = background.match(/^url\("?(data:image\/png;base64,[A-Za-z0-9+/=]+)"?\)$/)?.[1];
    if (!data) throw new Error("Missing autonomous PNG brand");
    const image = new Image();
    image.src = data;
    await image.decode();
    return {
      bg: getComputedStyle(document.body).backgroundColor,
      color: getComputedStyle(link).color,
      width: mark.getBoundingClientRect().width,
      height: mark.getBoundingClientRect().height,
      sourceWidth: image.naturalWidth,
      sourceHeight: image.naturalHeight,
      fits: document.documentElement.scrollWidth <= innerWidth,
      label: link.getAttribute("aria-label"),
      href: link.getAttribute("href"),
      data,
    };
  });
  assert.equal(logo.bg, theme === "light" ? "rgb(247, 247, 248)" : "rgb(11, 17, 32)");
  assert.equal(logo.color, theme === "light" ? "rgb(17, 24, 39)" : "rgb(248, 250, 252)");
  assert.equal(logo.width, 45);
  assert.equal(logo.height, 36);
  assert.equal(logo.sourceWidth, 748);
  assert.equal(logo.sourceHeight, 160);
  assert(logo.fits, "error page must fit viewport");
  assert.equal(logo.label, "Пандаолейт — главная");
  assert.equal(logo.href, "/");
  return logo.data;
}

async function edge404(origin) {
  assert.match(origin, /^http:\/\/127\.0\.0\.1:\d+$/);
  const browser = await chromium.launch({headless:true});
  const variants = new Map();
  try {
    for (const [width, os, cookie, expected] of [
      [1440, "light", null, "light"],
      [390, "dark", null, "dark"],
      [390, "dark", "light", "light"],
      [1440, "light", "dark", "dark"],
      [390, "dark", "dark%22", "dark"],
    ]) {
      const context = await browser.newContext({viewport:{width,height:844}, colorScheme:os});
      try {
        if (cookie) await context.addCookies([{name:"tor-ui-theme-v1", value:cookie, url:origin}]);
        const page = await context.newPage();
        const cspErrors = [];
        page.on("console", msg => {
          if (msg.type() === "error" && /Content Security Policy/i.test(msg.text())) cspErrors.push(msg.text());
        });
        const response = await page.goto(origin + "/not-a-tor-route");
        assert.equal(response.status(), 404);
        assert.equal(await page.locator(".edge-error-card .eyebrow").textContent(), "404");
        assert.equal(await page.locator("script, form, #board").count(), 0);
        const data = await verifyBrand(page, expected);
        if (variants.has(expected)) assert.equal(data, variants.get(expected));
        variants.set(expected, data);
        assert.deepEqual(cspErrors, []);
      } finally { await context.close(); }
    }
    assert.notEqual(variants.get("light"), variants.get("dark"), "theme-specific source logo");
  } finally { await browser.close(); }
  console.log("Autonomous branded 404: desktop/mobile, both themes, cookie override and strict CSP passed");
}

module.exports = { verifyBrand };
if (require.main === module) {
  edge404(process.argv[2]).catch(error => { console.error(error); process.exitCode = 1; });
}
