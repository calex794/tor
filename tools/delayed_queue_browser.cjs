// DELAY-03: exercise the native book schedule, then keep the legacy HTTP
// scheduling contract covered without exposing a second scheduling form.
function assert(ok, message) {
  if (!ok) throw new Error(message);
}

async function verifySharedSchedule(page, base, book, chapter, viewport) {
  const settings = base + '/me/books/' + book + '/settings#bp-release';
  const endpoint = base + '/me/books/' + book + '/settings/delayed-publication';
  const publicUrl = base + '/books/' + book;
  const panel = page.locator('#bp-release');
  const schedule = panel.locator('form:has(textarea[name="publication_times"])');
  const row = page.locator('#chapters li').filter({ hasText: 'S058 scheduled draft' });
  const hourAhead = new Date(Date.now() + 15 * 60 * 60 * 1000).toISOString().slice(11, 16);
  async function submit(button) {
    const [response] = await Promise.all([
      page.waitForResponse(r => r.url() === endpoint && r.request().method() === 'POST'),
      page.waitForNavigation(),
      button.click(),
    ]);
    assert(response.status() === 303, viewport + ': shared schedule write failed');
    await page.waitForURL(settings);
    assert(await panel.isVisible(), viewport + ': schedule did not return to Publication');
  }
  async function readDate() {
    await page.goto(publicUrl);
    assert(await row.count() === 1, viewport + ': shared queue lost the draft');
    assert(await row.locator('a[href="/reader/' + chapter + '"]').count() === 0,
      viewport + ': queue metadata granted reader access');
    const label = await row.locator('.owner-toc-status').innerText();
    const parts = label.match(/^В отложке: (\d{2})\.(\d{2})\.(\d{4}) (\d{2}:\d{2}) МСК \(расчёт\)$/);
    assert(parts, viewport + ': calculated Moscow deadline missing: ' + label);
    return parts[3] + '-' + parts[2] + '-' + parts[1] + 'T' + parts[4];
  }

  await page.getByRole('link', { name: 'Настроить расписание и перенос сроков', exact: true }).click();
  await page.waitForURL(settings);
  assert(await panel.isVisible() && await schedule.count() === 1, viewport + ': shared schedule absent');
  assert(await schedule.locator('input[name="csrf_token"]').inputValue(),
    viewport + ': shared schedule CSRF absent');
  await schedule.locator('[name="enabled"]').check();
  await schedule.locator('[name="interval_days"]').fill('1');
  const times = schedule.locator('[name="publication_times"]');
  await times.fill('');
  assert(await schedule.evaluate(form => !form.checkValidity()),
    viewport + ': empty recurring schedule bypasses native validation');
  await times.fill(hourAhead);
  await submit(schedule.getByRole('button', { name: 'Сохранить расписание', exact: true }));
  assert(await panel.getByText('Ближайший выпуск:', { exact: false }).isVisible(),
    viewport + ': queue forecast absent');

  const initial = await readDate();
  await page.goto(settings);
  const target = new Date(Date.now() + (3 * 24 + 3) * 60 * 60 * 1000).toISOString().slice(0, 16);
  async function shift(to) {
    await panel.locator('#queue-shift-chapter').fill('3');
    await panel.locator('#queue-shift-time').fill(to);
    await submit(panel.getByRole('button', { name: 'Перенести срок', exact: true }));
  }
  await shift(target);
  const shifted = await readDate();
  assert(shifted > initial && shifted >= target, viewport + ': shared deadline was not moved');
  await page.goto(settings);
  await shift(initial);
  assert(await readDate() === initial, viewport + ': shared deadline did not return to its original slot');

  await page.goto(settings);
  await schedule.locator('[name="enabled"]').uncheck();
  await submit(schedule.getByRole('button', { name: 'Сохранить расписание', exact: true }));
  assert(await panel.getByText('Автоматический выпуск выключен. Отложенные главы остаются закрытыми.',
    { exact: true }).isVisible(), viewport + ': paused queue status missing');
  await page.goto(publicUrl);
  assert(await row.locator('.owner-toc-status').innerText() === 'В отложке',
    viewport + ': pausing the book must retain the chapter without a calculated date');
  assert((await page.goto(base + '/reader/' + chapter)).status() === 404,
    viewport + ': paused queue became readable');
  console.log('DELAY03_SHARED_QUEUE_OK', viewport, initial, shifted);
}

async function saveLegacySchedule(page, base, releaseUrl, utc) {
  const form = page.locator('.author-release form[action$="/release"]');
  const data = {};
  for (const name of ['csrf_token', 'expected_revision', 'version_id']) {
    data[name] = await form.locator('input[name="' + name + '"]').inputValue();
    assert(data[name], 'legacy compatibility fixture lost ' + name);
  }
  data.scheduled_utc = utc;
  const response = await page.request.post(releaseUrl.replace(/\/release$/, '/schedule'), {
    form: data, headers: { Origin: base }, maxRedirects: 0,
  });
  assert(response.status() === 303, 'legacy scheduling HTTP contract failed: ' + response.status());
  assert((await page.goto(releaseUrl)).status() === 200, 'release confirmation unavailable after legacy scheduling');
}

module.exports = { verifySharedSchedule, saveLegacySchedule };
