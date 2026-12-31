'use strict';
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
const assert = require('node:assert/strict');
const path = require('node:path');
const { chromium } = require('playwright');

(async () => {
  const origin = process.env.TOR_S059_ORIGIN;
  const id = process.env.TOR_S059_TRACE_ID;
  const password = process.env.TOR_TEST_OPERATOR_PASSWORD;
  assert.equal(origin, 'http://127.0.0.1:3094');
  assert.match(id, /^[0-9a-f]{32}$/);
  assert.ok(password && password.length >= 32);
  const browser = await chromium.launch({ headless: true });
  try {
    const stranger = await browser.newContext();
    const denied = await stranger.request.get(`${origin}/ops/traces?id=${id}`);
    assert.equal(denied.status(), 401);
    assert.equal(denied.headers()['cache-control'], 'no-store');
    const overviewDenied = await stranger.request.get(`${origin}/ops/overview`);
    assert.equal(overviewDenied.status(), 401);
    assert.equal(overviewDenied.headers()['cache-control'], 'no-store');
    await stranger.close();
    const context = await browser.newContext({ httpCredentials: { username: 'operator', password } });
    const page = await context.newPage();
    for (const [label, width] of [['desktop', 1440], ['mobile', 390]]) {
      await page.setViewportSize({ width, height: 900 });
      const overview = await page.goto(`${origin}/ops/overview`);
      assert.equal(overview.status(), 200);
      assert.equal(overview.headers()['cache-control'], 'no-store');
      const workers = page.locator('section[aria-labelledby="worker-readiness"]');
      assert.ok(await workers.isVisible());
      const maintenance = ['security-cleanup', 'preference-cleanup', 'analytics-retirement', 'contextual-build'];
      const auxiliary = ['ranking', 'achievements', 'referral', 'social-notifications',
        'support-cleanup', 'moderation-bell'];
      const remaining = ['seo-analytics', 'mail-handoff', 'g09-schedule',
        'drop-pack', 'drop-planner', 'drop-activation', 'flow-aggregate', 'flow-public-pages',
        'indexnow', 'indexnow-sender'];
      assert.deepEqual(await workers.locator('[data-worker]').evaluateAll(
        rows => rows.map(row => row.getAttribute('data-worker')),
      ), ['moderation', 'covers', 'import', 'schedule', 'guest-prefix', 'chapter-seo',
        'scheduled-tariff', ...maintenance, ...auxiliary, ...remaining]);
      for (const key of auxiliary) {
        const row = workers.locator(`[data-worker="${key}"]`);
        assert.ok(await row.isVisible());
        const text = await row.innerText();
        assert.ok(text.includes('Запущен в текущем процессе') ||
          text.includes('Не выполнены условия запуска') ||
          text.includes('Отключён настройкой'), 'auxiliary startup evidence missing: ' + key);
        if (text.includes('Запущен в текущем процессе')) {
          assert.ok(text.includes('Завершено циклов'));
        }
      }
      assert.ok((await workers.innerText()).includes('Реестр AVAIL: 27'));
      for (const key of remaining) {
        const row = workers.locator(`[data-worker="${key}"]`);
        assert.ok(await row.isVisible());
        const text = await row.innerText();
        if (key.startsWith('flow-')) {
          assert.ok(text.includes('Запущен в текущем процессе'), key);
          assert.ok(text.includes('Завершено циклов'), key);
        } else {
          assert.ok(text.includes('Отключён настройкой') ||
            text.includes('Не выполнены условия запуска') ||
            text.includes('Проверка схемы или хранилища не пройдена') ||
            text.includes('Запущен в текущем процессе'), key);
          if (!text.includes('Запущен в текущем процессе')) {
            assert.ok(!text.includes('Завершено циклов'), key + ': fabricated cycle');
          }
        }
      }
      for (const key of ['indexnow', 'indexnow-sender']) {
        const row = workers.locator(`[data-worker="${key}"]`);
        const text = await row.innerText();
        assert.ok(text.includes('Отключён настройкой'), key + ': default-off startup evidence');
        assert.ok(!text.includes('Завершено циклов'), key + ': unexpected dispatch or repair');
      }
      assert.ok((await workers.locator('[data-worker="indexnow-sender"]').innerText())
        .includes('принятие уведомления не означает индексацию'));
      for (const key of maintenance) {
        const row = workers.locator(`[data-worker="${key}"]`);
        assert.ok((await row.innerText()).includes('Запущен в текущем процессе'));
        assert.ok((await row.innerText()).includes('Завершено циклов'));
      }
      const tariff = await workers.locator('[data-worker="scheduled-tariff"]').innerText();
      assert.ok(tariff.includes('Отключён настройкой'));
      assert.ok(tariff.includes('Автоматическое открытие платных глав'));
      const chapterSeo = await workers.locator('[data-worker="chapter-seo"]').innerText();
      assert.ok(chapterSeo.includes('Отключён настройкой'));
      assert.ok(chapterSeo.includes('не равно числу индексируемых глав'));
      const covers = await workers.locator('[data-worker="covers"]').innerText();
      assert.ok(covers.includes('Отключён настройкой'));
      const imports = await workers.locator('[data-worker="import"]').innerText();
      assert.ok(imports.includes('Не выполнены условия запуска'));
      assert.ok(imports.includes('После устранения причины перезапустите TOR'));
      assert.ok(imports.includes('Самое старое ожидающее задание: очередь пуста'));
      const workerText = await workers.innerText();
      assert.ok(workerText.includes('не заменяются нулём'));
      for (const secret of [password, 'SELECT ', 'S059 dataset', 'PRIVATE-PAID-MARKER'])
        assert.ok(!workerText.includes(secret), 'worker diagnostics leaked content');
      const flow = page.locator('section[aria-labelledby="flow"]');
      assert.ok(await flow.isVisible());
      const flowText = await flow.innerText();
      assert.ok(flowText.includes('Сохранённые просмотры страниц'));
      assert.ok(flowText.includes('Читалка'));
      assert.ok(flowText.includes('не равны уникальным людям'));
      assert.ok(!flowText.includes('недоступны'));
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth + 1), false);
      if (manualVisualReviewEnabled()) await page.screenshot({ path: path.join(process.env.TOR_S059_OUTPUT, `${label}-flow.png`), fullPage: true });
      const response = await page.goto(`${origin}/ops/traces`);
      assert.equal(response.status(), 200);
      await page.locator('input[name="id"]').fill(id);
      await page.locator('form button').click();
      await page.waitForURL(`**/ops/traces?id=${id}`);
      assert.ok(await page.getByRole('heading', { name: `Трасса ${id}`, exact: true }).isVisible());
      const text = await page.locator('main').innerText();
      assert.ok(text.includes('PostgreSQL (SQLx)'));
      assert.ok(text.includes('Возможное узкое место:'));
      assert.ok(text.includes('HTTP-запрос длился более одной секунды'));
      assert.ok(!text.includes('SQLx не измерялась'));
      for (const secret of [password, 'SELECT ', 'S059 dataset', 'CLIENT-SUPPLIED-TRACE', 'PRIVATE-PAID-MARKER'])
        assert.ok(!text.includes(secret), 'diagnostics leaked content');
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth + 1), false);
      if (manualVisualReviewEnabled()) await page.screenshot({ path: path.join(process.env.TOR_S059_OUTPUT, `${label}.png`), fullPage: true });
    }
    await context.close();
    console.log('S059 real PostgreSQL operator browser PASS (desktop/mobile)');
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
