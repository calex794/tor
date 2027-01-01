const { registerFixture } = require('./browser_auth_fixture.cjs');
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// F-03: real Chromium owner publication -> anonymous search -> PG revocation.
// This script intentionally refuses to modify anything except disposable tor_ci.
const { chromium } = require('playwright');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const { randomBytes } = require('node:crypto');
const path = require('node:path');
const { approvePendingBookForIsolatedCi } = require('./site_moderation_ci.cjs');
const base = 'http://127.0.0.1:3098';
const dbUrl = process.env.APP_URL;
const shots = process.env.TOR_SEARCH_SHOTS || 'search-shots';
fs.mkdirSync(shots, { recursive: true });
function assert(ok, reason) {
  if (!ok) throw new Error(reason);
}
function pg(sql) {
  assert(dbUrl, 'F-03 browser test needs isolated APP_URL');
  return execFileSync('psql', ['-X', '-v', 'ON_ERROR_STOP=1', '-At', '-d', dbUrl, '-c', sql], {
    encoding: 'utf8', timeout: 10000, stdio: ['ignore', 'pipe', 'pipe'],
  }).trim();
}
function changeBook(id, phase) {
  assert(/^[1-9][0-9]*$/.test(id), 'invalid book ID');
  const changes = {
    genre: "genres=ARRAY['детектив']",
    hold: 'admin_hold=TRUE',
    draft: "admin_hold=FALSE,visibility='draft'",
    deleted: "visibility='public',is_deleted=TRUE",
  };
  assert(Object.hasOwn(changes, phase), 'invalid phase');
  const result = pg('UPDATE books SET ' + changes[phase] + ' WHERE id=' + id +
    " AND owner_user_id IS NOT NULL AND source_identity LIKE 'manual:%'");
  assert(result === 'UPDATE 1', phase + ': expected one test-owned book update');
}
function bookLink(page, id) {
  return page.locator('.book-mini-card__link[href="/books/' + id + '"]');
}
async function apiHas(page, id, query) {
  const res = await page.request.get(base + '/api/v1/search/books?' + new URLSearchParams(query));
  assert(res.status() === 200, 'search API HTTP ' + res.status());
  const body = await res.json();
  assert(Array.isArray(body.items) && Object.hasOwn(body, 'next_cursor'), 'invalid search JSON');
  return body.items.some(book => book.id === id);
}
// The NEwBOO UI exposes taxonomy as native selects. Values hidden from the
// public taxonomy list cannot be chosen in the form; test these via direct URL.
async function setTaxonomy(page, label, value) {
  const control = page.getByLabel(label, { exact: true });
  const isSelect = await control.evaluate(el => el.tagName === 'SELECT');
  if (!isSelect) {
    await control.fill(value);
    return true;
  }
  const hasValue = await control.evaluate((el, selected) =>
    Array.from(el.options).some(option => option.value === selected), value);
  if (!hasValue) return false;
  await control.selectOption(value);
  return true;
}
async function search(page, { q = '', genre = '', language = '', tag = '', fandom = '' }) {
  const res = await page.goto(base + '/catalog', { waitUntil: 'load' });
  assert(res && res.status() === 200, 'catalog HTTP failed');
  // V5 uses a native expanded sidebar and a separate compact toolbar.
  const disclosure = page.locator('.catalog-filters__advanced');
  assert(await disclosure.evaluate(el => el.open),
    'V5 initial filter sidebar must be expanded');
  const toolbar = await page.locator('.catalog-v5__toolbar').boundingBox();
  const sidebar = await page.locator('.catalog-filters').boundingBox();
  const results = await page.locator('.catalog-v5__results').boundingBox();
  assert(toolbar && toolbar.height <= 300 && sidebar && results,
    'V5 toolbar or sidebar/results layout is missing or oversized');
  if (await page.evaluate(() => innerWidth >= 821)) {
    assert(sidebar.x + sidebar.width <= results.x + 1,
      'V5 desktop sidebar must not push results below the filters');
    assert(toolbar.y + toolbar.height <= results.y + 1,
      'V5 desktop search toolbar overlaps results');
  } else {
    assert(toolbar.y + toolbar.height <= sidebar.y + 1,
      'V5 mobile search toolbar must precede filters');
  }
  await page.getByLabel('Название или автор').fill(q);
  const available = [
    await setTaxonomy(page, 'Жанр', genre),
    await setTaxonomy(page, 'Тег', tag),
    await setTaxonomy(page, 'Фэндом', fandom),
    await setTaxonomy(page, 'Язык перевода', language),
  ];
  if (available.every(Boolean)) {
    await page.getByRole('button', { name: 'Найти', exact: true }).click();
    await page.waitForLoadState('load');
  } else {
    // Test direct GET rejection for unpublished/nonexistent taxonomy values.
    // Do not add hidden/private options to a public dropdown just for CI.
    const params = new URLSearchParams({ q, genre, language, tag, fandom });
    const direct = await page.goto(base + '/catalog?' + params, {
      waitUntil: 'load',
    });
    assert(direct && direct.status() === 200, 'direct catalog filter HTTP failed');
  }
  assert(new URL(page.url()).pathname === '/catalog', 'search navigation failed');
  if (page.viewportSize().width >= 821) {
    const gap = await page.locator('.catalog-v5__layout').evaluate(layout =>
      layout.querySelector('.catalog-v5__results').getBoundingClientRect().top -
      layout.querySelector('.catalog-v5__toolbar').getBoundingClientRect().bottom);
    assert(gap >= -1 && gap <= 16, 'V5 gap between search and filtered results: ' + gap);
  }
}
async function snapshot(page, name) {
  const x = await page.evaluate(() => ({
    viewport: document.documentElement.clientWidth,
    doc: document.documentElement.scrollWidth,
    body: document.body.scrollWidth,
  }));
  assert(x.doc <= x.viewport + 1 && x.body <= x.viewport + 1,
    name + ': horizontal overflow ' + JSON.stringify(x));
  assert(await page.getByRole('heading', { name: 'Каталог', exact: true }).isVisible(),
    name + ': missing catalog heading');
  await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'search-' + name + '.png');
  if (manualVisualReviewEnabled()) await page.screenshot({ path: path.join(shots, 'search-' + name + '.png'), fullPage: true });
}
// SEARCH-V2.1: verify the approved shared shell on the actual SSR page.
async function assertHeaderContrast(page, viewport) {
  const ratio = await page.locator('.site-header__login').evaluate(node => {
    const luminance = value => {
      const channels = value.match(/[\d.]+/g).slice(0, 3).map(n => {
        const c = Number(n) / 255;
        return c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4;
      });
      return .2126 * channels[0] + .7152 * channels[1] + .0722 * channels[2];
    };
    const css = getComputedStyle(node);
    const fg = luminance(css.color);
    const bg = luminance(css.backgroundColor);
    return (Math.max(fg, bg) + .05) / (Math.min(fg, bg) + .05);
  });
  assert(ratio >= 4.5, viewport + ': header login contrast ' + ratio.toFixed(2));
}
async function verifyHeaderGeometry(page, viewport) {
  const reply = await page.goto(base + '/catalog', { waitUntil: 'load' });
  assert(reply && reply.status() === 200, viewport + ': signed-in catalogue unavailable');
  const metrics = await page.evaluate(() => {
    const nick = document.querySelector('.site-header__profile-name');
    if (!nick) throw new Error('verified profile nickname missing');
    const selectors = [
      '.site-header-search', '.site-header__profile',
      '.site-appearance__trigger', '.site-account-menu',
    ];
    const bounds = () => selectors.map(selector => {
      const rect = document.querySelector(selector)?.getBoundingClientRect();
      return rect ? [rect.x, rect.y, rect.width, rect.height] : [0, 0, 0, 0];
    });
    const saved = nick.textContent;
    nick.textContent = 'Мария';
    const short = bounds();
    nick.textContent = 'Алексей';
    const other = bounds();
    nick.textContent = 'ОченьДлинныйНик'.repeat(12);
    const long = bounds();
    const hidden = getComputedStyle(nick).display === 'none';
    const clipped = nick.scrollWidth > nick.clientWidth &&
      getComputedStyle(nick).textOverflow === 'ellipsis';
    nick.textContent = saved;
    const shift = Math.max(...short.flatMap((row, i) =>
      row.flatMap((n, j) => [Math.abs(n - other[i][j]), Math.abs(n - long[i][j])])
    ));
    return { shift, hidden, clipped, width: innerWidth };
  });
  assert(metrics.shift <= .1, viewport + ': nickname shifted header ' + JSON.stringify(metrics));
  assert(metrics.width <= 900 ? metrics.hidden : metrics.clipped,
    viewport + ': long nickname does not obey fixed-slot contract ' + JSON.stringify(metrics));
  console.log('SEARCH_V2_HEADER ' + viewport + ' PASS shift_px=' + metrics.shift);
}
async function verifyQuickSearch(page, id, viewport, expected) {
  const input = page.locator('#tor-header-search');
  const q = 'Книга поиска F03 ' + viewport;
  assert(await input.getAttribute('role') === 'combobox',
    viewport + ': interactive header was not initialized under real CSP');
  const response = page.waitForResponse(reply => {
    const url = new URL(reply.url());
    return url.pathname === '/api/v1/search/suggestions' && url.searchParams.get('q') === q;
  }, { timeout: 10000 });
  await input.fill(q);
  const reply = await response;
  assert(reply.status() === 200, viewport + ': quick suggestion HTTP ' + reply.status());
  const books = await reply.json();
  assert(Array.isArray(books) && books.length <= 8,
    viewport + ': quick suggestion limit/shape violated');
  assert(books.some(book => book.id === id) === expected,
    viewport + ': quick suggestion visibility differs from live publication');
  const panel = page.locator('#tor-header-suggestions');
  const hit = panel.locator('a[href="/books/' + id + '"]');
  const all = panel.locator('.site-header-search__all');
  await all.waitFor({ state: 'visible', timeout: 10000 });
  assert((await hit.count() === 1) === expected,
    viewport + ': incorrect suggestion rendered');
  if (expected) {
    assert(await hit.isVisible(), viewport + ': published quick result invisible');
    assert((await hit.innerText()).includes('Глав: 1'),
      viewport + ': actual published chapter metadata missing');
    const footer = new URL(await all.getAttribute('href'), base);
    assert(footer.searchParams.get('q') === q && footer.searchParams.get('sort') === 'relevance',
      viewport + ': quick/full result link diverges');
    await input.press('ArrowDown');
    assert(await panel.locator('[aria-selected="true"]').count() === 1,
      viewport + ': quick keyboard selection missing');
    if (manualVisualReviewEnabled()) await page.screenshot({ path: path.join(shots, 'search-quick-' + viewport + '.png') });
  }
  await input.press('Escape');
  assert(await panel.isHidden(), viewport + ': Escape did not dismiss suggestions');
  console.log('SEARCH_V2_QUICK ' + viewport + ' PASS published=' + expected);
}
// H-10: inspect the real PostgreSQL-backed BookCard, not an injected HTML
// mock. V5 retains 2:3 covers, two-line titles and live genre/chapter facts.
async function verifyOriginalBookCard(page, id, viewport) {
  const link = bookLink(page, id);
  assert(await link.isVisible(), viewport + ': real published book card not visible');
  const card = page.locator('.book-mini-card[data-catalog-meta]').filter({ has: link });
  assert(await card.count() === 1, viewport + ': enriched card missing or repeated');
  const metadata = (await card.locator('.book-mini-card__meta').innerText()).toLowerCase();
  assert(metadata.includes('фэнтези') && metadata.includes('приключения'),
    viewport + ': approved public genres missing');
  assert(!(await card.innerText()).includes('АвторПоиска'),
    viewport + ': original author must be searchable but not displayed on V5 cards');
  assert(await card.locator('.catalog-v5__chapters').innerText() === '1 гл.',
    viewport + ': chapter count does not match the real published fixture');
  const text = await card.innerText();
  assert(!text.includes('Язык:') && !text.includes('Жанры:') &&
    !text.includes('Лайков:') && !text.includes('Комментарии:'),
    viewport + ': invented metadata is polluting NEwBOO book card');
  const dimensions = await card.evaluate(node => {
    const cover = node.querySelector('.book-mini-card__cover');
    const title = node.querySelector('.book-mini-card__title');
    const author = node.querySelector('.book-mini-card__meta');
    const c = cover.getBoundingClientRect();
    const titleCss = getComputedStyle(title);
    const authorCss = getComputedStyle(author);
    return {
      ratio: c.width / c.height,
      titleClamp: titleCss.webkitLineClamp,
      titleOverflow: titleCss.overflow,
      authorOverflow: authorCss.textOverflow,
      authorWhiteSpace: authorCss.whiteSpace,
      container: node.getBoundingClientRect().toJSON(),
      viewport: document.documentElement.clientWidth,
      cardColor: getComputedStyle(node).backgroundColor,
      coverColor: getComputedStyle(cover).backgroundColor,
    };
  });
  assert(Math.abs(dimensions.ratio - 2 / 3) < 0.035,
    viewport + ': original NEwBOO 2:3 book cover lost');
  assert(dimensions.titleClamp === '2' && dimensions.titleOverflow === 'hidden',
    viewport + ': original two-line BookCard title lost');
  assert(dimensions.authorOverflow === 'ellipsis' &&
    dimensions.authorWhiteSpace === 'nowrap',
    viewport + ': bounded genre metadata ellipsis lost');
  assert(dimensions.container.right <= dimensions.viewport + 1,
    viewport + ': BookCard extends outside viewport');

  await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'newboo-book-card-' + viewport + '-light.png');
  if (manualVisualReviewEnabled()) await page.screenshot({
    path: path.join(shots, 'newboo-book-card-' + viewport + '-light.png'),
    fullPage: true,
  });
  await page.emulateMedia({ colorScheme: 'dark' });
  await assertHeaderContrast(page, viewport + '-dark-switch');
  const dark = await card.evaluate(node => {
    const c = node.querySelector('.book-mini-card__cover');
    return getComputedStyle(c).backgroundColor;
  });
  assert(dark !== dimensions.coverColor,
    viewport + ': NEwBOO BookCard dark background tokens not applied');
  await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'newboo-book-card-' + viewport + '-dark.png');
  if (manualVisualReviewEnabled()) await page.screenshot({
    path: path.join(shots, 'newboo-book-card-' + viewport + '-dark.png'),
    fullPage: true,
  });
  await page.emulateMedia({ colorScheme: 'light' });
  await assertHeaderContrast(page, viewport + '-light-switch');
}

// Loop 02 V1: discovery is not successful just because a card was clicked.
// Only a trusted, idempotent ChapterCompletedV1 counts as meaningful_read_v1.
// Exercise guest search -> book -> public free sample, then the same reader
// registering and completing a chapter through the real authenticated form.
async function discoveryToMeaningfulRead(browser, viewport, width, height, bookId, filters) {
  const context = await browser.newContext({ viewport: { width, height } });
  try {
    const reader = await context.newPage();
    await search(reader, filters);
    assert(await bookLink(reader, bookId).isVisible(),
      viewport + ': discoverable book missing before reading');
    await bookLink(reader, bookId).click();
    await reader.waitForURL(base + '/books/' + bookId);
    const start = reader.getByRole('link', { name: 'Начать чтение', exact: true });
    assert(await start.isVisible(), viewport + ': missing free reading entry');
    const href = await start.getAttribute('href');
    assert(/^\/reader\/[1-9][0-9]*$/.test(href || ''),
      viewport + ': free sample must link to a public chapter');
    const chapterId = href.split('/').pop();
    const privatePath = '/read/' + chapterId;
    await start.click();
    await reader.waitForURL(base + href);
    assert(await reader.getByText('Настоящая публикация через PostgreSQL.').isVisible(),
      viewport + ': public free sample not readable');
    assert(await reader.getByRole('button', { name: 'Глава прочитана' }).count() === 0,
      viewport + ': anonymous sample must not create trusted completion');
    assert(pg('SELECT count(*) FROM reader_chapter_completions WHERE chapter_id=' + chapterId) === '0',
      viewport + ': chapter GET was misclassified as meaningful reading');
    await require('./ui_shell_audit.cjs').measureRegisteredCapture(reader, 'loop-02-' + viewport + '-public-sample.png');
    if (manualVisualReviewEnabled()) await reader.screenshot({
      path: path.join(shots, 'loop-02-' + viewport + '-public-sample.png'),
      fullPage: true,
    });

    // A real guest link keeps the chapter target through login and registration.
    const enterPrivate = reader.getByRole('link', {
      name: 'Отметить главу прочитанной и попросить продолжение',
    });
    assert(await enterPrivate.isVisible(), viewport + ': guest completion CTA missing');
    await enterPrivate.click();
    await reader.waitForURL(url => {
      const current = new URL(url);
      return current.pathname === '/login' &&
        current.searchParams.get('next') === privatePath;
    });
    const registerLink = reader.getByRole('link', { name: 'Зарегистрироваться' });
    assert(await registerLink.getAttribute('href') === '/register?next=' + privatePath,
      viewport + ': registration link lost the trusted chapter destination');
    await registerLink.click();
    await reader.waitForURL(url => {
      const current = new URL(url);
      return current.pathname === '/register' &&
        current.searchParams.get('next') === privatePath;
    });
    const email = 'loop2.reader.' + viewport + '.' + Date.now() + '@example.test';
    const password = randomBytes(24).toString('base64url');
    await reader.getByLabel('Электронная почта').fill(email);
    await reader.getByLabel('Пароль (8–128 символов)').fill(password);
    await reader.getByLabel('Повторите пароль', { exact: true }).fill(await reader.getByLabel('Пароль (8–128 символов)', { exact: true }).inputValue());
    await reader.getByRole('button', { name: 'Создать учётную запись' }).click();
    await reader.waitForURL(base + privatePath);
    assert(await reader.getByText('Настоящая публикация через PostgreSQL.').isVisible(),
      viewport + ': authenticated reader lost the discovered text');
    const completed = reader.getByRole('button', { name: 'Глава прочитана' });
    assert(await completed.isVisible(), viewport + ': no trusted completion action');
    await Promise.all([
      reader.waitForURL(url => {
        const target = new URL(url);
        return target.pathname === '/me/rankings' ||
          (target.pathname === privatePath && target.hash === '#continuation');
      }),
      completed.click(),
    ]);
    assert(pg('SELECT count(*) FROM reader_chapter_completions WHERE chapter_id=' + chapterId) === '1',
      viewport + ': discovery did not produce exactly one durable completion');
    assert(pg("SELECT count(*) FROM outbox_events WHERE event_type='ChapterCompletedV1' " +
      "AND dedupe_key LIKE 'chapter-completed:%:" + chapterId + "'") === '1',
      viewport + ': meaningful read fact missing or duplicated in outbox');
    await reader.goto(base + privatePath);
    assert(await reader.getByText('Глава уже отмечена прочитанной.', { exact: false }).isVisible(),
      viewport + ': completed reader state not restored');
    assert(pg('SELECT count(*) FROM reader_chapter_completions WHERE chapter_id=' + chapterId) === '1',
      viewport + ': repeat chapter GET duplicated a meaningful read');

    // An existing account also retains the exact same chapter after login.
    await reader.goto(base + '/me');
    assert(await reader.locator('.account-sidebar form[action="/logout"]').count() === 0,
      viewport + ': logout must not appear in account section navigation');
    await reader.locator('.site-account-menu__trigger').click();
    const headerLogoutForm = reader.locator('#tor-account-menu form[action="/logout"]');
    assert(await headerLogoutForm.locator('input[name="csrf_token"]').count() === 1,
      viewport + ': global logout must retain CSRF');
    await headerLogoutForm.getByRole('button', { name: 'Выйти', exact: true }).click();
    await reader.waitForURL(base + '/login');
    await reader.goto(base + href);
    await reader.getByRole('link', {
      name: 'Отметить главу прочитанной и попросить продолжение',
    }).click();
    await reader.waitForURL(url => {
      const current = new URL(url);
      return current.pathname === '/login' &&
        current.searchParams.get('next') === privatePath;
    });
    await reader.getByLabel('Электронная почта').fill(email);
    await reader.getByLabel('Пароль').fill(password);
    await reader.getByRole('button', { name: 'Войти', exact: true }).click();
    await reader.waitForURL(base + privatePath);
    assert(await reader.getByText('Глава уже отмечена прочитанной.', { exact: false }).isVisible(),
      viewport + ': reader login did not restore completed state');
    assert(pg('SELECT count(*) FROM reader_chapter_completions WHERE chapter_id=' + chapterId) === '1',
      viewport + ': reader login duplicated a completion');
    for (const [state, expected] of [['read', true], ['unread', false], ['reading', false]]) {
      const result = await reader.goto(base + '/catalog?' + new URLSearchParams({ ...filters, library: state }));
      assert(result.status() === 200 && (await bookLink(reader, bookId).count() === 1) === expected,
        viewport + ': completed book in wrong reading state ' + state);
      if (expected) assert(await reader.locator('.catalog-v5__reader').getByText('Прочитано 1/1').isVisible(),
        viewport + ': completed count absent from real catalog');
    }
    console.log('TOR Loop 02 ' + viewport +
      ' PASS: guest discovery -> public sample -> authenticated ChapterCompletedV1 exactly once');
  } finally {
    await context.close();
  }
}

async function draftBook(page, viewport) {
  const title = 'Книга поиска F03 ' + viewport;
  await registerFixture(page, base, 'f03.browser.' + viewport + '@example.test', randomBytes(24).toString('base64url'));
  require('./book_creation_permission_ci.cjs').grantBookCreationForIsolatedCi('f03.browser.' + viewport + '@example.test');

  await page.goto(base + '/me/books/new');
  await page.getByLabel('Название книги').fill(title);
  assert(await page.locator('#book-original-title').isVisible(), 'metadata must be visible in the unified form');
  await page.getByRole('tab', { name: 'Источники', exact: true }).click();
  await page.getByLabel('Автор произведения (необязательно)').fill('АвторПоиска');
  await page.getByLabel('Жанры через запятую (до 16)').fill('Фэнтези, Приключения');
  await page.getByLabel('Теги через запятую (до 16)').fill('f02tag-' + viewport);
  await page.getByLabel('Фэндомы через запятую (до 16)').fill('f02fandom-' + viewport);
  await page.getByRole('tab', { name: 'Основное', exact: true }).click();
  await page.getByLabel('Язык', { exact: true }).fill('ru');
  await page.getByRole('button', { name: 'Создать книгу' }).click();
  await page.waitForURL(url => /^\/books\/\d+$/.test(url.pathname));
  const id = page.url().split('/').pop();
  assert(/^[1-9][0-9]*$/.test(id), 'author did not create canonical book ID');

  await page.getByRole('link', { name: 'Добавить главу' }).click();
  await page.waitForURL('**/chapters/new');
  assert(await page.getByLabel('Номер главы').inputValue() === '1',
    viewport + ': automatic search fixture chapter number must be 1');
  await page.getByLabel('Название главы').fill('Открытая глава для поиска');
  await page.getByLabel('Текст главы').fill('Настоящая публикация через PostgreSQL.');
  await page.getByRole('button', { name: 'Сохранить главу' }).click();
  await page.waitForURL(base + '/books/' + id);
  assert(await page.getByRole('button', { name: 'Опубликовать книгу' }).count() === 0,
    'unexpected manual publication action');
  return id;
}

(async () => {
  assert(pg('SELECT current_database()') === 'tor_ci', 'refusing non-test database');
  const browser = await chromium.launch({ headless: true });
  try {
    for (const [viewport, width, height] of [['desktop', 1440, 900], ['mobile', 390, 844]]) {
      const author = await browser.newContext({ viewport: { width, height } });
      const guestContext = await browser.newContext({ viewport: { width, height } });
      const page = await author.newPage();
      const guest = await guestContext.newPage();
      try {
        const id = await draftBook(page, viewport);
        const filters = {
          q: 'АвторПоиска', genre: 'фэнтези', language: 'ru',
          tag: 'f02tag-' + viewport, fandom: 'f02fandom-' + viewport,
        };
        await search(guest, filters);
        assert(await bookLink(guest, id).count() === 0, viewport + ': draft leaked to HTML');
        assert(!(await apiHas(guest, id, filters)), viewport + ': draft leaked to JSON');
        // The searched URL can echo its explicitly supplied selection. Check
        // the unfiltered public taxonomy, not the caller's own query string.
        await guest.goto(base + '/catalog', { waitUntil: 'load' });
        assert(await guest.locator('#book-tag option[value="f02tag-' + viewport + '"]').count() === 0,
          viewport + ': private tag leaked to public options');

        assert(await page.getByRole('heading', { name: 'Ожидает модерации', exact: true }).isVisible(),
          viewport + ': pending owner view lost review status');
        const beforeApproval = await guest.request.get(base + '/books/' + id);
        assert(beforeApproval && beforeApproval.status() === 404,
          viewport + ': author release bypassed mandatory site review');
        await search(guest, filters);
        assert(await bookLink(guest, id).count() === 0,
          viewport + ': pending book leaked into public search');
        approvePendingBookForIsolatedCi(id);
        const approved = await page.goto(base + '/books/' + id);
        assert(approved && approved.status() === 200,
          viewport + ': site-approved book is not publicly visible');
        await search(guest, filters);
        assert(await bookLink(guest, id).isVisible(), viewport + ': public book not found');
        await verifyOriginalBookCard(guest, id, viewport);
        await verifyHeaderGeometry(page, viewport);
        await verifyQuickSearch(guest, id, viewport, true);
        const advanced = new URLSearchParams({
          q: 'Книга поиска F03 ' + viewport,
          min_chapters: '1', max_chapters: '1', price: 'free_only',
          price_min: '0,00', price_max: '0', view: 'list', sort: 'relevance',
          include_genres: 'фэнтези,приключения', exclude_fandoms: 'not-this-fandom'
        });
        const selected = await guest.goto(base + '/catalog?' + advanced);
        assert(selected.status() === 200 && await bookLink(guest, id).isVisible(),
          viewport + ': advanced intersection lost published book');
        assert(await guest.locator('select[name="library"]').count() === 0,
          viewport + ': anonymous library controls');
        for (const [query, status] of [['library=saved', 403], ['age=adult', 403],
          ['price_min=1&price_max=0.99', 400], ['price_min=1.255', 400]]) {
          const denied = await guest.request.get(base + '/catalog?' + query);
          assert(denied.status() === status, viewport + ': invalid selection ' + query);
        }
        advanced.set('library', 'unread');
        const own = await page.goto(base + '/catalog?' + advanced);
        assert(own.status() === 200 && await bookLink(page, id).isVisible(),
          viewport + ': signed unread facet did not return the new book');
        assert((own.headers()['cache-control'] || '').includes('no-store'),
          viewport + ': personal catalog must not be cached');
        assert(await page.locator('#catalog-library').inputValue() === 'unread',
          viewport + ': selected reading state missing');
        await search(guest, filters);
        const native = await browser.newContext({
          viewport: { width, height }, javaScriptEnabled: false,
        });
        try {
          const nativePage = await native.newPage();
          await search(nativePage, filters);
          assert(await bookLink(nativePage, id).isVisible(), 'native filters failed without JS');
          const disclosure = nativePage.locator('.catalog-filters__advanced');
          await disclosure.locator('summary').press('Enter');
          assert(!(await disclosure.evaluate(el => el.open)), 'keyboard did not collapse filters');
          assert(await nativePage.getByLabel('Язык перевода').inputValue() === 'ru',
            'collapsing native filters discarded the selected language');
          await snapshot(nativePage, viewport + '-native-filters-collapsed');
        } finally {
          await native.close();
        }
        await discoveryToMeaningfulRead(browser, viewport, width, height, id, filters);
        assert(await apiHas(guest, id, filters), viewport + ': public JSON not found');
        assert(await guest.locator('#book-tag option[value="f02tag-' + viewport + '"]').count() === 1,
          viewport + ': published tag missing from options');
        await search(guest, { ...filters, tag: 'not-the-tag' });
        assert(await bookLink(guest, id).count() === 0, viewport + ': wrong tag matched');
        await search(guest, { ...filters, fandom: 'not-the-fandom' });
        assert(await bookLink(guest, id).count() === 0, viewport + ': wrong fandom matched');
        await search(guest, filters);
        // F-02: real HTML total must agree with the explicitly requested API total.
        const countRes = await guest.request.get(
          base + '/api/v1/search/books?' +
          new URLSearchParams({ ...filters, sort: 'newest', include_total: 'true' })
        );
        assert(countRes.status() === 200, 'F02 count HTTP failed');
        const count = await countRes.json();
        assert(Number.isSafeInteger(count.total) && count.total >= 1,
          viewport + ': F02 count missing');
        assert((await guest.locator('.catalog-result-count').innerText()) ===
          'Найдено книг: ' + count.total,
          viewport + ': F02 HTML and JSON totals differ');
        await snapshot(guest, viewport + '-published');
        // F-04: the homepage uses the same live public rows, not cached draft metadata.
        const homeResponse = await guest.goto(base + '/', { waitUntil: 'load' });
        assert(homeResponse && homeResponse.status() === 200, viewport + ': homepage unavailable');
        // Sparse inventories may omit a genre shelf rather than repeat a book.
        const organic = guest.locator(
          '[data-tor-home-blocks] > [data-tor-home-block]:not([data-tor-home-block="editorial"])');
        // HOME-V10 release rows, ranking and active-reading cards have their
        // own geometry. Use the actual FLOW book navigation contract rather
        // than the old mini-card CSS class to count every organic book.
        const hrefs = await organic.locator('a[data-flow-link][href^="/books/"]')
          .evaluateAll(nodes => nodes.map(node => node.getAttribute('href')));
        assert(hrefs.filter(href => href === '/books/' + id).length === 1,
          viewport + ': published book missing or repeated in organic shelves ' + JSON.stringify(hrefs));
        assert(new Set(hrefs).size === hrefs.length,
          viewport + ': duplicate organic homepage book');
        const genres = await organic.locator('.home-genre-section').evaluateAll(nodes =>
          nodes.map(node => node.querySelectorAll('.book-mini-card__link').length));
        assert(genres.length <= 3 && genres.every(count => count >= 1 && count <= 4),
          viewport + ': empty or oversized genre shelf');
        await search(guest, filters);

        // F-02: lexical sorting is a real catalog control, not just an API flag.
        for (const sort of ['title', 'author']) {
          await guest.getByLabel('Сортировка').selectOption(sort);
          await guest.getByRole('button', { name: 'Найти', exact: true }).click();
          await guest.waitForLoadState('load');
          assert(new URL(guest.url()).searchParams.get('sort') === sort,
            viewport + ': lexical sort not applied');
          assert(await bookLink(guest, id).isVisible(),
            viewport + ': matching book vanished after ' + sort + ' sort');
        }

        // Switch language in the search FORM; the canonical translation language is immutable.
        await search(guest, { ...filters, language: 'en' });
        assert(await bookLink(guest, id).count() === 0, viewport + ': wrong language match');
        await search(guest, filters);
        assert(await bookLink(guest, id).isVisible(), viewport + ': language reselect failed');

        // No public metadata-edit UI exists yet. Simulate a B-owned committed
        // genre change against the disposable database; verify live F projection.
        changeBook(id, 'genre');
        await guest.reload({ waitUntil: 'load' });
        assert(await bookLink(guest, id).count() === 0, viewport + ': old genre leaked');
        const detective = { ...filters, genre: 'детектив' };
        await search(guest, detective);
        assert(await bookLink(guest, id).isVisible(), viewport + ': new genre missing');
        assert(await apiHas(guest, id, detective), viewport + ': updated genre missing from JSON');
        await snapshot(guest, viewport + '-genre-updated');

        for (const phase of ['hold', 'draft', 'deleted']) {
          changeBook(id, phase);
          if (phase === 'draft') {
            assert(pg("SELECT visibility FROM books WHERE id=" + id) === 'draft',
              viewport + ': removing hold must preserve an explicit return to draft');
            assert(pg("UPDATE books SET visibility_status=visibility_status WHERE id=" + id
              + " AND source_identity LIKE 'manual:%'") === 'UPDATE 1',
              viewport + ': fixture status resave failed');
            assert(pg("SELECT visibility FROM books WHERE id=" + id) === 'draft',
              viewport + ': resaving an unchanged status must not publish the book');
          }
          if (phase === 'hold') {
            await verifyQuickSearch(guest, id, viewport, false);
            const home = await guest.goto(base + '/', { waitUntil: 'load' });
            assert(home && home.status() === 200, viewport + ': homepage after hold unavailable');
            assert(await guest.locator('a[href="/books/' + id + '"]').count() === 0,
              viewport + ': revoked book leaked into homepage/genre shelves');
            await guest.goto(base + '/catalog?' + new URLSearchParams(detective));
          }
          await guest.reload({ waitUntil: 'load' });
          assert(await bookLink(guest, id).count() === 0, viewport + ': ' + phase + ' in HTML');
          assert(!(await apiHas(guest, id, detective)), viewport + ': ' + phase + ' in JSON');
          const forbidden = await guest.goto(base + '/books/' + id);
          assert(forbidden && forbidden.status() === 404,
            viewport + ': ' + phase + ' public book detail accessible');
          await guest.goto(base + '/catalog?' + new URLSearchParams(detective));
        }
        console.log('F03/F02 search ' + viewport + ' PASS: publication, author/genre/language/tag/fandom, revocation');
      } finally {
        await author.close();
        await guestContext.close();
      }
    }
  } finally {
    await browser.close();
  }
})().catch(err => {
  console.error(err.stack || err);
  process.exitCode = 1;
});
