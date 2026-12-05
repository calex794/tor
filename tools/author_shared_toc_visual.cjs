// BOOK-04: same shared book URL, owner draft status and reader-mode isolation.
function assert(ok, message) {
  if (!ok) throw new Error(message);
}

async function verifyOwnerToc(page, base, book, chapter, scheduledUtc, viewport, inspect) {
  const publicUrl = base + '/books/' + book;
  const response = await page.goto(publicUrl);
  assert(response && response.status() === 200, viewport + ': shared owner TOC unavailable');
  const row = page.locator('#chapters li').filter({ hasText: 'S058 scheduled draft' });
  assert(await row.count() === 1, viewport + ': scheduled chapter missing or duplicated');
  assert(await row.getByText('Отложена: ' + scheduledUtc.replace('T', ' ') + ' UTC', { exact: true }).isVisible(),
    viewport + ': schedule status differs from the persisted deadline');
  assert(await row.locator('a[href="/reader/' + chapter + '"]').count() === 0,
    viewport + ': private chapter has reader link');
  assert(await row.getByRole('link', { name: 'Редактировать', exact: true }).isVisible(),
    viewport + ': private editor action missing');
  assert(await page.getByRole('link', { name: 'Настройки книги', exact: true }).isVisible(),
    viewport + ': book settings action missing');
  assert(!(await page.content()).includes('PRIVATE S058 browser content'),
    viewport + ': TOC contains private chapter body');
  await inspect(page, viewport, 'shared-owner-toc');

  await page.getByRole('link', { name: 'Вид читателя', exact: true }).click();
  await page.waitForURL(publicUrl + '?view=reader#chapters');
  await verifyReaderToc(page, viewport);
  await page.getByRole('link', { name: 'Вернуться к управлению главами' }).click();
  await page.waitForURL(publicUrl + '#chapters');
  await row.getByRole('link', { name: 'Управлять отложкой', exact: true }).click();
  await page.waitForURL(base + '/me/books/' + book + '/chapters/' + chapter + '/release');
  assert(await page.locator('.author-release__status').filter({ hasText: 'Ожидает выпуска' }).isVisible(),
    viewport + ': scheduled action did not open the existing release form');
}

async function verifyReaderToc(page, viewport) {
  assert(await page.locator('#chapters').getByText('S058 scheduled draft', { exact: false }).count() === 0,
    viewport + ': private title leaked into reader TOC');
  assert(await page.locator('#chapters').getByRole('link', { name: 'Редактировать', exact: true }).count() === 0,
    viewport + ': reader received author edit links');
  assert(await page.locator('#chapters .owner-toc-list').count() === 0,
    viewport + ': reader received the private TOC');
}

module.exports = { verifyOwnerToc, verifyReaderToc };
