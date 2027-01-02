const { registerFixture } = require('./browser_auth_fixture.cjs');
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// H-09/S023: actual desktop+mobile owner file -> preview -> PG draft import.
const { chromium } = require('playwright');
const fs = require('node:fs');
const path = require('node:path');
const { approvePendingBookForIsolatedCi } = require('./site_moderation_ci.cjs');
const base = 'http://127.0.0.1:3098';
const out = process.env.TOR_AUTHOR_SHOTS || 'author-chapter-shots';
fs.mkdirSync(out, { recursive: true });

function assert(ok, why) {
  if (!ok) throw new Error(why);
}

async function openLegacy(page,id) {
  const url=base+'/me/books/'+id+'/chapters/import';
  await page.waitForURL(url);
  assert(await page.locator('#chapter-import').getAttribute('data-local-preview')==='true',
    'canonical owner import must open local TXT');
  await page.waitForFunction(()=>!document.getElementById('chapter-import-file').disabled);
  await page.locator('#chapter-import-format-switch').click();
  await page.waitForURL(url+'?view=legacy');
  await page.waitForFunction(()=>!document.getElementById('chapter-import-file').disabled);
}

async function inspectImportWorkspace(page, name, width, height) {
  assert(await page.locator('.account-sidebar').count() === 1,
    name + ': import page lost shared account navigation');
  assert(await page.locator('.dashboard-nav a[href="/me/books"][aria-current="location"]').count() === 1,
    name + ': importer must identify the book list as parent, not current page');
  assert(await page.locator('.dashboard-nav a[aria-current="page"]').count() === 0,
    name + ': importer must not activate a second account destination');
  assert(await page.locator('#chapter-import').count() === 1,
    name + ': importer root missing');
  assert(await page.locator('#chapter-import-preview').isDisabled() &&
    await page.locator('#chapter-import-confirm').isDisabled(),
    name + ': preview or confirmation enabled before file selection');
  assert(await page.locator('#chapter-import-cancel').isHidden(),
    name + ': cancel button visible before creating a job');
  assert(await page.locator('#chapter-import-restart').isHidden(),
    name + ': restart link visible before a terminal job');
  const headings = ['author-import-file-heading',
    'author-import-preview-heading', 'author-import-confirm-heading'];
  const positions = [];
  for (const id of headings) {
    const heading = page.locator('#' + id);
    assert(await heading.isVisible(), name + ': import stage missing: ' + id);
    positions.push((await heading.boundingBox()).y);
  }
  assert(positions[0] < positions[1] && positions[1] < positions[2],
    name + ': import stages are not in file-preview-confirm order');
  for (const size of name === 'desktop' ? [1440, 768, 390] : [390]) {
    await page.setViewportSize({ width: size, height: 844 });
    for (const scheme of ['light', 'dark']) {
      await page.emulateMedia({ colorScheme: scheme });
      const sizes = await page.evaluate(() => ({
        doc: document.documentElement.scrollWidth,
        body: document.body.scrollWidth,
        viewport: document.documentElement.clientWidth,
      }));
      assert(sizes.doc <= sizes.viewport + 1 && sizes.body <= sizes.viewport + 1,
        name + '/' + size + '/' + scheme + ': import page overflows: ' + JSON.stringify(sizes));
      await require('./enot_stackable_header.cjs').assertStackableHeader(
        page,'.author-import-page__steps',name+'/import/'+size+'/'+scheme);
      const {assertFormControl,assertFormPanel}=require('./enot_form_roles.cjs');
      const formLabel=name+'/import/'+size+'/'+scheme;
      await assertFormControl(page,'label.ui-file-trigger',null,formLabel+'/file');
      await require('./ui_file_controls.cjs').assertFileControls(page,formLabel+'/file');
      await assertFormControl(page,'#chapter-import-encoding','label[for="chapter-import-encoding"]',formLabel+'/encoding');
      await assertFormControl(page,'#chapter-import-preview',null,formLabel+'/preview');
      await assertFormControl(page,'#chapter-import-confirm',null,formLabel+'/confirm');
      await assertFormPanel(page,'section[aria-labelledby="author-import-file-heading"]',formLabel+'/file-panel');
      await assertFormPanel(page,'.author-import-page__confirm',formLabel+'/confirm-panel');
      if (size === 1440 || size === 390) {
        await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'chapter-import-' + name + '-' + size + '-' + scheme + '.png');
        if (manualVisualReviewEnabled()) await page.screenshot({
          path: path.join(out, 'chapter-import-' + name + '-' + size + '-' + scheme + '.png'),
          fullPage: true,
        });
      }
    }
  }
  await page.setViewportSize({ width, height });
  await page.emulateMedia({ colorScheme: 'light' });
  const details = page.locator('.author-import-page__editor');
  const summary = details.locator('summary');
  await summary.focus();
  await page.keyboard.press('Enter');
  assert(await details.evaluate(node => node.open),
    name + ': chapter text editor must be keyboard-expandable');
  assert(await page.locator('#chapter-import-text').isVisible(),
    name + ': editable imported text must remain reachable');
  await page.keyboard.press('Enter');
  assert(!await details.evaluate(node => node.open),
    name + ': optional editor must be keyboard-collapsible');

  const file = page.locator('#chapter-import-file');
  const trigger = page.locator('label.ui-file-trigger');
  assert((await trigger.innerText()).trim() === 'Выбрать файл', name + ': initial file button');
  await file.focus();
  assert(await file.evaluate(node => document.activeElement === node), name + ': file input not keyboard focusable');
  const [keyboardChooser] = await Promise.all([page.waitForEvent('filechooser'), page.keyboard.press('Space')]);
  const firstName = 'ui-control-' + 'long-name-'.repeat(12) + '.md';
  const content = Buffer.from('Глава 1: Проверка\nТекст', 'utf8');
  await keyboardChooser.setFiles({ name: firstName, mimeType: 'text/plain', buffer: content });
  await page.waitForFunction(() => !document.getElementById('chapter-import-preview').disabled);
  assert((await trigger.innerText()).trim() === 'Изменить файл', name + ': selected file button');
  assert(!(await page.locator('#chapter-import').innerText()).includes(firstName), name + ': filename leaked');
  const [chooser] = await Promise.all([page.waitForEvent('filechooser'), trigger.click()]);
  await chooser.setFiles({ name: 'replacement.md', mimeType: 'text/plain', buffer: content });
  await page.waitForFunction(() => !document.getElementById('chapter-import-preview').disabled);
  assert((await trigger.innerText()).trim() === 'Изменить файл', name + ': replacement state');
  assert(!(await page.locator('#chapter-import').innerText()).includes('replacement.md'), name + ': replacement filename leaked');
  await file.setInputFiles({name:'wrong-mode.txt',mimeType:'text/plain',buffer:content});
  await page.getByText('Для TXT используйте импорт до 30 МБ по ссылке выше.').waitFor();
  assert(await page.locator('#chapter-import-preview').isDisabled(),name+': legacy controller accepted direct TXT');
  assert(await page.locator('#chapter-import-text').inputValue()==='',name+': legacy TXT content was read');
  await file.setInputFiles([]);
  assert((await trigger.innerText()).trim() === 'Выбрать файл', name + ': reset file button');
  assert(await page.locator('#chapter-import-preview').isDisabled(), name + ': reset did not invalidate preview');
}

// Exercise terminal UI states against the real owner page and real command
// generation, using synthetic read-only status responses. The separate PG
// queue tests still prove actual cancellation, ownership and atomic writes.
async function inspectTerminalRecovery(page, bookId, name) {
  const url = base + '/me/books/' + bookId + '/chapters/import?view=legacy';
  const cases = [
    { id: 910001, state: 'failed', code: 'import_conflict', hint: 'Проверьте номера уже сохранённых глав' },
    { id: 910002, state: 'cancelled', code: null, hint: 'Импорт отменён' },
    { id: 910003, state: 'failed', code: 'unknown_internal_code', hint: 'обратитесь в поддержку' },
  ];
  for (const fixture of cases) {
    const statusUrl = base + '/me/books/' + bookId + '/chapters/import-jobs/' + fixture.id;
    const reply = route => route.fulfill({ json: {
      job_id: fixture.id, status: fixture.state, attempts: 1,
      saved_count: 0, error_code: fixture.code, book_url: null,
    } });
    await page.route(statusUrl, reply);
    try {
      await page.goto(url + '&job=' + fixture.id);
      const restart = page.getByRole('link', { name: 'Начать новый импорт', exact: true });
      await restart.waitFor({ state: 'visible' });
      const oldKey = await page.locator('#chapter-import-command').inputValue();
      assert(await page.locator('#chapter-import-status').textContent().then(s =>
        s.includes(fixture.hint) && (!fixture.code || !s.includes(fixture.code))),
        name + ': terminal import must explain a safe next action without internal error codes');
      assert(await page.locator('#chapter-import-confirm').isDisabled(),
        name + ': terminal command must not be submitted again');
      assert(await page.locator('#chapter-import-cancel').isHidden(),
        name + ': terminal command still offers cancellation');
      await restart.click();
      await page.waitForURL(url);
      await page.waitForFunction(()=>!document.getElementById('chapter-import-file').disabled);
      assert(await page.locator('#chapter-import-command').inputValue() !== oldKey,
        name + ': new import reused the terminal command key');
      assert(await page.locator('#chapter-import-file').isEnabled() &&
        await page.locator('#chapter-import-restart').isHidden(),
        name + ': fresh importer not ready for file selection');
    } finally {
      await page.unroute(statusUrl, reply);
    }
  }
}

function crc32(input) {
  let crc = 0xffffffff;
  for (const value of input) {
    crc ^= value;
    for (let bit = 0; bit < 8; bit++) {
      crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0);
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

// Small valid DOCX stored ZIP fixture without a third-party JS ZIP package.
function makeZip(members) {
  const localParts = [];
  const centralParts = [];
  let offset = 0;
  let cdSize = 0;
  for (const [filename, text] of members) {
    const name = Buffer.from(filename);
    const bytes = Buffer.from(text, 'utf8');
    const crc = crc32(bytes);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(bytes.length, 18);
    local.writeUInt32LE(bytes.length, 22);
    local.writeUInt16LE(name.length, 26);
    localParts.push(local, name, bytes);

    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(bytes.length, 20);
    central.writeUInt32LE(bytes.length, 24);
    central.writeUInt16LE(name.length, 28);
    central.writeUInt32LE(offset, 42);
    centralParts.push(central, name);
    cdSize += central.length + name.length;
    offset += local.length + name.length + bytes.length;
  }
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(members.length, 8);
  end.writeUInt16LE(members.length, 10);
  end.writeUInt32LE(cdSize, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...localParts, ...centralParts, end]);
}

function makeDocxXml(xml) {
  return makeZip([
    ['[Content_Types].xml', '<Types/>'],
    ['word/document.xml', xml],
  ]);
}

(async () => {
  const browser = await chromium.launch({ headless: true });
  try {
    for (const [name, width, height] of [['desktop', 1440, 900], ['mobile', 390, 844]]) {
      const context = await browser.newContext({ viewport: { width, height } });
      try {
        const page = await context.newPage();
        await registerFixture(page, base, 'h09.import.' + name + '@example.test', 'H09ImportBrowser2026');
        assert((await page.request.get(base + '/me/books/new')).status() === 403,
          name + ': ungranted fixture unexpectedly allowed to create books');
        require('./book_creation_permission_ci.cjs').grantBookCreationForIsolatedCi('h09.import.' + name + '@example.test');
        await page.reload();
        const navigation = await require('./workspace_navigation.cjs').openAccountNavigation(page);
        const authorGroup = navigation.locator('details').filter({ has: page.locator('a[href="/me/books"]') });
        assert(await authorGroup.count() === 1, 'author navigation group missing');
        if (!(await authorGroup.evaluate(node => node.open))) await authorGroup.locator('summary').click();
        await authorGroup.getByRole('link', { name: 'Мои книги', exact: true }).click();
        await page.waitForURL('**/me/books');
        await page.locator('.account-main').getByRole('link', { name: 'Создать книгу', exact: true }).click();
        await page.waitForURL('**/me/books/new');
        await page.getByLabel('Название книги').fill('Импортированный сборник ' + name);
        await page.getByLabel('Язык', { exact: true }).fill('ru');
        await page.getByRole('button', { name: 'Создать книгу' }).click();
        await page.waitForURL(url => /^\/books\/\d+$/.test(url.pathname));
        const id = page.url().split('/').pop();
        const importLink = page.getByRole('link', { name: 'Импорт глав из файла' });
        assert(await importLink.isVisible(), name + ': import action missing from draft');
        assert(await page.locator('#chapters .book-chapter-actions').getByRole('link',
          { name: 'Импорт глав из файла', exact: true }).count() === 1,
          name + ': import must be discoverable next to adding a chapter');
        await importLink.click();
        await openLegacy(page,id);
        await inspectImportWorkspace(page, name, width, height);
        await inspectTerminalRecovery(page, id, name);
        assert(await page.getByRole('button', { name: 'Подтвердить и создать главы' }).isDisabled(),
          name + ': save enabled without preview');
        const source =
          '# Глава 1: Начало\nПервый **текст**\n'
          + 'Глава 2: <img src=x onerror=window.importX=1>\nВторой текст';
        await page.locator('#chapter-import-file').setInputFiles({
          name: 'chapters.md',
          mimeType: 'text/plain',
          buffer: Buffer.from(source, 'utf8'),
        });
        await page.getByRole('button', { name: 'Проверить главы' }).click();
        await page.getByText(/Найдено глав: 2/).waitFor();
        assert(await page.getByRole('button', { name: 'Подтвердить и создать главы' }).isEnabled(),
          name + ': clean preview cannot be confirmed');
        assert(await page.locator('#chapter-import-results li').count() === 2,
          name + ': preview lost chapters');
        assert(await page.evaluate(() => window.importX === undefined),
          name + ': imported title executed as HTML');
        await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'chapter-import-' + name + '-preview.png');
        if (manualVisualReviewEnabled()) await page.screenshot({
          path: path.join(out, 'chapter-import-' + name + '-preview.png'),
          fullPage: true,
        });
        await page.getByRole('button', { name: 'Подтвердить и создать главы' }).click();
        await page.waitForURL(base + '/books/' + id);
        assert(await page.getByRole('heading', { name: 'Ожидает модерации', exact: true }).isVisible(),
          name + ': import published the book without consent');
        assert(await page.locator('#chapters .owner-toc-row').filter({
          has: page.locator('.book-detail-v14__number').getByText('1', { exact: true }),
        }).getByText('Глава 1: Начало', { exact: true }).isVisible(),
          name + ': chapter one missing after import');
        assert(await page.locator('#chapters .owner-toc-row').filter({
          has: page.locator('.book-detail-v14__number').getByText('2', { exact: true }),
        }).getByText('Глава 2: <img src=x onerror=window.importX=1>', { exact: true }).isVisible(),
          name + ': chapter two missing after import');
        assert(await page.getByRole('link', { name: /^Редактировать главу [12]$/ }).count() === 2,
          name + ': imported draft chapters cannot be edited');
        await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'chapter-import-' + name + '-saved.png');
        if (manualVisualReviewEnabled()) await page.screenshot({
          path: path.join(out, 'chapter-import-' + name + '-saved.png'),
          fullPage: true,
        });
        // Exercise the new owner preview with saved chapters; the inspection
        // does not confirm the import and must not transmit source data.
        await require('./chapter_import_local_browser.cjs').inspectLocalPreview(page, base, id, name);
        // A genuine Windows-1251 file is not accepted as UTF-8 by default.
        await importLink.click();
        await openLegacy(page,id);
        await page.locator('#chapter-import-file').setInputFiles({
          name: 'chapters-legacy.md', mimeType: 'text/plain',
          buffer: Buffer.from([0xc3,0xeb,0xe0,0xe2,0xe0,0x20,0x33,0x3a,0x20,0xd2,0xf0,0xe5,0xf2,0xfc,0xff,0xa,0xd2,0xe5,0xea,0xf1,0xf2,0x20,0xe2,0x20,0xf1,0xf2,0xe0,0xf0,0xee,0xe9,0x20,0xea,0xee,0xe4,0xe8,0xf0,0xee,0xe2,0xea,0xe5]),
        });
        await page.getByText(/Файл повреждён или имеет другую кодировку/).waitFor();
        assert(await page.getByRole('button', { name: 'Проверить главы' }).isDisabled(),
          name + ': legacy bytes silently accepted as UTF-8');
        await page.getByLabel('Кодировка файла').selectOption('windows-1251');
        await page.getByText(/Файл прочитан/).waitFor();
        await page.getByRole('button', { name: 'Проверить главы' }).click();
        await page.getByText(/Найдено глав: 1/).waitFor();
        assert((await page.locator('#chapter-import-results').innerText()).includes('Третья'),
          name + ': CP1251 title was decoded incorrectly');
        await page.getByRole('button', { name: 'Подтвердить и создать главы' }).click();
        await page.waitForURL(base + '/books/' + id);
        assert(await page.locator('#chapters .owner-toc-row .book-detail-v14__number').filter({ hasText: /^3$/ }).isVisible(),
          name + ': decoded chapter was not saved');

        // Original 350001-byte CP1251 can expand beyond 700000 UTF-8 bytes.
        await importLink.click();
        await openLegacy(page,id);
        await page.getByLabel('Кодировка файла').selectOption('windows-1251');
        await page.locator('#chapter-import-file').setInputFiles({
          name: 'expanded-too-large.md', mimeType: 'text/plain',
          buffer: Buffer.alloc(350001, 0xc0),
        });
        await page.getByText(/После преобразования в UTF-8 текст больше 700 КБ/).waitFor();
        assert(await page.getByRole('button', { name: 'Проверить главы' }).isDisabled(),
          name + ': expanded UTF-8 limit was bypassed');
        // We are already on the importer after the oversized Windows-1251 test.
        // DOCX is validated on preview, then editable before PG confirmation.
        const docx = makeDocxXml(
          '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
          + '<w:body><w:p><w:r><w:t>Глава 4: Ворд</w:t></w:r></w:p>'
          + '<w:p><w:r><w:t>Текст &amp; проверка</w:t></w:r></w:p>'
          + '</w:body></w:document>');
        await page.locator('#chapter-import-file').setInputFiles({
          name: 'chapter.docx',
          mimeType: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
          buffer: docx,
        });
        await page.getByText(/DOCX прочитан/).waitFor();
        await page.getByRole('button', { name: 'Проверить главы' }).click();
        await page.getByText(/Найдено глав: 1/).waitFor();
        const extracted = await page.locator('#chapter-import-text').inputValue();
        assert(extracted.includes('Глава 4: Ворд') && extracted.includes('Текст & проверка'),
          name + ': DOCX extraction lost Russian text or XML entities');
        // The editable text area is intentionally collapsed inside <details>.
        await page.getByText('Исправить текст и ошибочные границы глав перед импортом').click();
        await page.locator('#chapter-import-text').fill(
          extracted.replace('Текст & проверка', 'Текст исправлен автором'));
        assert(await page.getByRole('button', { name: 'Подтвердить и создать главы' }).isDisabled(),
          name + ': changing DOCX text did not revoke preview confirmation');
        await page.getByRole('button', { name: 'Проверить главы' }).click();
        await page.getByText(/Найдено глав: 1/).waitFor();
        await page.getByRole('button', { name: 'Подтвердить и создать главы' }).click();
        await page.waitForURL(base + '/books/' + id);
        assert(await page.locator('#chapters .owner-toc-row .book-detail-v14__number').filter({ hasText: /^4$/ }).isVisible(),
          name + ': extracted DOCX chapter not saved');

        // A ZIP with out-of-order member names must preview in natural order.
        await importLink.click();
        await openLegacy(page,id);
        const zipped = makeZip([
          ['10.txt', 'Глава 10: Десятая\nТекст десятой главы'],
          ['5.txt', 'Глава 5: Пятая\nТекст пятой главы'],
        ]);
        await page.locator('#chapter-import-file').setInputFiles({
          name: 'numbered-chapters.zip', mimeType: 'application/zip',
          buffer: zipped,
        });
        await page.getByText(/ZIP прочитан/).waitFor();
        await page.getByRole('button', { name: 'Проверить главы' }).click();
        await page.getByText(/Найдено глав: 2/).waitFor();
        const titles = await page.locator('#chapter-import-results li strong').allTextContents();
        assert(titles[0].includes('Глава 5') && titles[1].includes('Глава 10'),
          name + ': ZIP members not naturally sorted');
        await page.getByRole('button', { name: 'Подтвердить и создать главы' }).click();
        await page.waitForURL(base + '/books/' + id);
        assert(await page.locator('#chapters .owner-toc-row').filter({
          has: page.locator('.book-detail-v14__number').getByText('5', { exact: true }),
        }).getByText('Глава 5: Пятая', { exact: true }).isVisible()
          && await page.locator('#chapters .owner-toc-row').filter({
            has: page.locator('.book-detail-v14__number').getByText('10', { exact: true }),
          }).getByText('Глава 10: Десятая', { exact: true }).isVisible(),
          name + ': ZIP chapter batch not saved');

        await importLink.click();
        await openLegacy(page,id);
        const unsafe = makeZip([
          ['../escape.txt', 'Глава 6: Опасная\nТекст'],
        ]);
        await page.locator('#chapter-import-file').setInputFiles({
          name: 'unsafe.zip', mimeType: 'application/zip',
          buffer: unsafe,
        });
        await page.getByRole('button', { name: 'Проверить главы' }).click();
        await page.getByText(/Не удалось проверить файл/).waitFor();
        assert(await page.getByRole('button', { name: 'Подтвердить и создать главы' }).isDisabled(),
          name + ': unsafe ZIP unexpectedly enabled confirmation');

        const guest = await browser.newContext({ viewport: { width, height } });
        try {
          const guestPage = await guest.newPage();
          const hidden = await guestPage.goto(base + '/books/' + id);
          assert(hidden && hidden.status() === 404,
            name + ': guest can read imported unpublished chapters');
        } finally {
          await guest.close();
        }

        // Loop 15: an imported translation must become an actual public Book,
        // not merely editable private drafts. Approval remains a separate
        // site-moderator action, simulated only in disposable tor_ci.
        await page.goto(base + '/me/books/' + id);
        await page.waitForURL(base + '/books/' + id);
        assert(await page.getByRole('button', { name: 'Опубликовать книгу' }).count() === 0,
          name + ': unexpected manual publication action');
        assert(await page.getByRole('heading', { name: 'Ожидает модерации', exact: true }).isVisible(),
          name + ': moderation status missing after import');
        assert(await page.locator('#chapters .owner-toc-row').count() === 6,
          name + ': invalid imported chapter count before approval');
        assert(await page.locator('#chapters .book-detail-v14__read').count() === 0,
          name + ': pending import exposed reader links');
        approvePendingBookForIsolatedCi(id);
        const ownerPublic = await page.goto(base + '/books/' + id);
        assert(ownerPublic && ownerPublic.status() === 200, name + ': owner public page unavailable');
        const appendLink = page.getByRole('link', { name: 'Импорт глав из файла', exact: true });
        assert(await appendLink.count() === 1 && await appendLink.isVisible()
          && await appendLink.getAttribute('href') === '/me/books/' + id + '/chapters/import',
          name + ': public owner import action missing');
        await appendLink.click();
        await openLegacy(page,id);
        await page.locator('#chapter-import-file').setInputFiles({
          name: 'append.md', mimeType: 'text/plain',
          buffer: Buffer.from('Глава 11: Новое продолжение\nНовый закрытый текст', 'utf8'),
        });
        await page.getByRole('button', { name: 'Проверить главы' }).click();
        const confirmAppend = page.getByRole('button', { name: 'Подтвердить и создать главы' });
        const delayed = page.locator('#chapter-import-delayed');
        assert(await delayed.isVisible() && !(await delayed.isChecked()),
          name + ': immediate append must be the normal mode');
        await page.getByText(/Найдено глав: 1/).waitFor();
        await delayed.check();
        assert(await confirmAppend.isDisabled(),
          name + ': changing the publication mode did not invalidate the preview');
        await page.getByRole('button', { name: 'Проверить главы' }).click();
        await page.getByText(/Найдено глав: 1/).waitFor();
        // The real server commits before one response is deliberately lost.
        // Leave an unmounted optional queue's real 404 alone.
        const importPost = /\/chapters\/import-(queue|confirm)$/;
        let lost = null;
        let replayed = false;
        async function dropFirstImportResponse(route) {
          const reply = await route.fetch({ maxRetries: 0 });
          if (!reply.ok()) return route.fulfill({ response: reply });
          const payload = route.request().postDataJSON();
          const body = await reply.json();
          if (!lost) {
            lost = { url: route.request().url(), key: payload.command_key,
              fingerprint: payload.fingerprint, body };
            return route.abort('failed');
          }
          assert(lost.url === route.request().url() && lost.key === payload.command_key
            && lost.fingerprint === payload.fingerprint, name + ': retry replaced the approved command');
          if (Object.hasOwn(lost.body, 'job_id')) {
            assert(body.job_id === lost.body.job_id, name + ': retry started a new job');
          } else {
            assert(body.saved === lost.body.saved, name + ': retry changed the result');
          }
          replayed = true;
          return route.fulfill({ response: reply });
        }
        await page.route(importPost, dropFirstImportResponse);
        try {
          await confirmAppend.click();
          await page.getByText('Не обновляйте страницу:', { exact: false }).waitFor();
          assert(lost && !(await confirmAppend.isDisabled()),
            name + ': confirmation did not remain available for the same-form retry');
          await confirmAppend.click();
          await page.waitForURL(base + '/books/' + id);
          assert(replayed, name + ': same-form confirmation did not replay');
          console.log('TOR_IMPORT_LOST_RESPONSE_REPLAY_OK', name,
            Object.hasOwn(lost.body, 'job_id') ? 'queue' : 'sync');
        } finally {
          await page.unroute(importPost, dropFirstImportResponse);
        }
        const pendingAppend = page.locator('#chapters .owner-toc-row').filter({
          has: page.locator('.book-detail-v14__number').getByText('11', { exact: true }),
        });
        assert(await pendingAppend.count() === 1,
          name + ': lost-response replay must not create another chapter');
        assert(await pendingAppend.locator('.owner-toc-status').filter({ hasText: /^(Черновик|В отложке)/ }).isVisible()
          && await pendingAppend.locator('.book-detail-v14__read').count() === 0,
          name + ': delayed append must remain private');

        await page.goto(base + '/me/books/' + id + '/chapters/import?view=legacy');
        await page.waitForFunction(()=>!document.getElementById('chapter-import-file').disabled);
        await page.locator('#chapter-import-file').setInputFiles({
          name: 'immediate.md', mimeType: 'text/plain',
          buffer: Buffer.from('Глава 12: Сразу доступна\nОбычная новая глава', 'utf8'),
        });
        assert(!(await page.locator('#chapter-import-delayed').isChecked()),
          name + ': normal append mode was not restored');
        await page.getByRole('button', { name: 'Проверить главы' }).click();
        await page.getByText(/Найдено глав: 1/).waitFor();
        await page.getByRole('button', { name: 'Подтвердить и создать главы' }).click();
        await page.waitForURL(base + '/books/' + id);
        const publicReader = await browser.newContext({ viewport: { width, height } });
        try {
          const publicPage = await publicReader.newPage();
          const published = await publicPage.goto(base + '/books/' + id);
          assert(published && published.status() === 200,
            name + ': imported book not publicly readable after approval');
          assert(await publicPage.getByRole('heading', {
            name: 'Импортированный сборник ' + name,
          }).isVisible(), name + ': public imported Book title missing');
          const chapterRow = number => publicPage.locator('#chapters .chapter-toc__item').filter({
            has: publicPage.locator('.book-detail-v14__number').getByText(String(number), { exact: true }),
          });
          for (const number of [1, 2, 3, 4, 5, 10, 12]) {
            assert(await chapterRow(number).locator('a.book-detail-v14__read').isVisible(),
              name + ': imported chapter ' + number + ' missing in public TOC');
          }
          assert(await chapterRow(6).count() === 0,
            name + ': rejected unsafe ZIP leaked into publication');
          assert(await publicPage.getByRole('link', { name: /^Импорт глав/ }).count() === 0
            && await publicPage.locator('a[href="/me/books/' + id + '/chapters/import"]').count() === 0,
            name + ': guest received owner import link');
          assert(await chapterRow(11).count() === 0,
            name + ': appended draft leaked into public TOC');
          const first = chapterRow(1).locator('a.book-detail-v14__read');
          const readHref = await first.getAttribute('href');
          assert(new RegExp('^/reader/[1-9][0-9]*$').test(readHref || ''),
            name + ': imported chapter points to invalid public reader route');
          await first.click();
          await publicPage.waitForURL(base + readHref);
          assert(await publicPage.getByText('Первый', { exact: false }).isVisible(),
            name + ': imported TXT chapter body missing from public reader');
          await require('./ui_shell_audit.cjs').measureRegisteredCapture(publicPage, 'chapter-import-' + name + '-public-reader.png');
          if (manualVisualReviewEnabled()) await publicPage.screenshot({
            path: path.join(out, 'chapter-import-' + name + '-public-reader.png'),
            fullPage: true,
          });
        } finally {
          await publicReader.close();
        }
      } finally {
        await context.close();
      }
    }
    console.log('TOR Loop 15 import-to-public-read browser PASS: TXT/MD/DOCX/ZIP, desktop/mobile, moderation, reader');
  } finally {
    await browser.close();
  }
})().catch((error) => { console.error(error); process.exitCode = 1; });
