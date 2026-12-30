// H/UI-20: public desktop/mobile navigation to a published package.
// No login secrets or protected chapter contents are used by this test.
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { chromium } = require("playwright");
const SITE = "http://127.0.0.1:3098";
const temp = process.env.RUNNER_TEMP || "";
const filename = process.env.TOR_H20_REAL_BROWSER_FIXTURE || "";
assert(temp && filename && path.resolve(filename).startsWith(path.resolve(temp) + path.sep));
const fixture = JSON.parse(fs.readFileSync(filename, "utf8"));
for (const key of ["book", "layer"]) {
  assert(Number.isSafeInteger(fixture[key]) && fixture[key] > 0);
}

async function verify(browser, viewport) {
  const context = await browser.newContext({ viewport });
  try {
    const page = await context.newPage();
    let purchaseRequests = 0;
    page.on('request', request => {
      if (request.method() === 'POST' && new URL(request.url()).pathname === '/layers/' + fixture.layer + '/purchase') {
        purchaseRequests++;
      }
    });
    const book = await page.goto(SITE + "/books/" + fixture.book);
    assert.equal(book.status(), 200);
    assert(await page.getByRole("heading", { name: "Доступно через пакет" }).isVisible());
    assert.equal(await page.getByRole("link", { name: "Купить несколько глав" }).count(), 0);
    await page.getByRole("link", { name: /Посмотреть пакет/ }).click();
    await page.waitForURL("**/layers/" + fixture.layer);
    assert(await page.getByRole("heading", { name: /H20.*пакет/ }).isVisible());
    assert(await page.getByText("Оплата только из внутреннего кошелька.", { exact: false }).isVisible());
    assert(!(await page.content()).includes("H20 sealed fixture"));
    const horizontalOverflow = await page.evaluate(() =>
      document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);
    assert(!horizontalOverflow, "package storefront must fit the viewport");
    const width = viewport.width === 390 ? 390 : 1440;
    await require('./enot_special_get_audit.cjs')(page,'/layers/{layer_id}','/layers/'+fixture.layer,width,width===390?844:900);
    const jump = page.getByRole('link',{name:'К условиям покупки',exact:true});
    assert(await jump.isVisible());
    assert.equal(await jump.getAttribute('href'),'#layer-purchase');
    if(width===390){
      assert(await jump.evaluate(node=>{
        const rect=node.getBoundingClientRect();
        return rect.top>=0&&rect.bottom<=innerHeight+1;
      }), 'mobile purchase shortcut must be visible on first screen');
    }
    await jump.click();
    await page.waitForURL('**/layers/'+fixture.layer+'#layer-purchase');
    const offer=page.locator('#layer-purchase');
    assert(await offer.isVisible());
    // Native hash navigation updates the URL before smooth scrolling finishes.
    // Wait for real geometry; do not scroll the element ourselves.
    await page.waitForFunction(() => {
      const node = document.getElementById('layer-purchase');
      if (!node) return false;
      const rect = node.getBoundingClientRect();
      const headerBottom = document.querySelector('.site-header')?.getBoundingClientRect().bottom ?? 0;
      return rect.top < innerHeight && rect.bottom > Math.max(0, headerBottom);
    }, undefined, { timeout: 5000 });
    assert(await offer.evaluate(node=>{
      const rect=node.getBoundingClientRect();
      return rect.top<innerHeight&&rect.bottom>0;
    }), 'purchase conditions reached without submitting a purchase');
    assert.equal(purchaseRequests, 0, 'purchase shortcut must not submit checkout');
  } finally {
    await context.close();
  }
}

(async () => {
  const browser = await chromium.launch({ headless: true });
  try {
    await verify(browser, { width: 1365, height: 850 });
    await verify(browser, { width: 390, height: 844 });
    console.log("H/UI-20 Chromium PASS: desktop and mobile");
  } finally {
    await browser.close();
  }
})().catch(err => { console.error(err.message); process.exitCode = 1; });
