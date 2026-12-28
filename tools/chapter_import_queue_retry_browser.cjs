'use strict';
// H-09: only the disposable loopback PG/source-store acceptance fixture.
const assert = require('node:assert/strict');
const { chromium } = require('playwright');

(async () => {
  const origin = new URL(process.env.TOR_IMPORT_RETRY_ORIGIN);
  const book = process.env.TOR_IMPORT_RETRY_BOOK;
  assert.equal(origin.protocol, 'http:');
  assert.equal(origin.hostname, '127.0.0.1');
  assert.ok(origin.port && /^[1-9]\d*$/.test(book));
  const pagePath = '/me/books/' + book + '/chapters/import';
  const queueUrl = origin.origin + pagePath + '-queue';
  const browser = await chromium.launch({ headless: true });
  try {
    const context = await browser.newContext({ viewport: { width: 390, height: 844 } });
    await context.addCookies([{
      url: origin.origin,
      name: 'tor-dev-session',
      value: process.env.TOR_IMPORT_RETRY_SESSION,
      httpOnly: true,
    }]);
    const page = await context.newPage();
    page.setDefaultTimeout(10000);
    let first = null;
    let replayed = false;
    let sync = false;
    await page.route(origin.origin + pagePath + '-confirm', route => {
      sync = true;
      return route.abort('failed');
    });
    await page.route(queueUrl, async route => {
      const reply = await route.fetch({ maxRetries: 0 });
      assert.equal(reply.status(), 200);
      const body = await reply.json();
      const request = route.request().postDataJSON();
      assert.ok(Number.isSafeInteger(body.job_id) && body.job_id > 0);
      if (!first) {
        first = { id: body.job_id, key: request.command_key, fingerprint: request.fingerprint };
        return route.abort('failed');
      }
      assert.equal(body.job_id, first.id);
      // Do not leak credentials or full request details in an assertion diff.
      assert.ok(first.key && first.key === request.command_key);
      assert.ok(first.fingerprint && first.fingerprint === request.fingerprint);
      replayed = true;
      return route.fulfill({ response: reply });
    });
    const main = await page.goto(origin.origin + pagePath, { timeout: 10000 });
    assert.equal(main.status(), 200);
    await page.locator('#chapter-import-file').setInputFiles({
      name: 'queue-retry.txt', mimeType: 'text/plain',
      buffer: Buffer.from('Глава 1: Первый\nЗакрытый тест\n\nГлава 2: Второй\nЕщё текст', 'utf8'),
    });
    await page.locator('#chapter-import-preview').click();
    const confirm = page.locator('#chapter-import-confirm');
    await confirm.click();
    await page.getByText('Не обновляйте страницу:', { exact: false }).waitFor();
    assert.ok(first && !(await confirm.isDisabled()));
    await confirm.click();
    await page.waitForURL(origin.origin + pagePath + '?job=' + first.id);
    assert.ok(replayed && !sync);
  } finally {
    await browser.close();
  }
})().catch(() => {
  console.error('queued import browser replay failed');
  process.exitCode = 1;
});
