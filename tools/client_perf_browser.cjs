'use strict';
// H-02/H-05/H-11: report-only client baseline on the real disposable PG server.
const assert = require('node:assert/strict');
const { chromium } = require('playwright');
const { attachPageProbe, processSnapshot, writeReport } = require('./client_perf_metrics.cjs');
const { execFileSync } = require('node:child_process');

const base = 'http://127.0.0.1:3098';
const out = process.env.TOR_CLIENT_PERF_DIR || 'client-perf-report';
const extended = process.env.TOR_CLIENT_PERF_PROFILE === 'extended';
const soakMs = Number(process.env.TOR_CLIENT_PERF_SOAK_MS || 0);
assert(Number.isInteger(soakMs) && soakMs >= 0 && soakMs <= 3600000);
const routes = [
  ['home', '/', '#main'], ['catalog', '/catalog', '#main'],
  ['book', '/books/1', '.book-hero-card'], ['free', '/reader/101', '#chapter-text'],
  ['paywall', '/reader/103', '.reader-access-page'],
  ['comments', '/books/1/comments', '#main'],
];
const devices = [['desktop', 1440, 900], ['mobile', 390, 844]];
const viewport = (width, height) => ({ viewport: { width, height }, deviceScaleFactor: 1 });
const settle = page => page.waitForTimeout(250);

async function navigate(page, probe, route) {
  probe.resetNetwork();
  const response = await page.goto(base + route[1], { waitUntil: 'load', timeout: 20000 });
  assert.equal(response.status(), 200, route[0] + ' fixture HTTP');
  await page.locator(route[2]).first().waitFor({ state: 'visible', timeout: 10000 });
  await settle(page);
}

async function routeSamples(browser, report) {
  for (const [device, width, height] of devices) {
    for (const route of routes) {
      for (let iteration = 0; iteration < (extended ? 5 : 2); iteration++) {
        const context = await browser.newContext(viewport(width, height));
        try {
          const page = await context.newPage();
          const probe = await attachPageProbe(page);
          await navigate(page, probe, route);
          report.routes.push({ device, route: route[0], iteration,
            cold: await probe.snapshot('new-context'),
            warm: await (async () => {
              await navigate(page, probe, route);
              return probe.snapshot('same-context-repeat');
            })() });
        } finally { await context.close(); }
      }
    }
  }
}

async function lifecycle(browser, browserSession, report) {
  const context = await browser.newContext(viewport(1440, 900));
  try {
    const page = await context.newPage();
    const probe = await attachPageProbe(page);
    const free = routes[3], book = routes[2];
    await navigate(page, probe, free);
    report.lifecycle.push(await probe.snapshot('initial', { gc: true }));
    const cycles = extended ? 100 : 10;
    for (let index = 1; index <= cycles; index++) {
      await navigate(page, probe, book);
      await navigate(page, probe, free);
      if (index % 10 === 0) {
        report.lifecycle.push(await probe.snapshot('cycle-' + index, { gc: true }));
      }
    }
    // Exercise real TOC and scroll interaction; fixture contains two public entries.
    await page.locator('[data-free-toc] > summary').click();
    await page.waitForFunction(() => document.querySelectorAll('[data-free-toc-list] li').length >= 2);
    report.lifecycle.push(await probe.snapshot('toc-open'));
    await page.locator('[data-free-toc-close]').click();
    await page.mouse.wheel(0, 600);
    await settle(page);
    report.lifecycle.push(await probe.snapshot('toc-closed-scroll'));
    report.lifecycleProcesses = await processSnapshot(browserSession);
  } finally { await context.close(); }
}

async function tabs(browser, browserSession, report) {
  const context = await browser.newContext(viewport(1440, 900));
  try {
    const pages = [];
    for (const count of (extended ? [1, 5, 10, 20] : [1, 5])) {
      while (pages.length < count) {
        const page = await context.newPage();
        const probe = await attachPageProbe(page);
        await navigate(page, probe, routes[3]);
        pages.push({ page, probe });
      }
      report.tabs.push({ count, processes: await processSnapshot(browserSession),
        activeSample: await pages[pages.length - 1].probe.snapshot('last-opened') });
    }
    if (soakMs > 0) {
      const first = pages[0];
      const last = pages[pages.length - 1];
      await last.page.bringToFront();
      const started = Date.now();
      while (Date.now() - started < soakMs) {
        await last.page.waitForTimeout(Math.min(60000, Math.max(1, soakMs - (Date.now() - started))));
        report.soak.push({ elapsedMs: Date.now() - started,
          first: await first.probe.snapshot('first-opened'),
          last: await last.probe.snapshot('foreground-candidate'),
          processes: await processSnapshot(browserSession) });
      }
    }
    for (const { page } of pages.slice(1)) await page.close();
    await settle(pages[0].page);
    report.tabs.push({ count: 1, afterClosing: true, processes: await processSnapshot(browserSession),
      activeSample: await pages[0].probe.snapshot('after-closing-tabs', { gc: true }) });
  } finally { await context.close(); }
}

async function main() {
  const browser = await chromium.launch({ headless: true });
  const report = { schema: 'tor.client-perf.v1', sha: execFileSync('git', ['rev-parse', 'HEAD'],
    { encoding: 'utf8' }).trim(), chromium: browser.version(), profile: extended ? 'extended' : 'ci',
    platform: process.platform, fixture: 'real-pg-reader-small', settleMs: 250,
    routes: [], lifecycle: [], tabs: [], soak: [] };
  try {
    const session = await browser.newBrowserCDPSession();
    report.emptyBrowser = await processSnapshot(session);
    await routeSamples(browser, report);
    await lifecycle(browser, session, report);
    await tabs(browser, session, report);
    report.complete = true;
    console.log('TOR_CLIENT_PERF ' + JSON.stringify({
      profile: report.profile, routes: report.routes.length,
      lifecycle: report.lifecycle.length, tabs: report.tabs.length,
      examples: report.routes.filter(sample => sample.iteration === 0).map(sample => ({
        device: sample.device, route: sample.route,
        cold: { heap: sample.cold.heap.usedSize, nodes: sample.cold.dom.nodes, bytes: sample.cold.network.cdpEncodedBytes },
        warm: { heap: sample.warm.heap.usedSize, nodes: sample.warm.dom.nodes, bytes: sample.warm.network.cdpEncodedBytes },
      })),
    }));
  } finally {
    writeReport(out, 'baseline.json', report);
    await browser.close();
  }
}
main().catch(error => { console.error(error.message); process.exitCode = 1; });
