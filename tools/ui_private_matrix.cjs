const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// UI-03/04: inspect already authenticated, disposable SSR pages in place.
// No navigation, fixture duplication, account writes or network interception.
const assert = require('node:assert/strict');
const path = require('node:path');

function matrixWidths(width) {
  assert([390, 1440].includes(width), 'unexpected original fixture width');
  return width === 1440 ? [1440, 768] : [390, 320];
}

async function structure(page) {
  // Compare destinations and form shape only. Never log CSRF values, chapter
  // bodies, cookies, or any of the contents of the protected fields.
  return page.evaluate(() => ({
    links: [...document.querySelectorAll('main a[href]')]
      .map(node => node.getAttribute('href')).sort(),
    forms: [...document.querySelectorAll('main form')].map(form => [
      form.getAttribute('method'), form.getAttribute('action'),
      [...form.querySelectorAll('[name]')].map(node => node.getAttribute('name'))
    ])
  }));
}

async function reviewPrivateMatrix(page, { surface, variant, width, out, check, fullPage = false }) {
  const original = page.viewportSize();
  assert.equal(original.width, width);
  const old = await page.evaluate(() => ({
    dark: matchMedia('(prefers-color-scheme: dark)').matches,
    x: scrollX, y: scrollY
  }));
  const baseline = JSON.stringify(await structure(page));
  try {
    for (const size of matrixWidths(width)) {
      await page.setViewportSize({ width: size, height: original.height });
      for (const scheme of ['light', 'dark']) {
        await page.emulateMedia({ colorScheme: scheme });
        await page.evaluate(() => {
          window.scrollTo({ top: 0, left: 0, behavior: 'instant' });
          return new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        });
        const label = [surface, variant, scheme, size].join('-');
        const metrics = await page.evaluate(() => {
          const root = document.documentElement;
          const ids = [...document.querySelectorAll('[id]')].map(n => n.id).filter(Boolean);
          return {
            viewport: root.clientWidth, document: root.scrollWidth,
            body: document.body.scrollWidth,
            main: document.querySelectorAll('main').length,
            headings: document.querySelectorAll('main h1').length,
            duplicates: ids.length - new Set(ids).size,
            token: getComputedStyle(root).getPropertyValue('--bg-main').trim()
          };
        });
        assert(metrics.document <= metrics.viewport + 1 &&
          metrics.body <= metrics.viewport + 1, label + ': overflow ' + JSON.stringify(metrics));
        assert.equal(metrics.main, 1, label + ': main landmark');
        assert.equal(metrics.headings, 1, label + ': page heading');
        assert.equal(metrics.duplicates, 0, label + ': duplicate rendered IDs');
        assert.equal(metrics.token, scheme === 'dark' ? '#0b1120' : '#f7f7f8',
          label + ': incorrect system palette');
        // Compare booleans so an assertion failure cannot print link or form data.
        assert(JSON.stringify(await structure(page)) === baseline,
          label + ': links or form structure changed');
        if (check) await check(label, size);
        if (manualVisualReviewEnabled()) await page.screenshot({
          path: path.join(out, 'tor-ui-private-' + label + '.png'),
          fullPage, animations: 'disabled'
        });
        console.log('TOR_UI_PRIVATE_MATRIX ' + label + ' PASS');
      }
    }
  } finally {
    await page.setViewportSize(original);
    await page.emulateMedia({ colorScheme: old.dark ? 'dark' : 'light' });
    await page.evaluate(({ x, y }) => window.scrollTo({
      left: x, top: y, behavior: 'instant'
    }), old);
  }
}

module.exports = { reviewPrivateMatrix, matrixWidths };
