const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
const { chromium } = require('playwright');
const browserCoverage = require('./global_browser_coverage.cjs');
const fs = require('node:fs');
const path = require('node:path');
const { assertShellGeometry, assertStableVerticalScroll } = require('./shared_shell_geometry.cjs');
(async () => {
  const browser = await chromium.launch({ headless: true, ignoreDefaultArgs: ['--hide-scrollbars'] });
  const out = process.env.TOR_SCREENSHOT_DIR || 'screenshots';
  fs.mkdirSync(out, { recursive: true });
  try {
    for (const [name, width, height] of [['desktop', 1440, 900], ['wide', 1920, 900], ['mobile', 390, 844]]) {
      const page = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: 1 });
      await browserCoverage.start(page);
      let previousShell;
      for (const [label, url, shell] of [
        ['home','/','.home-hero > .container'],
        ['catalog','/catalog','.catalog-v5 > .container'],
        ['book','/books/1','.book-detail-page__container'],
        ['login','/login',null],
      ]) {
        const response = await page.goto('http://127.0.0.1:3099' + url, { waitUntil: 'networkidle' });
        if (!response || response.status() !== 200) throw new Error(name + ': ' + url + ' HTTP != 200');
        if (!(await page.locator('h1').isVisible())) throw new Error(name + ': ' + url + ' missing visible h1');
        if (!(await page.locator('.site-logo').isVisible())) throw new Error(name + ': missing NEwBOO brand logo');
        if (!(await page.locator('link[href="/assets/site-ui.css"]').count())) throw new Error(name + ': missing NEwBOO design CSS');
        const dims = await page.evaluate(() => ({
          scroll: document.documentElement.scrollWidth,
          viewport: document.documentElement.clientWidth,
        }));
        if (dims.scroll > dims.viewport + 1) throw new Error(name + ': ' + url + ' horizontal overflow: ' + JSON.stringify(dims));
        previousShell = await assertShellGeometry(page, name + ': ' + url, shell, previousShell);
        if (label === 'login' && name !== 'mobile') await assertStableVerticalScroll(page, name);
        await require('./ui_shell_audit.cjs').measureRegisteredScreen(page,
          label === 'book' ? 'GET /books/{id}' : 'GET ' + url);
        // The demo /login is the disabled-accounts notice. Only the PG journey
        // produces the active login page named in viewport-captures.tsv.
        const captureLabel = label === 'login' ? 'login-inactive' : label;
        if (manualVisualReviewEnabled()) await page.screenshot({ path: path.join(out, name + '-' + captureLabel + '.png'), fullPage: true });
      }
      if (name === 'mobile') {
        await page.goto('http://127.0.0.1:3099/catalog');
        await page.locator('summary.site-mobile-menu__trigger').click();
        if (!(await page.locator('.site-mobile-menu__panel').getByRole('link', { name: 'Каталог', exact: true }).isVisible()))
          throw new Error('NEwBOO mobile navigation hidden');
        await page.locator('summary.site-mobile-menu__trigger').click();
      }
      // ERROR-QA: actual browser navigation through the normal HTTP boundary.
      for (const theme of ['light', 'dark']) {
        await page.context().addCookies([{
          name: 'tor-ui-theme-v1', value: theme, url: 'http://127.0.0.1:3099'
        }]);
        for (const [label, url, code] of [
          ['unknown', '/error-fixture-not-a-route', 404],
          ['missing-book', '/books/0', 404],
          ['book-404', '/books/3', 404],
          ['chapter-404', '/reader/1', 404],
          ['catalog-400', '/catalog?page=0', 400],
        ]) {
          const response = await page.goto('http://127.0.0.1:3099' + url);
          const card = page.locator('.not-found-card');
          if (response.status() !== code || !await card.isVisible() ||
              (await card.locator('.not-found-card__code').textContent()).trim() !== String(code) ||
              !await card.getByRole('link', {name:'Обратиться в поддержку'}).isVisible() ||
              response.headers()['cache-control'] !== 'no-store') {
            throw new Error('ERROR-QA ' + label + ' ' + name + ' ' + theme);
          }
          if (await page.evaluate(() => document.documentElement.scrollWidth >
              document.documentElement.clientWidth + 1)) throw new Error('ERROR-QA overflow ' + label);
          if (manualVisualReviewEnabled()) await page.screenshot({path:path.join(out, 'error-' + label + '-' + name + '-' + theme + '.png'),fullPage:true});
        }
      }
      await browserCoverage.stop(page);
      await page.close();
    }
    const page = await browser.newPage();
    await browserCoverage.start(page);
    const css = await page.request.get('http://127.0.0.1:3099/assets/site-ui.css');
    if (!css.ok() || !(await css.text()).includes('--primary-color: #4f46e5'))
      throw new Error('NEwBOO design tokens not served');
    const logo = await page.request.get('http://127.0.0.1:3099/assets/brand/pandaolate-header.png');
    if (!logo.ok() || !(logo.headers()['content-type'] || '').includes('image/png'))
      throw new Error('NEwBOO original brand logo not served');
    await page.goto('http://127.0.0.1:3099/catalog');
    if (await page.getByText('Закрытый черновик').count()) throw new Error('Draft leaked');
    await browserCoverage.stop(page);
    await page.close();
    await require('./shared_controls_visual.cjs').checkSharedControls(
      browser, 'http://127.0.0.1:3099', out
    );
    // UI-01 must run against the real demo server, not merely exist in CI source.
    const { spawnSync } = require('node:child_process');
    const result = spawnSync(process.execPath,
      [path.join(__dirname, 'tor_appearance_browser_smoke.cjs')],
      { stdio: 'inherit', env: process.env });
    if (result.error) throw result.error;
    if (result.status !== 0) throw new Error('UI-01 Chromium appearance acceptance failed');
    console.log('Visual smoke PASS: desktop + mobile, no horizontal overflow');
  } finally {
    await browserCoverage.stopBrowser(browser);
    await browser.close();
  }
})().catch(err => { console.error(err); process.exitCode = 1; });
