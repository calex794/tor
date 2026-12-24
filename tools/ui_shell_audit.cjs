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
async function measureRegisteredCapture(page, filename, write = console.log) {
  const target = registeredCaptures().get(filename);
  if (!target) return;
  return measureTarget(page, target, write);
}
async function measureRegisteredScreen(page, screen, write = console.log) {
  const width = page.viewportSize()?.width;
  if (![1440, 390].includes(width)) return;
  if (![...registeredCaptures().values()].some(target => target.screen === screen && target.width === width)) {
    throw new Error('Unregistered shell audit screen: ' + screen);
  }
  return measureTarget(page, {screen, width}, write);
}
async function measureTarget(page, target, write) {
  if (!page || typeof page.evaluate !== 'function') return;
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
      const {x, width, height} = node.getBoundingClientRect();
      return width > 0 && height > 0 ? {x, width} : null;
    };
    const main = document.querySelector('#main, main');
    const operator = document.body.classList.contains('operator-standalone');
    const header = rect(document.querySelector('.site-header__inner'));
    const footer = rect(document.querySelector('.site-footer > .container, .book-v14-footer__inner'));
    const shells = main ? Array.from(main.querySelectorAll(
      ':scope > .container, :scope > section > .container, :scope > div > .container, .admin-shell__layout, .book-detail-page__container, .book-settings-shell, .library-shell, .home-v10-main-grid'
    )).filter(node => !node.parentElement.closest('.container, .admin-shell__layout, .book-detail-page__container, .book-settings-shell, .library-shell, .home-v10-main-grid'))
      .filter(node => !node.matches('.reader-width')).map(rect).filter(Boolean) : [];
    return {
      body: rect(document.body), header, footer, shells,
      readers: main ? Array.from(main.querySelectorAll('.reader-width')).map(rect).filter(Boolean) : [],
      authCard: rect(main && main.querySelector('.auth-card')),
      mainPresent: Boolean(main),
      operator,
      operatorMain: operator ? rect(main) : null,
      operatorHeader: operator ? rect(main && main.querySelector(':scope > header')) : null,
      operatorFooter: operator ? rect(main && main.querySelector(':scope > footer')) : null,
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
  if (!data.mainPresent) issues.push('main');
  const width = Math.min(1344, data.body.width - 2 * data.gutter);
  const expected = {x: data.body.x + (data.body.width - width) / 2, width};
  const centeredWithin = rect => rect && rect.width > 0 && rect.width <= data.body.width + 1 &&
    Math.abs(rect.x + rect.width / 2 - data.body.x - data.body.width / 2) <= 1;
  const standaloneConfirmation = target.screen === 'GET /confirm-email';
  if (standaloneConfirmation) {
    // The proof page deliberately omits the general shell and its scripts.
    if (data.header || data.footer) issues.push('unexpected-confirmation-shell');
    if (!centeredWithin(data.authCard)) issues.push('confirmation-card');
  } else if (target.screen === 'GET /ops/overview' || target.screen === 'GET /ops/traces') {
    // Operator pages deliberately retain their independent authentication,
    // CSP and inline assets, but their actual main/header/footer must align.
    if (!data.operator || data.header || data.footer) issues.push('operator-isolation');
    if (!aligned(data.operatorMain, expected)) issues.push('operator-main');
    if (!aligned(data.operatorHeader, expected)) issues.push('operator-header');
    if (!aligned(data.operatorFooter, expected)) issues.push('operator-footer');
  } else if (data.standaloneReader) {
    if (data.header || data.footer) issues.push('unexpected-reader-shell');
  } else {
    if (!aligned(data.header, expected)) issues.push('header');
    if (!aligned(data.footer, expected)) issues.push('footer');
  }
  for (let i = 0; i < data.shells.length; i++) {
    if (!aligned(data.shells[i], expected)) issues.push('outer-content-' + i);
  }
  for (let i = 0; i < data.readers.length; i++) {
    if (!centeredWithin(data.readers[i])) issues.push('reader-content-' + i);
  }
  const record = 'TOR_SHELL_AUDIT ' + JSON.stringify({
    screen: target.screen, width: target.width, result: issues.length ? 'fail' : 'pass',
    issues, geometry: data
  });
  // Some Rust tests intentionally consume the child process's stdout/stderr.
  // Persist geometry-only receipts on the disposable runner so they survive.
  // No page URLs, credentials, HTML or rendered text enter this record.
  if (process.env.GITHUB_ACTIONS === 'true' && process.env.RUNNER_TEMP &&
      path.isAbsolute(process.env.RUNNER_TEMP)) {
    fs.appendFileSync(path.join(process.env.RUNNER_TEMP, 'tor-shell-audit.log'),
      record + '\n', {encoding:'utf8', mode:0o600});
  }
  write(record);
}
module.exports = {measureRegisteredCapture, measureRegisteredScreen, matchesRoute, aligned, registeredCaptures};
