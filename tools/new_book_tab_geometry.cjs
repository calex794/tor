'use strict';
// H-02: actual authenticated creation form; the common shell must not move
// when a tall pane is replaced by the shorter team/promo pane.
const assert = require('node:assert/strict');

async function settle(page) {
  await page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  });
}

async function geometry(page) {
  return page.evaluate(() => {
    const rect = (selector, height = true) => {
      const node = document.querySelector(selector);
      if (!node || !node.getClientRects().length) return null;
      const box = node.getBoundingClientRect();
      return height ? [box.x, box.y, box.width, box.height] : [box.x, box.y, box.width];
    };
    return {
      layout: rect('.author-new-book-page .account-layout', false),
      main: rect('.author-new-book-page .account-main', false),
      sidebar: rect('.author-new-book-page .account-sidebar'),
      heading: rect('.author-new-book-page .account-main > .ui-page-header'),
      import: rect('.author-new-book-page .new-book-import-tools'),
      tabs: rect('#new-book-tabs'),
      viewport: [document.documentElement.clientWidth, window.scrollX, window.scrollY]
    };
  });
}

function unchanged(before, after, label) {
  for (const key of ['layout', 'main', 'sidebar', 'heading', 'tabs', 'viewport']) {
    assert.ok(before[key] && after[key], label + ': missing ' + key);
  }
  for (const key of Object.keys(before)) {
    if (before[key] === null && after[key] === null) continue;
    assert.ok(before[key] && after[key] &&
      before[key].every((value, i) => Math.abs(value - after[key][i]) <= 1),
    label + ': ' + key + ' shifted ' + JSON.stringify({ before, after }));
  }
}

async function assertCreationTabGeometry(page, viewport) {
  const original = page.viewportSize();
  const tab = key => page.locator('[data-new-book-tab="' + key + '"]');
  const keys = ['team', 'access', 'promo', 'release', 'origin', 'main'];
  const widths = viewport === 'desktop' ? [1440, 1024, 768] : [390, 320];
  const form = page.locator('#new-book-form');
  const values = await form.evaluate(node => JSON.stringify([...new FormData(node)]));
  let checked = 0;
  try {
    for (const width of widths) {
      await page.setViewportSize({ width, height: original.height });
      for (const theme of ['light', 'dark']) {
        await page.emulateMedia({ colorScheme: theme });
        await tab('main').click();
        await settle(page);
        // Scroll on the long pane before switching to Team. Measure only
        // after deliberate scrolling, not Playwright's target auto-scroll.
        await page.evaluate(() => {
          const nav = document.getElementById('new-book-tabs');
          const header = document.querySelector('.site-header');
          const top = Math.max(0, header?.getBoundingClientRect().bottom || 0) + 10;
          window.scrollTo({
            top: Math.max(0, window.scrollY + nav.getBoundingClientRect().top - top),
            behavior: 'instant'
          });
        });
        await settle(page);
        for (const key of keys) {
          const target = tab(key);
          await target.scrollIntoViewIfNeeded();
          await settle(page);
          const before = await geometry(page);
          await target.click();
          await settle(page);
          assert.equal(await target.getAttribute('aria-selected'), 'true');
          assert.equal(await page.locator('.new-book-pane:visible').count(), 1);
          assert.ok(await page.locator('#new-book-pane-' + key).isVisible());
          unchanged(before, await geometry(page), width + '/' + theme + '/' + key);
          checked++;
        }
        // Native keyboard navigation must not scroll the page or lose
        // the focused tab when the strip itself overflows on mobile.
        await tab('main').scrollIntoViewIfNeeded();
        await tab('main').focus();
        await settle(page);
        const before = await geometry(page);
        await page.keyboard.press('End');
        await settle(page);
        assert.equal(await tab('promo').getAttribute('aria-selected'), 'true');
        assert.equal(await tab('promo').evaluate(node => document.activeElement === node), true);
        unchanged(before, await geometry(page), width + '/' + theme + '/End');
        await page.keyboard.press('Home');
        await settle(page);
        assert.equal(await tab('main').getAttribute('aria-selected'), 'true');
        unchanged(before, await geometry(page), width + '/' + theme + '/Home');
        checked += 2;
      }
    }
    assert.equal(await form.evaluate(node => JSON.stringify([...new FormData(node)])), values,
      'creation tab geometry regression lost form values');
    console.log('NEW_BOOK_TAB_GEOMETRY_PASS viewport=' + viewport + ' switches=' + checked);
  } finally {
    await page.setViewportSize(original);
    await page.emulateMedia({ colorScheme: 'light' });
    await tab('main').click();
    await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
    await settle(page);
  }
}

module.exports = { assertCreationTabGeometry };
