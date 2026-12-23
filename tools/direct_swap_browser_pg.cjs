// S037: real SSR forms against the Rust test server and disposable PostgreSQL.
const assert = require('node:assert/strict');
const { chromium } = require('playwright');
const { openAccountNavigation } = require('./workspace_navigation.cjs');

(async () => {
  const origin = 'http://127.0.0.1:3098';
  const width = Number(process.env.SWAP_TEST_WIDTH);
  assert.ok([390, 1440].includes(width));
  const browser = await chromium.launch({ headless: true });
  try {
    const context = await browser.newContext({ viewport: { width, height: 900 } });
    await context.addCookies([
      { name: 'tor-dev-session', value: process.env.SWAP_TEST_SESSION, url: origin },
      { name: 'tor-dev-csrf', value: process.env.SWAP_TEST_CSRF, url: origin },
    ]);
    const page = await context.newPage();
    page.setDefaultTimeout(15000);
    assert.equal((await page.goto(`${origin}/me`)).status(), 200);
    const navigation = await openAccountNavigation(page);
    await navigation.getByRole('link', { name: 'Обмен глав', exact: true }).click();
    await page.waitForURL(`${origin}/me/refunds/swap`);
    const choice = page.getByLabel('Вариант обмена');
    await choice.selectOption(process.env.SWAP_TEST_CHOICE);
    assert.ok((await choice.locator('option:checked').innerText()).length >= 150,
      'real PostgreSQL fixture must contain a long option label');
    // Check the initial choice, not only the short confirmation page.
    for (const scheme of ['light', 'dark']) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const viewportWidth of [320, 390, 768, 1440]) {
        await page.setViewportSize({ width: viewportWidth, height: 900 });
        const metrics = await page.evaluate(() => {
          const card = document.querySelector('.auth-card');
          const form = card.querySelector('form');
          const select = form.querySelector('#choice');
          const button = form.querySelector('button[type=submit]');
          const bounds = card.getBoundingClientRect();
          const style = getComputedStyle(card);
          const left = bounds.left + parseFloat(style.borderLeftWidth) + parseFloat(style.paddingLeft);
          const right = bounds.right - parseFloat(style.borderRightWidth) - parseFloat(style.paddingRight);
          const fits = node => {
            const rect = node.getBoundingClientRect();
            return rect.width > 0 && rect.left >= left - 1 && rect.right <= right + 1
              && rect.height >= 40;
          };
          return {
            viewport: document.documentElement.clientWidth,
            document: document.documentElement.scrollWidth,
            formWidth: form.clientWidth, formScroll: form.scrollWidth,
            selectFits: fits(select), buttonFits: fits(button),
            selectFont: parseFloat(getComputedStyle(select).fontSize)
          };
        });
        const context = scheme + ' ' + viewportWidth + ': ' + JSON.stringify(metrics);
        assert.ok(metrics.document <= metrics.viewport + 1, 'document overflow ' + context);
        assert.ok(metrics.formScroll <= metrics.formWidth + 1, 'form overflow ' + context);
        assert.ok(metrics.selectFits && metrics.buttonFits, 'control outside card ' + context);
        assert.equal(metrics.selectFont, 16, 'shared input typography ' + context);
      }
    }
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ colorScheme: 'light' });
    await require('./enot_special_get_audit.cjs')(page,'/me/refunds/swap','/me/refunds/swap',width,900);
    const preview = page.waitForResponse(r => r.url().endsWith('/me/refunds/swap') && r.request().method() === 'POST');
    await page.getByRole('button', { name: 'Проверить обмен и сумму' }).click();
    assert.equal((await preview).status(), 200);
    await page.getByRole('button', { name: 'Подтвердить обмен' }).waitFor();
    assert.match(await page.getByRole('status').innerText(), /Доплата 1,50/);
    const fields = await page.locator('form[action="/me/refunds/swap"]').evaluate(form =>
      Array.from(new FormData(form).entries()));
    const confirmation = new URLSearchParams(fields).toString();
    assert.equal(new URLSearchParams(confirmation).get('step'), 'commit');
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), 'no horizontal overflow');
    const commit = page.waitForResponse(r => r.url().endsWith('/me/refunds/swap') && r.request().method() === 'POST');
    await page.getByRole('button', { name: 'Подтвердить обмен' }).click();
    const response = await commit;
    assert.equal(response.status(), 200);
    assert.equal(response.headers()['cache-control'], 'no-store');
    await page.getByText(/Глава обменена/).waitFor();
    const library = page.locator('.auth-card a[href="/me/purchases"]');
    assert.equal(await library.count(), 1);
    assert.equal(await library.innerText(), 'Мои приобретения');
    assert.match(await page.getByRole('status').innerText(), /5,50/);
    assert.ok(!(await page.content()).includes('Закрытая глава'), 'no paid text in receipt');
    // stdout is consumed by Rust for the exact replay; never log session cookies.
    process.stdout.write(confirmation);
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
