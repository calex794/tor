'use strict';

// S023: real worker, owner metadata and local edits on the actual author page.
const assert = require('node:assert/strict');

async function inspectLocalPreview(page, base, id, name) {
  const root = base + '/me/books/' + id + '/chapters/import';
  const network = [];
  const record = request => {
    if (request.url().startsWith(root)) {
      network.push({ method: request.method(), url: request.url(), data: request.postData() });
    }
  };
  page.on('request', record);
  const oldViewport = page.viewportSize();
  const latest = base+'/me/books/'+id+'/chapters/import-jobs/latest';
  let queueMounted = false;
  const noActiveJob = route => queueMounted
    ? route.fulfill({status:404,json:{error:'Активное задание не найдено.'}})
    : route.fulfill({status:404,body:'Not Found',contentType:'text/plain'});
  await page.route(latest,noActiveJob);
  try {
    await page.goto(root);
    await page.waitForFunction(()=>!document.getElementById('chapter-import-file').disabled);
    assert.equal(await page.locator('#chapter-import').getAttribute('data-local-preview'),'true');
    assert.match(await page.locator('#chapter-import-queue-notice').textContent(),/очередь импорта не подключена/);
    await page.locator('#chapter-import-file').setInputFiles({
      name:'unavailable.txt',mimeType:'text/plain',buffer:Buffer.from('Глава 3: Новая\nТекст'),
    });
    await page.locator('#chapter-import-preview').click();
    await page.locator('#import-local-editor').waitFor({state:'visible'});
    assert.equal(await page.locator('#chapter-import-confirm').isDisabled(),true);
    await page.locator('#import-local-resume-reset').click();
    await page.waitForFunction(()=>document.getElementById('import-local-editor').hidden
      && !document.getElementById('chapter-import-file').disabled);
    queueMounted = true;
    await page.goto(root);
    const file = page.locator('#chapter-import-file');
    await page.waitForFunction(() => !document.getElementById('chapter-import-file').disabled);
    await require('./chapter_import_regex_browser.cjs').inspectRegex(page, file);
    const fixture = {
      name: 'local-preview.txt', mimeType: 'text/plain',
      buffer: Buffer.from('Глава 1: Уже есть\n' + 'x'.repeat(720001)
        + '\nГлава 2: Уже есть\nСохранённая глава'
        + '\nГлава 3: <img src=x onerror=window.importX=1>\nПервая строка\nВторая строка'
        + '\nГлава 99: Ложная граница\nПродолжение\nГлава 4: Далее\nКонец', 'utf8'),
    };
    await file.setInputFiles(fixture);
    await page.locator('#chapter-import-preview').click();
    await page.locator('#import-local-editor').waitFor({ state: 'visible' });
    const summary = page.locator('#import-local-summary');
    const waitSummary = (selected, total) => page.waitForFunction(
      ({ selected, total }) => document.getElementById('import-local-summary').textContent
        === 'Существующие: 2 · Добавятся: ' + selected + ' · Итого: ' + total,
      { selected, total },
    );
    await waitSummary(3, 5);
    assert.equal(await page.locator('#chapter-import-confirm').isEnabled(), true);
    assert.equal(await page.locator('#import-local-rows tr[data-kind="existing"]').count(), 2);
    assert.equal(await page.locator('#import-local-rows tr[data-kind="new"]').count(), 3);
    assert.match(await page.locator('#import-local-rows tr[data-kind="existing"]').first().innerText(),
      /Ожидает одобрения книги/);
    assert.equal(await page.evaluate(() => window.importX === undefined), true);
    assert.equal(await page.locator('#chapter-import-text').inputValue(), '');

    await page.locator('#import-local-view').selectOption('source');
    const row = number => page.locator('#import-local-rows tr[data-number="' + number + '"]');
    await row(99).locator('button').filter({ hasText: 'Объединить' }).waitFor();
    assert.equal(await row(1).locator('input[type="checkbox"]').isDisabled(), true);
    assert.equal(await row(1).locator('input[type="checkbox"]').isChecked(), false);
    await page.locator('#import-local-filter').selectOption('conflict');
    await page.waitForFunction(() => document.getElementById('import-local-page-label').textContent === '1–2 из 2');
    assert.equal(await page.locator('#import-local-rows tr').count(), 2);
    await page.locator('#import-local-filter').selectOption('all');
    await row(99).getByRole('button', { name: 'Объединить', exact: true }).click();
    await waitSummary(2, 4);
    await row(3).getByRole('button', { name: 'Текст', exact: true }).click();
    const chapter = page.locator('#import-local-chapter');
    await chapter.waitFor({ state: 'visible' });
    await chapter.getByText('Глава 99: Ложная граница', { exact: true }).waitFor();
    await chapter.locator('li').filter({ hasText: 'Вторая строка' })
      .getByRole('button', { name: 'Разделить здесь' }).click();
    await page.locator('#import-local-split-number').fill('7');
    await page.locator('#import-local-split-title').fill('Ручное разделение');
    await page.locator('#import-local-split-apply').click();
    await waitSummary(3, 5);
    await row(7).waitFor();
    assert.equal(await row(7).locator('input[type="text"]').inputValue(), 'Ручное разделение');
    await page.locator('#import-local-undo').click();
    await waitSummary(2, 4);
    await page.locator('#import-local-view').selectOption('combined');
    await page.waitForFunction(() => document.querySelectorAll('#import-local-rows tr[data-kind="existing"]').length === 2);
    assert.deepEqual(await page.locator('#import-local-rows tr').evaluateAll(rows => rows.map(row => row.dataset.number)),
      ['1', '2', '3', '4']);
    assert.equal(await summary.isVisible(), true);
    await require('./chapter_import_resume_browser.cjs').inspectResume(page,fixture);
    await waitSummary(2, 4);
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: 844 });
      for (const colorScheme of ['light', 'dark']) {
        await page.emulateMedia({ colorScheme });
        const overflow = await page.evaluate(() =>
          document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);
        assert.equal(overflow, false, name + ': local preview overflow at ' + width + '/' + colorScheme);
      }
    }
    // The preview has not posted anything yet. Exercise the actual browser
    // worker and controller against a simulated queue response loss, keeping
    // this fixture's existing chapters intact for the legacy-path tests.
    assert(network.every(entry => entry.method === 'GET' && entry.data === null),
      'preview transferred source data to the server');
    await require('./chapter_import_confirmation_browser.cjs').inspectConfirmation(page,base,id,fixture);
    await page.goto(root);
    await page.waitForFunction(() => !document.getElementById('chapter-import-file').disabled);
    await file.setInputFiles([]);
    assert.equal(await page.locator('#chapter-import-preview').isDisabled(), true);
    assert.equal(await page.locator('#import-local-editor').isHidden(), true);
    assert(network.some(entry => entry.url.includes('view=toc')), 'owner metadata was never requested');
    assert(network.every(entry => !entry.url.includes('Ложная') && !entry.url.includes('local-preview.txt')),
      'preview leaked source data in a URL');
    console.log('TOR_IMPORT_LOCAL_PREVIEW_OK', name, 'worker + PG metadata + split/merge/undo; no source POST');
  } finally {
    page.off('request', record);
    await page.unroute(latest,noActiveJob);
    if (oldViewport) await page.setViewportSize(oldViewport);
    await page.emulateMedia({ colorScheme: 'light' });
    await page.goto(base + '/books/' + id);
  }
  assert.equal(await page.locator('#chapters .owner-toc-row').count(), 2, 'local preview changed existing book');
}
module.exports = { inspectLocalPreview };
