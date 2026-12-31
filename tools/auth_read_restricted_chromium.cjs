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
  for (const id of [config.book, config.open, config.restricted, config.paid]) {
    assert.ok(Number.isSafeInteger(id) && id > 0);
  }
  const base = site.origin;
  const target = base + '/reader/' + config.restricted;
  const source = '/api/v1/chapters/' + config.restricted + '/free-source';
  const marker = 'FREE_TAIL_0011_END';
  const browser = await chromium.launch({ headless: true });
  try {
    for (const [width, javascript] of [[1440, true], [390, true], [390, false], [1440, false]]) {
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
        const loginFrom = async (cta, next) => {
          await cta.press('Enter');
          const form = javascript
            ? page.locator('#tor-auth-dialog form[action="/login"]')
            : page.locator('form[action="/login"]');
          await form.waitFor({ state: 'visible' });
          if (javascript) {
            assert.equal(page.url(), base + next);
          } else {
            assert.equal(new URL(page.url()).searchParams.get('next'),
              next);
          }
          await form.locator('[name="email"]').fill('auth-read-matrix-reader@example.test');
          await form.locator('[name="password"]').fill('AuthReadMatrix2026');
          const [login] = await Promise.all([
            page.waitForResponse(r => r.request().method() === 'POST'
              && new URL(r.url()).pathname === '/login'),
            form.locator('button[type="submit"]').click(),
          ]);
          assert.equal(login.status(), javascript ? 204 : 303);
          await page.waitForURL(base + next);
        };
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
        const book = '/books/' + config.book;
        const canonical = 'https://pandaolate.ru' + book;
        const sitemap = await context.request.get(base + '/sitemaps/books/0');
        assert.equal(sitemap.status(), 200);
        const locations = [...(await sitemap.text()).matchAll(/<loc>([^<]+)<\/loc>/g)];
        assert.deepEqual(locations.map(match => match[1]), [canonical]);
        const card = await page.goto(base + book);
        assert.equal(card.status(), 200);
        assert.equal(await page.locator('link[rel="canonical"]').getAttribute('href'), canonical);
        assert.equal(await page.locator('meta[name="robots"]').getAttribute('content'), 'index,follow');
        const openURL = base + '/reader/' + config.open;
        const first = page.locator('a[href="/reader/' + config.open + '"]').first();
        const [opened] = await Promise.all([
          page.waitForResponse(r => r.url() === openURL && r.request().isNavigationRequest()),
          first.press('Enter'),
        ]);
        await page.waitForURL(openURL);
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

        if (javascript && width === 1440) {
          stage = mode + ' guest reader settings';
          await require('./reader_surface_contract.cjs')(page, 'excerpt');
          assert.equal(await page.locator('[data-free-progress-chapter],[data-free-s3-chapter]').count(), 0);
        }
        stage = mode + ' real login from preview';
        await loginFrom(cta, '/reader/' + config.restricted);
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
          const fallback = page.locator('#chapter-text [role="status"]')
            .getByRole('link', { name: 'Открыть текст без JavaScript', exact: true });
          assert.equal(await fallback.isVisible(), true);
          assert.equal(await fallback.getAttribute('href'), source);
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

        stage = mode + ' return to book before logout';
        assert.equal(await page.locator('.site-header,.site-footer').count(), 0);
        const back = page.locator('.reader-topbar__back');
        assert.equal(await back.getAttribute('href'), book);
        await back.click();
        await page.waitForURL(base + book);
        stage = mode + ' actual logout';
        await page.locator('.site-account-menu__trigger').click();
        const logout = page.locator('#tor-account-menu form[action="/logout"] button');
        assert.equal(await logout.isVisible(), true);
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
        stage = mode + ' guest book follow';
        await page.goto(base + book);
        const entry = page.getByRole('link', {name:'Следить за книгой', exact:true});
        assert.equal(await entry.getAttribute('href'), '/login?next=' + book);
        await loginFrom(entry, book);
        stage = mode + ' explicit follow after return';
        const follow = page.getByRole('button', {name:'Следить за книгой', exact:true});
        const undo = page.getByRole('button', {name:'Отписаться от книги', exact:true});
        await follow.waitFor({state:'visible'});
        assert.equal(page.url(), base + book);
        assert.equal(await undo.count(), 0);
        for (const [action, control, result] of [['follow',follow,undo], ['unfollow',undo,follow]]) {
          stage = mode + ' ' + action;
          const [saved] = await Promise.all([
            page.waitForResponse(r => r.request().method() === 'POST'
              && r.url() === base + '/me' + book + '/' + action),
            control.press('Enter'),
          ]);
          assert.equal(saved.status(), 303);
          await result.waitFor({state:'visible'});
          await page.reload();
          assert.ok(await result.isVisible());
          assert.equal(page.url(), base + book);
        }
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
