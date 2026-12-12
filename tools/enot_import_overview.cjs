'use strict';
// S059 / ENOT-05. The disposable candidate process owns both the real worker
// and the overview. Credentials are synthetic and passed only through stdin.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const { chromium } = require('playwright');
let stage = 'configuration';

(async () => {
  const { origin, password, waiting } = JSON.parse(fs.readFileSync(0, 'utf8'));
  assert.match(origin, /^http:\/\/127\.0\.0\.1:[1-9][0-9]{0,4}$/);
  assert.equal(new URL(origin).origin, origin);
  assert.equal(typeof waiting, 'boolean');
  assert.ok(typeof password === 'string' && password.length >= 32);
  const url = origin + '/ops/overview';
  const browser = await chromium.launch({ headless:true });
  try {
    stage = 'guest';
    const guest = await browser.newContext();
    const denied = await guest.request.get(url, { maxRedirects:0 });
    assert.equal(denied.status(), 401);
    assert.equal(denied.headers()['cache-control'], 'no-store');
    await guest.close();
    const context = await browser.newContext({
      httpCredentials: { origin, username:'operator', password }, serviceWorkers:'block',
    });
    await context.route('**/*', route =>
      new URL(route.request().url()).origin === origin ? route.continue() : route.abort());
    const page = await context.newPage();
    page.setDefaultTimeout(5000);
    for (const width of [1440, 390]) {
      stage = width + ' overview';
      await page.setViewportSize({ width, height:900 });
      const response = await page.goto(url);
      assert.equal(response.status(), 200);
      assert.equal(page.url(), url);
      assert.equal(response.headers()['cache-control'], 'no-store');
      const row = page.locator('section[aria-labelledby="worker-readiness"] [data-worker="import"]');
      assert.ok(await row.isVisible());
      const text = await row.innerText();
      assert.ok(text.includes('Запущен в текущем процессе'));
      assert.ok(!text.includes('перезапустите TOR'));
      assert.ok(!text.includes(password));
      stage = width + ' last successful import';
      const progress = row.locator('dt').filter({ hasText:'Последний цикл с продвижением' });
      const elapsed = await progress.evaluate(node => node.nextElementSibling.innerText);
      const seconds = /^(\d+) с назад$/.exec(elapsed);
      assert.ok(seconds && Number(seconds[1]) < 60);
      stage = width + ' queue age';
      const age = /Самое старое ожидающее задание: (\d+) с в очереди/.exec(text);
      if (waiting) {
        assert.ok(age && Number(age[1]) >= 3600 && Number(age[1]) < 3720);
      } else {
        assert.equal(age, null);
        assert.ok(text.includes('Самое старое ожидающее задание: очередь пуста'));
      }
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
      console.log('ENOT05_IMPORT_BROWSER_OK', width, 'waiting=' + waiting);
    }
    await context.close();
  } finally {
    await browser.close();
  }
})().catch(() => {
  console.error('ENOT05_IMPORT_BROWSER_FAILED stage=' + stage);
  process.exitCode = 1;
});
