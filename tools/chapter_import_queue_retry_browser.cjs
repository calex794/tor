'use strict';
// H-09/S023: real default TXT page, real PG queue and private test store.
// Lose the finish response and reload. The exact persisted command must
// recover the queued job without reselecting or retransmitting the file.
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
    page.setDefaultTimeout(15000);
    let first = null, command = null, fingerprint = null;
    let begins = 0, parts = 0, finishes = 0, probes = 0, legacy = false;
    await page.route(origin.origin + pagePath + '-confirm', route => {
      legacy = true; return route.abort('failed');
    });
    await page.route(origin.origin + pagePath + '-preview', route => {
      legacy = true; return route.abort('failed');
    });
    await page.route(queueUrl, route => {
      legacy = true; return route.abort('failed');
    });
    await page.route(queueUrl + '?**', async route => {
      const request = route.request();
      const action = new URL(request.url()).searchParams.get('upload');
      const key = request.headers()['x-import-command'];
      assert.ok(key && /^[A-Za-z0-9_-]{43}$/.test(key));
      command ??= key;
      assert.ok(command === key,'command changed');
      if (action === 'begin') {
        begins++;
        fingerprint = request.postDataJSON().fingerprint;
        assert.match(fingerprint,/^[a-f0-9]{64}$/);
      } else if (action === 'part') {
        parts++;
        assert.equal(request.headers()['content-type'],'application/octet-stream');
      }
      const reply = await route.fetch({maxRetries:0});
      assert.equal(reply.status(),200);
      const body = await reply.json();
      if (action === 'finish') {
        finishes++;
        assert.ok(Number.isSafeInteger(body.job_id) && body.job_id>0);
        first=body.job_id;
        return route.abort('failed');
      }
      if (action === 'probe') {
        probes++;
        assert.equal(request.postDataBuffer()?.length || 0,0);
        assert.equal(body.job_id,first);
        assert.equal(body.status,'queued');
      }
      return route.fulfill({response:reply});
    });
    const main = await page.goto(origin.origin + pagePath, { timeout: 10000 });
    assert.equal(main.status(),200);
    await page.waitForFunction(()=>!document.getElementById('chapter-import-file').disabled);
    assert.equal(await page.locator('#chapter-import').getAttribute('data-local-preview'),'true');
    await page.locator('#chapter-import-file').setInputFiles({
      name:'queue-retry.txt',mimeType:'text/plain',
      buffer:Buffer.from('Глава 1: Первый\nЗакрытый тест\n\nГлава 2: Второй\nЕщё текст','utf8'),
    });
    await page.locator('#chapter-import-preview').click();
    const confirm=page.locator('#chapter-import-confirm');
    await page.locator('#import-local-editor').waitFor({state:'visible'});
    assert.equal(begins+parts+finishes+probes,0);
    await confirm.click();
    await page.getByText('Повторите подтверждение с тем же ключом', {exact:false}).waitFor();
    assert.ok(first && await confirm.isEnabled());
    await page.reload();
    await page.waitForURL(origin.origin+pagePath+'?job='+first);
    assert.ok(!legacy && fingerprint);
    assert.equal(begins,1);
    assert.equal(parts,1);
    assert.equal(finishes,1);
    assert.equal(probes,1);
    assert.equal(await page.locator('#chapter-import-file').isDisabled(),true);
  } finally {
    await browser.close();
  }
})().catch(error => {
  console.error('queued TXT import browser recovery failed:',error.message);
  process.exitCode = 1;
});
