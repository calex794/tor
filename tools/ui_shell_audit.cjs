'use strict';
// Measurements only: existing fixture pages, no navigation, no screenshots,
// no private content or concrete IDs in logs. The manifest binds measurements
// to the same registered screen/viewport pairs used for visual review.
const fs = require('node:fs');
const path = require('node:path');
let registry;
function registeredCaptures() {
  if (!registry) {
    registry = new Map();
    const rows = fs.readFileSync(path.join(__dirname, '../docs/ui/inventory/viewport-captures.tsv'), 'utf8').trimEnd().split(/\r?\n/).slice(1);
    for (const row of rows) {
      const [screen, desktop, mobile] = row.split('\t');
      for (const [file, width] of [[desktop, 1440], [mobile, 390]]) {
        if (registry.has(file)) throw new Error('Duplicate viewport capture: ' + file);
        registry.set(file, {screen, width});
      }
    }
  }
  return registry;
}
function matchesRoute(template, actual) {
  const parts = template.split('/');
  const seen = actual.split('/');
  return parts.length === seen.length && parts.every((part, i) =>
    /^\{[a-z_]+\}$/.test(part) ? Boolean(seen[i]) : part === seen[i]);
}
function aligned(actual, expected) {
  return actual && expected && Math.abs(actual.x - expected.x) <= 1 &&
    Math.abs(actual.width - expected.width) <= 1;
}
async function measureRegisteredCapture(page, filename) {
  const target = registeredCaptures().get(filename);
  if (!target || !page || typeof page.evaluate !== 'function') return;
  const url = new URL(page.url());
  if (!['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)) return;
  const template = target.screen.slice(target.screen.indexOf(' ') + 1);
  // A screenshot name alone cannot establish that the registered screen opened.
  if (!matchesRoute(template, url.pathname)) return;
  const viewport = page.viewportSize();
  if (!viewport || viewport.width !== target.width) return;
  const data = await page.evaluate(() => {
    const rect = node => {
      if (!node || !node.getClientRects().length) return null;
      const {x, width} = node.getBoundingClientRect();
      return {x, width};
    };
    const main = document.querySelector('#main');
    const header = rect(document.querySelector('.site-header__inner'));
    const footer = rect(document.querySelector('.site-footer > .container, .book-v14-footer__inner'));
    const shells = main ? Array.from(main.querySelectorAll(
      ':scope > .container, :scope > section > .container, :scope > div > .container, .admin-shell__layout, .book-detail-page__container, .book-settings-shell, .library-shell, .home-v10-main-grid'
    )).filter(node => !node.parentElement.closest('.container, .admin-shell__layout, .book-detail-page__container, .book-settings-shell, .library-shell, .home-v10-main-grid'))
      .map(rect).filter(Boolean) : [];
    return {
      body: rect(document.body), header, footer, shells,
      standaloneReader: document.body.classList.contains('reader-standalone'),
      gutter: matchMedia('(max-width: 640px)').matches ? 14 : 20,
      scrollbarGutter: getComputedStyle(document.documentElement).scrollbarGutter,
      scrollWidth: document.documentElement.scrollWidth,
      clientWidth: document.documentElement.clientWidth
    };
  });
  const issues = [];
  if (data.scrollbarGutter !== 'stable') issues.push('scrollbar-gutter');
  if (data.scrollWidth > data.clientWidth + 1) issues.push('horizontal-overflow');
  if (!data.standaloneReader) {
    const width = Math.min(1344, data.body.width - 2 * data.gutter);
    const expected = {x: data.body.x + (data.body.width - width) / 2, width};
    if (!aligned(data.header, expected)) issues.push('header');
    if (!aligned(data.footer, expected)) issues.push('footer');
    for (let i = 0; i < data.shells.length; i++) {
      if (!aligned(data.shells[i], expected)) issues.push('outer-content-' + i);
    }
  }
  console.log('TOR_SHELL_AUDIT ' + JSON.stringify({
    screen: target.screen, width: target.width, result: issues.length ? 'fail' : 'pass',
    issues, geometry: data
  }));
}
module.exports = {measureRegisteredCapture, matchesRoute, aligned, registeredCaptures};
