// BOOK-04: same shared book URL, owner draft status and reader-mode isolation.
function assert(ok, message) {
  if (!ok) throw new Error(message);
}

async function verifyBookGeometry(page, label) {
  const metrics = await page.locator('.book-detail-v14').evaluate(root => {
    const rect = el => el.getBoundingClientRect();
    const hero = root.querySelector('.book-hero-card');
    const rail = root.querySelector('.book-detail-v14__left');
    const cover = root.querySelector('.book-cover-xl');
    const column = root.querySelector('.book-hero-card__cover-col');
    const section = root.querySelector('#chapters');
    const list = section.querySelector('.chapter-toc__list');
    const crumb = hero.querySelector('.breadcrumbs__current');
    const css = getComputedStyle(section);
    const available = section.clientWidth - parseFloat(css.paddingLeft) - parseFloat(css.paddingRight);
    return {
      viewport: innerWidth,
      overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      cover: rect(cover).width, height: rect(cover).height, column: rect(column).width,
      expectedCover: innerWidth > 700 ? rect(rail).width :
        parseFloat(getComputedStyle(hero).gridTemplateColumns),
      list: rect(list).width, available,
      crumbVisible: rect(crumb).width > 1 && getComputedStyle(crumb).position !== 'absolute',
      center: rect(root.querySelector('.book-detail-v14__center')).width,
      hasRight: !!root.querySelector('.book-detail-v14__right > section'),
      chapterNav: !!section.querySelector('.book-detail-v14__section-links a[href$="/comments"]'),
      chatNav: !!section.querySelector('.book-detail-v14__section-links a[href$="/room"]'),
    };
  });
  assert(metrics.overflow <= 1 &&
    Math.abs(metrics.cover / metrics.height - 2 / 3) < 0.035 &&
    Math.abs(metrics.cover - metrics.column) <= 1 &&
    Math.abs(metrics.cover - metrics.expectedCover) <= 1 &&
    Math.abs(metrics.list - metrics.available) <= 1 &&
    metrics.crumbVisible && metrics.chapterNav && metrics.chatNav &&
    (metrics.viewport <= 980 || metrics.hasRight || metrics.center <= 801),
    label + ': V14 book geometry regressed ' + JSON.stringify(metrics));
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
  const editorHref = '/me/books/' + book + '/chapters/' + chapter + '/edit';
  const editor = row.locator('a.book-detail-v14__chapter-name[href="' + editorHref + '"]');
  assert(await editor.count() === 1 && await editor.isVisible(),
    viewport + ': private chapter title must open its actual editor');
  const properties = row.locator('a.owner-toc-properties[href="' + editorHref + '#chapter-properties"]');
  assert(await properties.count() === 1 && await properties.isVisible(),
    viewport + ': private chapter properties action missing');
  const bookProperties = page.getByRole('link', { name: 'Свойства книги', exact: true });
  assert(await bookProperties.count() === 1 && await bookProperties.isVisible(),
    viewport + ': book properties action missing or duplicated');
  assert(await bookProperties.getAttribute('href') === '/me/books/' + book + '/settings',
    viewport + ': book properties action has an incorrect destination');
  assert(!(await page.content()).includes('PRIVATE S058 browser content'),
    viewport + ': TOC contains private chapter body');
  await verifyBookGeometry(page, viewport + '/owner');
  const chapterActionsNav = page.locator('#chapters .book-chapter-actions');
  assert(await chapterActionsNav.locator('a[href="/me/books/' + book + '/chapters/new"]').isVisible() &&
    await chapterActionsNav.locator('a[href="/me/books/' + book + '/chapters/import"]').isVisible(),
    viewport + ': chapter actions must belong to the chapter panel');
  assert(await page.locator('#chapters .book-owner-actions').count() === 0,
    viewport + ': book properties must stay separate from chapter actions');
  await inspect(page, viewport, 'shared-owner-toc');

  await page.getByRole('checkbox', { name: 'Выбрать главу 1', exact: true }).check();
  await row.getByRole('checkbox').check();
  const [picked] = await Promise.all([
    page.waitForResponse(r => r.url().includes('/settings/chapter-order?toc_chapter=') && r.request().method() === 'GET'),
    page.getByRole('button', { name: 'Групповые действия', exact: true }).click(),
  ]);
  assert(picked.status() === 200, viewport + ': selected TOC chapters did not reach the owner action form');
  assert(await page.getByLabel('Номера глав или диапазон').inputValue() === '1, 3',
    viewport + ': group form did not preserve the checked chapters');
  assert(await page.getByLabel('Номера глав для отложки').inputValue() === '1, 3',
    viewport + ': schedule form did not preserve the checked chapters');
  await verifyPublishedSelection(page, viewport);
  await page.goto(publicUrl);

  await page.getByRole('button', { name: 'Групповые действия', exact: true }).press('Enter');
  // A GET form without selected checkboxes may leave a trailing '?'.
  // Keep the exact destination and reject any carried-over chapter IDs.
  const orderUrl = base + '/me/books/' + book + '/settings/chapter-order';
  const returnToProperties = async () => {
    const link = page.locator('.account-main > .ui-page-header')
      .getByRole('link', { name: 'Свойства книги', exact: true });
    const target = '/me/books/' + book + '/settings';
    assert(await link.getAttribute('href') === target,
      viewport + ': chapter actions must return to the same book properties');
    await link.click();
    await page.waitForURL(base + target);
    await page.locator('.bp-tabs [data-bp-tab="release"]').click();
    await page.waitForURL(base + target + '?tab=release');
    assert(await page.locator('#bp-release').isVisible(), viewport + ': publication pane hidden');
  };
  await page.waitForURL(url => url.href === orderUrl || url.href === orderUrl + '?');
  const emptyOrderUrl = page.url();
  const chapterActions = page.getByRole('navigation', { name: 'Разделы работы с главами' });
  assert(await chapterActions.getByRole('link', { name: 'Архив черновиков', exact: true }).isVisible(),
    viewport + ': author must be able to find the draft archive from the shared book');
  assert(!(await page.content()).includes('PRIVATE S058 browser content'),
    viewport + ': chapter actions contain private chapter body');
  const sections = ['chapter-order', 'bulk-free-publish', 'bulk-free-schedule',
    'bulk-schedule-change', 'bulk-draft-archive', 'published-withdrawal-preview'];
  for (const id of sections) {
    assert(await chapterActions.locator('a[href="#' + id + '"]').isVisible() &&
      await page.locator('section#' + id).isVisible(), viewport + ': missing chapter action ' + id);
  }
  for (const colorScheme of ['light', 'dark']) {
    await page.emulateMedia({ colorScheme });
    await inspect(page, viewport, 'chapter-actions-' + colorScheme);
  }
  await page.emulateMedia({ colorScheme: 'light' });
  console.log('ENOT00_CHAPTER_ACTIONS_OK', viewport, 'light dark', sections.length);
  await chapterActions.getByRole('link', { name: 'Порядок', exact: true }).press('Enter');
  await page.waitForURL(emptyOrderUrl + '#chapter-order');
  await page.getByLabel('Номер главы, которую нужно переместить').fill('3');
  await page.getByLabel('Перед главой с номером', { exact: true }).fill('1');
  const proposal = await Promise.all([
    page.waitForResponse(r => r.url().endsWith('/settings/chapter-order') && r.request().method() === 'POST'),
    page.getByRole('button', { name: 'Проверить перестановку' }).click(),
  ]);
  assert(proposal[0].status() === 200, viewport + ': order proposal unavailable');
  assert(await page.getByRole('button', { name: 'Подтвердить перестановку' }).isVisible(),
    viewport + ': author must review before changing chapter order');
  assert(!(await page.content()).includes('PRIVATE S058 browser content'),
    viewport + ': order proposal contains private chapter body');
  await inspect(page, viewport, 'chapter-order-preview');
  await page.getByRole('link', { name: 'Выбрать заново', exact: true }).click();
  await page.getByLabel('Номера глав или диапазон').fill('1, 3');
  const group = await Promise.all([
    page.waitForResponse(r => r.url().endsWith('/settings/chapter-order') && r.request().method() === 'POST'),
    page.getByRole('button', { name: 'Проверить перемещение группы' }).click(),
  ]);
  assert(group[0].status() === 200, viewport + ': group preview unavailable');
  assert(await page.getByText('Выбрано глав: 2', { exact: false }).isVisible(),
    viewport + ': actual selected chapter count missing');
  assert(await page.getByRole('button', { name: 'Подтвердить перемещение группы' }).isVisible(),
    viewport + ': group change must require confirmation');
  assert(!(await page.content()).includes('PRIVATE S058 browser content'),
    viewport + ': group preview contains private body');
  await inspect(page, viewport, 'chapter-group-preview');
  await returnToProperties();
  await page.getByRole('link', { name: 'Отложить несколько глав', exact: true }).click();
  await page.waitForURL(orderUrl + '#bulk-free-schedule');
  await page.getByLabel('Номера глав для отложки').fill('1-2');
  await page.getByLabel('Общая дата и время (UTC)', { exact: true }).fill(scheduledUtc);
  const [unavailable] = await Promise.all([
    page.waitForResponse(r => r.url() === orderUrl && r.request().method() === 'POST'),
    page.getByRole('button', { name: 'Проверить массовую отложку' }).click(),
  ]);
  assert(unavailable.status() === 409, viewport + ': public chapters must not be scheduled again');
  assert((await page.getByRole('alert').textContent()).includes('Отложка не назначена'),
    viewport + ': bulk scheduling conflict must explain how to recover');
  assert(await page.locator('#bulk-free-numbers').inputValue() === '1-2',
    viewport + ': scheduling conflict lost the selected chapters');
  assert(await page.locator('#bulk-free-utc').inputValue() === scheduledUtc,
    viewport + ': scheduling conflict lost the deadline');
  await returnToProperties();
  await page.getByRole('link', { name: 'Опубликовать несколько глав', exact: true }).click();
  await page.waitForURL(orderUrl + '#bulk-free-publish');
  await page.getByLabel('Номера глав для публикации').fill('1-2');
  const [unavailablePublish] = await Promise.all([
    page.waitForResponse(r => r.url() === orderUrl && r.request().method() === 'POST'),
    page.getByRole('button', { name: 'Проверить публикацию группы' }).click(),
  ]);
  assert(unavailablePublish.status() === 409, viewport + ': already public chapters must not be re-released');
  assert((await page.getByRole('alert').textContent()).includes('Группа не опубликована'),
    viewport + ': bulk publication conflict must explain how to recover');
  assert(await page.locator('#bulk-publish-numbers').inputValue() === '1-2',
    viewport + ': publication conflict lost the selection');
  await returnToProperties();
  await page.getByRole('link', { name: 'Перенести или отменить отложку группы', exact: true }).click();
  await page.waitForURL(orderUrl + '#bulk-schedule-change');
  await page.getByLabel('Номера глав для отмены отложки').fill('1-2');
  const [unavailableChange] = await Promise.all([
    page.waitForResponse(r => r.url() === orderUrl && r.request().method() === 'POST'),
    page.getByRole('button', { name: 'Проверить отмену отложки' }).click(),
  ]);
  assert(unavailableChange.status() === 409, viewport + ': chapters without a schedule cannot be cancelled');
  assert((await page.getByRole('alert').textContent()).includes('Расписание группы не изменено'),
    viewport + ': bulk schedule change conflict must explain how to recover');
  assert(await page.locator('#bulk-cancel-numbers').inputValue() === '1-2',
    viewport + ': schedule conflict lost the selection');
  await returnToProperties();
  await page.getByRole('link', { name: 'Архив черновиков', exact: true }).click();
  await page.waitForURL(orderUrl + '#bulk-draft-archive');
  await page.getByLabel('Номера черновиков для архива').fill('1-2');
  const [unavailableArchive] = await Promise.all([
    page.waitForResponse(r => r.url() === orderUrl && r.request().method() === 'POST'),
    page.getByRole('button', { name: 'Проверить отправку в архив' }).click(),
  ]);
  assert(unavailableArchive.status() === 409, viewport + ': published chapters cannot be archived as drafts');
  assert((await page.getByRole('alert').textContent()).includes('Архив не изменён'),
    viewport + ': bulk archive conflict must explain how to recover');
  assert(await page.locator('#archive-numbers').inputValue() === '1-2',
    viewport + ': archive conflict lost the selection');
  await page.goto(publicUrl);

  assert(await page.getByRole('link', { name: 'Вид читателя', exact: true }).count() === 0,
    viewport + ': redundant reader-mode switch returned');
  await page.goto(publicUrl + '?view=reader#chapters');
  await page.waitForURL(publicUrl + '?view=reader#chapters');
  await verifyReaderToc(page, viewport);
  await page.getByRole('link', { name: 'Вернуться к управлению главами' }).click();
  await page.waitForURL(publicUrl + '#chapters');
  await row.getByRole('link', { name: 'Управлять отложкой', exact: true }).click();
  await page.waitForURL(base + '/me/books/' + book + '/chapters/' + chapter + '/release');
  assert(await page.locator('.author-release__status').filter({ hasText: 'Ожидает выпуска' }).isVisible(),
    viewport + ': scheduled action did not open the existing release form');
}

async function verifyPublishedSelection(page, viewport) {
  const field = page.getByLabel('Номера опубликованных глав', { exact: true });
  const button = page.getByRole('button', { name: 'Проверить опубликованные главы' });
  async function submit(expected) {
    const [response] = await Promise.all([
      page.waitForResponse(r => r.url().endsWith('/settings/chapter-order') && r.request().method() === 'POST'),
      button.press('Enter'),
    ]);
    assert(response.status() === expected, viewport + ': unexpected published chapter preview status');
    await page.waitForLoadState('domcontentloaded');
    assert(await page.locator('[name="bulk_plan"]').count() === 0, viewport + ': unexpected commit plan');
  }
  assert(await field.inputValue() === '1, 3', viewport + ': mixed selection missing');
  await submit(409);
  assert(await field.inputValue() === '1, 3', viewport + ': mixed selection lost');
  assert((await page.getByRole('alert').innerText()).includes('черновики'), viewport + ': missing recovery');
  await field.fill('3-1');
  await submit(400);
  assert(await field.inputValue() === '3-1', viewport + ': invalid range lost');
  await field.fill('1');
  await submit(200);
  assert(await page.getByText('Публикация и права чтения не изменились.', { exact: true }).isVisible(),
    viewport + ': corrected preview failed');
  assert(!(await page.content()).includes('PRIVATE S058 browser content'), viewport + ': private text in preview');
}

async function verifyReaderToc(page, viewport) {
  await verifyBookGeometry(page, viewport + '/reader');
  assert(await page.locator('#chapters').getByText('S058 scheduled draft', { exact: false }).count() === 0,
    viewport + ': private title leaked into reader TOC');
  assert(await page.locator('#chapters a[href^="/me/books/"][href*="/chapters/"][href*="/edit"]').count() === 0,
    viewport + ': reader received author editor or properties links');
  assert(await page.locator('#chapters .owner-toc-properties').count() === 0,
    viewport + ': reader received private chapter properties');
  assert(await page.locator('#chapters .owner-toc-list').count() === 0,
    viewport + ': reader received the private TOC');
  assert(await page.getByRole('button', { name: 'Групповые действия', exact: true }).count() === 0,
    viewport + ': reader received the owner-only group actions link');
}

module.exports = { verifyOwnerToc, verifyReaderToc };
