// Real creation form, real session/CSRF negative HTTP checks; intercept only
// the successful upstream preview in browser CI. Never contact Rulate.
const assert = require('node:assert/strict');

async function verify(page, base, viewport) {
  const panel = page.locator('#book-metadata-import');
  const flag = process.env.TOR_BOOK_METADATA_IMPORT_ENABLED;
  if (flag !== undefined && flag !== '1') {
    assert.equal(await panel.count(), 0, 'disabled importer must not expose the form');
    return;
  }
  await panel.waitFor({ state: 'visible' });
  const form = page.locator('form[action="/me/books"]');
  const fields = name => form.locator('[name="' + name + '"]');
  const endpoint = '/me/books/metadata-preview';
  const failed = await page.evaluate(async endpoint => {
    const csrf = document.querySelector('form[action="/me/books"] [name="csrf_token"]').value;
    const post = (url, csrf_token) => fetch(endpoint, {
      method: 'POST', body: new URLSearchParams({ url, csrf_token }),
      credentials: 'same-origin',
    }).then(response => response.status);
    return [await post('https://tl.rulate.ru/book/123456', 'bad'),
      await post('https://127.0.0.1/book/123456', csrf)];
  }, endpoint);
  assert.deepEqual(failed, [403, 400], viewport + ': server must refuse CSRF and invalid host');
  const openTab = key => page.locator('[data-new-book-tab="' + key + '"]').click();
  await openTab('origin');
  const author = fields('author_name');
  await author.fill('Автор введён вручную');
  const routeUrl = base + endpoint;
  const coverPicker = page.locator('#new-book-cover-picker');
  const canSelectCover = await coverPicker.count() === 1;
  const coverBytes = await page.evaluate(() => {
    const canvas = document.createElement('canvas');
    canvas.width = 80;
    canvas.height = 120;
    const ctx = canvas.getContext('2d');
    ctx.fillStyle = '#3267a4';
    ctx.fillRect(0, 0, 80, 120);
    return canvas.toDataURL('image/png').split(',')[1];
  });
  const data = {
    translation_url: 'https://tl.rulate.ru/book/123456',
    title: 'Проверочный импорт <script>window.metadataInjected=true</script>',
    alternate_title: 'Fixture title',
    description: 'Первый абзац.\n\nВторой абзац.',
    genres: Array.from({ length: 9 }, (_, index) => 'Жанр ' + (index + 1)),
    tags: Array.from({ length: 16 }, (_, index) => 'Тег ' + (index + 1)),
    fandoms: ['Marvel Comics / Marvel Universe / Вселенная Марвел', 'DC', 'SCP'],
    html_taxonomy_available: true,
    cover_available: true,
    cover_preview: { mime: 'image/png', base64: coverBytes },
  };
  let requests = 0;
  await page.route(routeUrl, async route => {
    requests++;
    assert.equal(route.request().method(), 'POST');
    const params = new URLSearchParams(route.request().postData());
    assert(params.get('csrf_token').length > 20);
    assert.equal(params.get('include_cover'), canSelectCover && requests === 1 ? 'true' : null);
    if (requests <= 2) {
      assert.equal(params.get('url'), data.translation_url);
      await route.fulfill({ json: requests === 1 ? data : { ...data, tags: [...data.tags, 'Тег 17'] } });
    } else if (requests === 3) {
      assert.equal(params.get('url'), 'https://tl.rulate.ru/book/123457');
      await route.fulfill({ json: { ...data, translation_url: params.get('url'), title: 'Другая книга', alternate_title: 'Other book' } });
    } else {
      assert.equal(params.get('url'), 'https://tl.rulate.ru/book/123457');
      await route.fulfill({ status: 502 });
    }
  });
  try {
    await panel.locator('#book-metadata-url').fill(data.translation_url);
    await panel.locator('#book-metadata-fetch').click();
    await page.waitForFunction(() => document.getElementById('book-metadata-status')
      .textContent.startsWith('Данные получены.'));
    assert.equal(await fields('title').inputValue(), data.title);
    assert.equal(await fields('alt_title_1').inputValue(), data.alternate_title);
    assert.equal(await fields('alt_title_2').inputValue(), '');
    assert.equal(await fields('description').inputValue(), data.description);
    assert.equal(await fields('genres').inputValue(), data.genres.join(', '));
    assert.equal(await fields('fandoms').inputValue(), data.fandoms.join(', '));
    assert.equal(await fields('extra_source_1').inputValue(), data.translation_url);
    assert(await panel.getByText(/Обложка найдена/).isVisible());
    if (canSelectCover) {
      assert.equal(await coverPicker.getAttribute('data-cover-selected'), 'import');
      await page.waitForFunction(() => {
        const image = document.getElementById('new-book-cover-image');
        return image?.src.startsWith('blob:') && image.complete && image.naturalWidth > 0;
      });
      await page.locator('#new-book-cover-file').setInputFiles({
        name: 'manual.png', mimeType: 'image/png', buffer: Buffer.from(coverBytes, 'base64'),
      });
      assert.equal(await coverPicker.getAttribute('data-cover-selected'), 'manual');
    }
    assert.equal(await fields('tags').inputValue(), data.tags.join(', '), 'all 16 tags must fit');
    assert.equal(await author.inputValue(), 'Автор введён вручную');
    assert.equal(await panel.locator('#book-metadata-select-tags').count(), 0);
    assert.equal(await page.evaluate(() => window.metadataInjected), undefined);
    assert.equal(page.url(), base + '/me/books/new');
    assert.equal(requests, 1);
    // A source with 17 candidates must not silently lose a tag.
    await fields('tags').fill('');
    await panel.locator('#book-metadata-fetch').click();
    const choices = panel.locator('#book-metadata-select-tags');
    await choices.waitFor({ state: 'visible' });
    const checkboxes = choices.locator('input[type="checkbox"]');
    assert.equal(await checkboxes.count(), 17);
    assert.equal(await fields('tags').inputValue(), '');
    for (let index = 1; index < 17; index++) await checkboxes.nth(index).check();
    await choices.getByRole('button', { name: 'Добавить выбранные' }).click();
    assert.equal(await fields('tags').inputValue(), [...data.tags.slice(1), 'Тег 17'].join(', '));
    assert.equal(requests, 2);
    if (canSelectCover) assert.equal(await coverPicker.getAttribute('data-cover-selected'), 'manual');
    // Switching to a different card must not populate even a currently empty field.
    await openTab('main');
    await fields('alt_title_1').fill('');
    await panel.locator('#book-metadata-url').fill('https://tl.rulate.ru/book/123457');
    await panel.locator('#book-metadata-fetch').click();
    await page.waitForFunction(() => document.getElementById('book-metadata-status')
      .textContent.startsWith('Другая книга не импортирована.'));
    assert.equal(await fields('title').inputValue(), data.title);
    assert.equal(await fields('alt_title_1').inputValue(), '');
    assert.equal(await fields('extra_source_1').inputValue(), data.translation_url);
    assert.equal(await fields('extra_source_2').inputValue(), '');
    await panel.locator('#book-metadata-fetch').click();
    await page.waitForFunction(() => document.getElementById('book-metadata-status')
      .textContent.startsWith('Не удалось получить или распознать карточку Rulate.'));
    assert.equal(requests, 4);
    // Keep imported synopsis and taxonomy for the real PG creation journey.
    // Clear only the synthetic shared identity and author fixture.
    for (const name of ['title', 'alt_title_1', 'alt_title_2']) {
      await fields(name).fill('');
    }
    await openTab('origin');
    for (const name of ['extra_source_1', 'author_name']) {
      await fields(name).fill('');
    }
    await openTab('main');
    await panel.locator('#book-metadata-url').fill('');
    if (canSelectCover) {
      await page.locator('#new-book-cover-clear').click();
      assert.equal(await coverPicker.getAttribute('data-cover-selected'), null);
    }
    return {
      description: await fields('description').inputValue(),
      genres: await fields('genres').inputValue(),
      tags: await fields('tags').inputValue(),
      fandoms: await fields('fandoms').inputValue(),
    };
  } finally {
    await page.unroute(routeUrl);
  }
}
module.exports = { verify };
