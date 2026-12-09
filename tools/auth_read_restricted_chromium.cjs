'use strict';
// Disposable synthetic account from the AUTH-READ matrix, not production credentials.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const { chromium } = require('playwright');
let stage = 'configuration';

(async () => {
  const config = JSON.parse(fs.readFileSync(0, 'utf8'));
  const site = new URL(config.origin);
  assert.equal(site.protocol, 'http:');
  assert.equal(site.hostname, '127.0.0.1');
  for (const id of [config.open, config.restricted, config.paid]) {
    assert.ok(Number.isSafeInteger(id) && id > 0);
  }
  const base = site.origin;
  const target = base + '/reader/' + config.restricted;
  const source = '/api/v1/chapters/' + config.restricted + '/free-source';
  const marker = 'FREE_TAIL_0011_END';
  const browser = await chromium.launch({ headless: true });
  try {
    for (const [width, javascript] of [[1440, true], [390, true], [390, false]]) {
      const mode = width + '/' + (javascript ? 'js' : 'native');
      const context = await browser.newContext({
        viewport: { width, height: 900 },
        javaScriptEnabled: javascript,
        serviceWorkers: 'block',
      });
      const external = [];
      // A protected source must never leave the loopback site. Block any
      // external request instead of issuing it, including accidental S3 URLs.
      await context.route('**/*', route => {
        if (new URL(route.request().url()).origin !== base) {
          external.push(route.request().resourceType());
          return route.abort();
        }
        return route.continue();
      });
      try {
        const page = await context.newPage();
        page.setDefaultTimeout(15000);
        const assertPreview = async () => {
          const response = await page.goto(target);
          assert.equal(response.status(), 200);
          assert.equal(response.headers()['x-robots-tag'], 'noindex, nofollow');
          assert.match(response.headers()['cache-control'], /no-store/);
          const preview = page.locator('article[aria-label="Ознакомительный фрагмент"]');
          assert.equal(await preview.isVisible(), true);
          assert.ok((await preview.innerText()).includes('Visible beginning'));
          assert.ok(!(await response.text()).includes(marker));
          assert.ok(!(await page.content()).includes(marker));
          assert.equal(await page.locator('[data-free-s3-chapter]').count(), 0);
          assert.equal(await page.locator('link[rel="canonical"]').count(), 0);
          assert.equal((await context.request.get(base + source)).status(), 404);
        };

        stage = mode + ' canonical open chapter';
        const opened = await page.goto(base + '/reader/' + config.open);
        assert.equal(opened.status(), 200);
        assert.equal(opened.headers()['x-robots-tag'], 'index,follow');
        assert.ok((await opened.text()).includes('FREE_TAIL_0001_END'));
        assert.equal(await page.locator('link[rel="canonical"]').getAttribute('href'),
          'https://pandaolate.ru/reader/' + config.open);

        stage = mode + ' paid paywall';
        const paywall = await page.goto(base + '/reader/' + config.paid);
        assert.equal(paywall.status(), 200);
        assert.equal(paywall.headers()['x-robots-tag'], 'noindex, nofollow');
        assert.ok(!(await paywall.text()).includes('PAID_PRIVATE_MARKER'));

        stage = mode + ' guest preview';
        await assertPreview();
        const cta = page.locator('a[href="/login?next=/reader/' + config.restricted + '"]');
        assert.equal(await cta.isVisible(), true);
        const box = await cta.boundingBox();
        assert.ok(box && box.x >= 0 && box.x + box.width <= width + 1);

        stage = mode + ' real login from preview';
        await cta.click();
        const form = javascript
          ? page.locator('#tor-auth-dialog form[action="/login"]')
          : page.locator('form[action="/login"]');
        await form.waitFor({ state: 'visible' });
        if (javascript) {
          assert.equal(page.url(), target);
        } else {
          assert.equal(new URL(page.url()).searchParams.get('next'),
            '/reader/' + config.restricted);
        }
        await form.locator('[name="email"]').fill('auth-read-matrix-reader@example.test');
        await form.locator('[name="password"]').fill('AuthReadMatrix2026');
        const [login] = await Promise.all([
          page.waitForResponse(r => r.request().method() === 'POST'
            && new URL(r.url()).pathname === '/login'),
          form.locator('button[type="submit"]').click(),
        ]);
        assert.equal(login.status(), javascript ? 204 : 303);
        await page.waitForURL(target);
        await page.locator('#chapter-text[data-free-same-origin="1"]').waitFor();
        assert.equal(await page.locator('#tor-auth-dialog').count(), 0);
        const shell = await context.request.get(target);
        assert.equal(shell.status(), 200);
        assert.equal(shell.headers()['x-robots-tag'], 'noindex, nofollow');
        assert.ok(!(await shell.text()).includes(marker), 'protected source must not be inline');

        stage = mode + ' full text';
        if (javascript) {
          await page.locator('#chapter-text').filter({ hasText: marker }).waitFor();
        } else {
          const fallback = page.locator('noscript a[href="' + source + '"]');
          assert.equal(await fallback.isVisible(), true);
          const [plain] = await Promise.all([
            page.waitForResponse(r => r.url() === base + source),
            fallback.click(),
          ]);
          assert.equal(plain.status(), 200);
          assert.match(plain.headers()['cache-control'], /no-store/);
          assert.equal(plain.headers()['x-robots-tag'], 'noindex, nofollow');
          assert.ok((await plain.text()).includes(marker));
          await page.goto(target);
        }
        const direct = await context.request.get(base + source, { maxRedirects: 0 });
        assert.equal(direct.status(), 200);
        assert.equal(direct.headers()['location'], undefined);
        assert.ok((await direct.text()).includes(marker));

        stage = mode + ' actual logout';
        if (width <= 640) await page.locator('.site-mobile-menu__trigger').click();
        const logout = width <= 640
          ? page.locator('.site-mobile-nav form[action="/logout"] button')
          : page.locator('.site-header__auth form[action="/logout"] button');
        const [loggedOut] = await Promise.all([
          page.waitForResponse(r => r.request().method() === 'POST'
            && new URL(r.url()).pathname === '/logout'),
          logout.click(),
        ]);
        assert.equal(loggedOut.status(), 303);
        await page.waitForURL(base + '/login');
        assert.ok(!(await context.cookies(base)).some(c => c.name === 'tor-dev-session'));
        stage = mode + ' preview after logout';
        await assertPreview();
        assert.deepEqual(external, [], 'no external source or other request permitted');
      } finally {
        await context.close();
      }
    }
  } finally {
    await browser.close();
  }
  console.log('AUTH_READ_RESTRICTED_CHROMIUM_PASS');
})().catch(() => {
  // Never print Playwright form fill arguments, browser session cookies,
  // source URLs, or raw HTTP bodies in CI diagnostics.
  console.error('AUTH_READ_RESTRICTED_CHROMIUM_FAILED stage=' + stage);
  process.exitCode = 1;
});
