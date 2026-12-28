'use strict';
// H-02/H-05/H-11: evidence only, compare a real served bundle with a route-local
// candidate. Interception disables HTTP cache in BOTH arms; do not infer warm
// navigation, production compression, or CPU speedup from this experiment.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { createHash } = require('node:crypto');
const { gzipSync, brotliCompressSync } = require('node:zlib');
const { execFileSync } = require('node:child_process');
const { chromium } = require('playwright');
const { writeReport } = require('./client_perf_metrics.cjs');

const base = 'http://127.0.0.1:3098';
const assetDir = path.join(__dirname, '../crates/web/assets');
const manifest = path.join(__dirname, '../crates/web/src/pages/appearance.rs');
const dropped = new Set(['admin-reports.css', 'author-layers.css', 'newboo-cover-picker.css']);
const routes = [
  ['home', '/', '#main'], ['catalog', '/catalog', '#main'],
  ['book', '/books/1', '.book-hero-card'], ['free', '/reader/101', '#chapter-text'],
  ['paywall', '/reader/103', '.reader-access-page'], ['comments', '/books/1/comments', '#main'],
];
const devices = [['desktop', 1440, 900], ['mobile', 390, 844]];
const hash = data => createHash('sha256').update(data).digest('hex');
const sizes = source => ({ raw: Buffer.byteLength(source),
  gzip: gzipSync(source).length, brotli: brotliCompressSync(source).length });

function buildBundles() {
  const appearance = fs.readFileSync(manifest, 'utf8');
  const body = appearance.split('pub async fn newboo_stylesheet()')[1]
    .split('pub async fn appearance_script()')[0];
  const names = Array.from(body.matchAll(/include_str!\("\.\.\/\.\.\/assets\/([^"]+\.css)"\)/g), m => m[1]);
  assert(names.length >= 15 && new Set(names).size === names.length, 'unexpected stylesheet manifest');
  for (const name of dropped) assert(names.includes(name), 'missing exclusion ' + name);
  let offset = 0;
  const parts = names.map(name => {
    const source = fs.readFileSync(path.join(assetDir, name), 'utf8');
    const part = { name, source, start: offset, end: offset + source.length };
    offset = part.end + 1;
    return part;
  });
  return { parts, original: parts.map(p => p.source).join('\n'),
    candidate: parts.filter(p => !dropped.has(p.name)).map(p => p.source).join('\n') };
}

// Playwright coverage offsets are UTF-16 source indices, not transfer bytes.
function usedUnits(ranges, start, end) {
  return ranges.reduce((sum, range) =>
    sum + Math.max(0, Math.min(end, range.end) - Math.max(start, range.start)), 0);
}

function coverageAssets(entries) {
  const result = [];
  for (const entry of entries) {
    const url = new URL(entry.url, base);
    if (url.origin !== base || !url.pathname.startsWith('/assets/')) continue;
    if (typeof entry.text !== 'string') continue;
    result.push({ asset: url.pathname, units: entry.text.length,
      usedUnits: usedUnits(entry.ranges, 0, entry.text.length) });
  }
  return result.sort((a, b) => a.asset.localeCompare(b.asset));
}

async function checkpoint(page, label) {
  await page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  });
  // Only hashes leave this function; no DOM text, tokens or HTML in the report.
  const geometry = await page.evaluate(() => Array.from(document.querySelectorAll('*'), el => {
    const style = getComputedStyle(el);
    const rect = el.getBoundingClientRect();
    const props = ['display', 'visibility', 'position', 'overflowX', 'overflowY',
      'color', 'backgroundColor', 'backgroundImage', 'fontFamily', 'fontSize',
      'fontWeight', 'lineHeight', 'textAlign', 'whiteSpace', 'borderRadius',
      'borderTopWidth', 'borderTopColor', 'boxShadow', 'opacity', 'transform',
      'paddingTop', 'paddingRight', 'paddingBottom', 'paddingLeft',
      'marginTop', 'marginRight', 'marginBottom', 'marginLeft', 'gap'];
    const pseudo = name => {
      const s = getComputedStyle(el, name);
      return [s.content, s.display, s.color, s.backgroundColor, s.fontSize];
    };
    return [el.tagName, ...[rect.x, rect.y, rect.width, rect.height].map(n => Math.round(n * 64)),
      ...props.map(p => style[p]), pseudo('::before'), pseudo('::after')];
  }));
  const image = await page.screenshot({ animations: 'disabled', caret: 'hide' });
  return { label, elements: geometry.length, stylesSha256: hash(JSON.stringify(geometry)),
    viewportSha256: hash(image) };
}

async function openState(page, route, device) {
  if (route === 'free') {
    await page.locator('[data-free-toc] > summary').click();
    await page.waitForFunction(() => document.querySelectorAll('[data-free-toc-list] li').length >= 2);
    return 'toc-open';
  }
  if (route === 'home') {
    if (device === 'mobile') {
      await page.locator('.site-mobile-menu > summary').click();
      await page.locator('.site-mobile-nav a[href="/login"]').click();
    } else {
      await page.locator('.site-header__auth a[href="/login"]').click();
    }
    await page.locator('#tor-auth-dialog form[action="/login"]').waitFor();
    return 'auth-dialog';
  }
  return null;
}

async function sample(browser, bundles, route, device, scheme, variant) {
  const [name, width, height] = device;
  const context = await browser.newContext({ viewport: { width, height },
    deviceScaleFactor: 1, colorScheme: scheme, reducedMotion: 'reduce' });
  try {
    const page = await context.newPage();
    let served = 0;
    await page.route(base + '/assets/site-ui.css', async interception => {
      served++;
      const original = await interception.fetch();
      assert.equal(original.status(), 200);
      assert.equal(await original.text(), bundles.original, 'bundle differs from current source manifest');
      await interception.fulfill({ status: 200, contentType: 'text/css; charset=utf-8',
        body: variant === 'original' ? bundles.original : bundles.candidate });
    });
    await page.coverage.startCSSCoverage();
    await page.coverage.startJSCoverage();
    const response = await page.goto(base + route[1], { waitUntil: 'load', timeout: 20000 });
    assert.equal(response.status(), 200);
    await page.locator(route[2]).first().waitFor({ state: 'visible', timeout: 10000 });
    assert.equal(served, 1, 'expected one real CSS delivery');
    const states = [await checkpoint(page, 'initial')];
    const state = await openState(page, route[0], name);
    if (state) states.push(await checkpoint(page, state));
    const css = await page.coverage.stopCSSCoverage();
    const js = await page.coverage.stopJSCoverage();
    const bundle = css.find(entry => entry.url === base + '/assets/site-ui.css');
    assert(bundle && bundle.text === bundles[variant], 'missing CSS coverage or wrong variant');
    return { variant, states, css: coverageAssets(css), js: coverageAssets(js),
      originalParts: variant === 'original' ? bundles.parts.map(part => ({
        asset: part.name, units: part.source.length, usedUnits: usedUnits(bundle.ranges, part.start, part.end),
      })) : null };
  } finally { await context.close(); }
}

function compare(original, candidate) {
  assert.deepEqual(original.states.map(s => s.label), candidate.states.map(s => s.label));
  return original.states.map((state, index) => {
    const next = candidate.states[index];
    return { label: state.label, elementsMatch: state.elements === next.elements,
      stylesMatch: state.stylesSha256 === next.stylesSha256,
      viewportMatch: state.viewportSha256 === next.viewportSha256 };
  });
}

async function main() {
  const bundles = buildBundles();
  const report = { schema: 'tor.client-perf-assets.v1',
    sha: execFileSync('git', ['rev-parse', 'HEAD'], { encoding: 'utf8' }).trim(),
    omitted: [...dropped], original: sizes(bundles.original), candidate: sizes(bundles.candidate),
    note: 'Local body sizes and coverage; interception disables browser cache; no production timing claim.',
    pairs: [] };
  const browser = await chromium.launch({ headless: true });
  report.chromium = browser.version();
  try {
    for (const device of devices) for (const scheme of ['light', 'dark']) for (const route of routes) {
      // Alternate order to avoid a systematic first/second-arm bias.
      const variants = report.pairs.length % 2 ? ['candidate', 'original'] : ['original', 'candidate'];
      const samples = {};
      for (const variant of variants) samples[variant] = await sample(browser, bundles, route, device, scheme, variant);
      const parity = compare(samples.original, samples.candidate);
      report.pairs.push({ device: device[0], scheme, route: route[0], parity, ...samples });
    }
    report.complete = true;
    const checks = report.pairs.flatMap(pair => pair.parity);
    const omittedUsage = report.pairs.flatMap(pair => pair.original.originalParts
      .filter(part => dropped.has(part.asset) && part.usedUnits > 0)
      .map(part => ({ device: pair.device, scheme: pair.scheme, route: pair.route,
        asset: part.asset, usedUnits: part.usedUnits })));
    console.log('TOR_CLIENT_PERF_ASSETS ' + JSON.stringify({
      original: report.original, candidate: report.candidate, pairs: report.pairs.length,
      checkpoints: checks.length, elementMatches: checks.filter(c => c.elementsMatch).length,
      styleMatches: checks.filter(c => c.stylesMatch).length,
      viewportMatches: checks.filter(c => c.viewportMatch).length, omittedUsage,
      differences: report.pairs.flatMap(pair => pair.parity.filter(c =>
        !c.elementsMatch || !c.stylesMatch || !c.viewportMatch).map(c => ({
        device: pair.device, scheme: pair.scheme, route: pair.route, ...c }))),
    }));
    // Differences are experimental evidence, not a reason to alter the accepted
    // visual contract or fail all production CI. Missing evidence does fail.
  } finally {
    writeReport(process.env.TOR_CLIENT_PERF_DIR || 'client-perf-report', 'assets-ab.json', report);
    await browser.close();
  }
}

if (require.main === module) main().catch(error => { console.error(error.message); process.exitCode = 1; });
module.exports = { buildBundles, usedUnits, compare };
