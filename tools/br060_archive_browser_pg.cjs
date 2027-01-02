'use strict';
const { registerFixture, loginFixture } = require('./browser_auth_fixture.cjs');
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
const { setFixtureDisplayName } = require('./browser_profile_fixture.cjs');
// BR-060: actual Chromium + Rust HTTP + disposable PostgreSQL, no route mocks.
// Owner submits one password-confirmed deletion request; an independent site
// moderator approves through real HTTP before the reader restores pinned V1.
const assert = require('node:assert/strict');
const { chromium } = require('playwright');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs/promises');
const path = require('node:path');
const { createHash } = require('node:crypto');

const base = 'http://127.0.0.1:3098';
const password = 'Br060BrowserArchive2026Pass';
const nonce = (process.env.GITHUB_RUN_ID || 'ci') + '-' + Date.now();
const address = (role) => 'br060.' + role + '.' + nonce + '@example.invalid';
const db = process.env.APP_URL;

// All SQL below mutates disposable fixtures, never production or migrations.
if (process.env.GITHUB_ACTIONS !== 'true' || !db) {
  throw new Error('BR-060 browser fixture requires isolated GitHub CI');
}
const dbUrl = new URL(db);
if (!['postgres:', 'postgresql:'].includes(dbUrl.protocol) ||
    dbUrl.hostname !== '127.0.0.1' || dbUrl.port !== '5432' ||
    dbUrl.pathname !== '/tor_ci' || dbUrl.username !== 'tor_app' ||
    dbUrl.search || dbUrl.hash) {
  throw new Error('Refusing non-disposable database');
}

function pg(command) {
  return execFileSync('psql', [
    '-X', '-A', '-t', '-q', '-v', 'ON_ERROR_STOP=1',
    '--dbname', db, '--command', command,
  ], { encoding: 'utf8', timeout: 15000, stdio: ['ignore', 'pipe', 'pipe'] }).trim();
}

function id(value) {
  const raw = String(value);
  assert.match(raw, /^[1-9]\d{0,18}$/, 'invalid ephemeral database identifier');
  return raw;
}

async function register(page, email, name) {
  await registerFixture(page, base, email, password);
  await setFixtureDisplayName(page, name);
}

async function login(page, email) {
  await loginFixture(page, base, email, password);
}

async function approveRegistration(owner, reviewer, book, priorDecisions = 0) {
  const reviewPath = base + '/moderation/books/' + book + '/registration';
  assert.equal((await owner.goto(base + '/moderation/books/registrations')).status(), 403,
    'owner cannot access the site moderator queue');
  assert.equal((await reviewer.goto(base + '/moderation/books/registrations')).status(), 200);
  await reviewer.getByLabel('Поиск по названию или ID книги').fill(book);
  await reviewer.getByRole('button', { name: 'Найти', exact: true }).click();
  const form = reviewer.locator('form[action="/moderation/books/' + book + '/registration"]');
  await form.waitFor({ state: 'visible' });
  assert.equal(await form.count(), 1);
  assert.equal(await form.locator('input[name=confirmed][type=hidden]').inputValue(), 'yes');
  assert.equal(pg('SELECT COUNT(*) FROM book_registration_decisions WHERE book_id=' + book),
    String(priorDecisions));
  assert.equal((await owner.goto(base + '/books/' + book)).status(), 200);
  assert(await owner.getByRole('heading', { name: 'Ожидает модерации', exact: true }).isVisible());
  assert.equal((await reviewer.request.get(base + '/books/' + book)).status(), 404,
    'viewing the queue must not approve or publish');
  const [decision] = await Promise.all([
    reviewer.waitForResponse(r => r.url() === reviewPath && r.request().method() === 'POST'),
    form.getByRole('button', { name: 'Одобрить регистрацию', exact: true }).click(),
  ]);
  assert.equal(decision.status(), 303, 'independent site review must succeed');
  assert.equal(pg("SELECT COUNT(*) FROM book_registration_decisions WHERE book_id=" + book +
    " AND outcome='approved'"), '1');
  const result = await owner.goto(base + '/books/' + book);
  assert.equal(result.status(), 200);
  assert.equal(await owner.locator('#book-state').count(), 0);
  assert.equal((await reviewer.request.get(base + '/books/' + book)).status(), 200);
}

async function submitPublication(owner, book) {
  assert.equal(await owner.getByRole('button', { name: 'Опубликовать книгу', exact: true }).count(), 0);
  assert.equal((await owner.goto(base + '/books/' + book)).status(), 200);
  assert(await owner.getByRole('heading', { name: 'Ожидает модерации', exact: true }).isVisible());
  assert.equal(pg('SELECT visibility FROM books WHERE id=' + book), 'draft');
  assert.equal((await owner.goto(base + '/books/' + book + '?view=reader')).status(), 404,
    'owner preview cannot bypass pending moderation');
}

// Exercise the real rejection, owner repair form and repeat submission on a
// separate book from the 84-chapter happy path. Only fixture role setup uses SQL writes.
async function rejectAndResubmitRegistration(owner, reviewer, book, afterRejection) {
  const review = base + '/moderation/books/' + book + '/registration';
  const status = base + '/books/' + book;
  const retryPath = base + '/me/books/' + book + '/registration-status';
  const reason = 'Пожалуйста, уточните состояние работы над книгой.';
  const correction = 'Исправлено: работа над переводом продолжается.';
  assert.equal((await reviewer.goto(base + '/moderation/books/registrations')).status(), 200);
  await reviewer.getByLabel('Поиск по названию или ID книги').fill(book);
  await reviewer.getByRole('button', { name: 'Найти', exact: true }).click();
  const form = reviewer.locator('form[action="/moderation/books/' + book + '/registration"]');
  const rejectionDetails = form.locator('details.moderation-review-confirm');
  assert(await rejectionDetails.evaluate(node => !node.open));
  await rejectionDetails.locator('summary').click();
  const reasonInput = form.getByLabel('Причина отказа (обязательна)', { exact: true });
  assert.equal(await reasonInput.getAttribute('required'), '');
  await form.getByRole('button', { name: 'Подтвердить отказ', exact: true }).click();
  assert.equal(pg('SELECT COUNT(*) FROM book_registration_decisions WHERE book_id=' + book), '0');
  assert.equal(reviewer.url().split('?')[0], base + '/moderation/books/registrations');
  await reasonInput.fill(reason);
  const [rejection] = await Promise.all([
    reviewer.waitForResponse(r => r.url() === review && r.request().method() === 'POST'),
    form.getByRole('button', { name: 'Подтвердить отказ', exact: true }).click(),
  ]);
  assert.equal(rejection.status(), 303);
  assert.equal((await owner.goto(status)).status(), 200);
  assert(await owner.getByRole('heading', { name: 'Регистрация отклонена', exact: true }).isVisible());
  assert(await owner.getByText(reason, { exact: true }).isVisible());
  if (afterRejection) {
    await afterRejection();
    assert.equal((await owner.goto(status)).status(), 200);
    assert(await owner.getByText(reason, { exact: true }).isVisible());
  }
  await owner.getByRole('link', { name: 'Свойства книги', exact: true }).click();
  const settings = base + '/me/books/' + book + '/settings';
  await owner.waitForURL(settings);
  const projectPath = '/me/books/' + book + '/settings/project-status';
  await owner.locator('.bp-tabs [data-bp-tab="release"]').click();
  await owner.waitForURL(settings + '?tab=release');
  const project = owner.locator('#bp-release .bp-project-form');
  assert(await project.isVisible());
  assert.equal(await project.getAttribute('action'), projectPath);
  await project.getByLabel('Статус перевода').selectOption('ongoing');
  await project.locator('.bp-project-links > summary').click();
  await project.getByLabel('Комментарий к состоянию проекта').fill(correction);
  const [corrected] = await Promise.all([
    owner.waitForResponse(r => r.url() === base + projectPath && r.request().method() === 'POST'),
    project.getByRole('button', { name: 'Сохранить', exact: true }).click(),
  ]);
  assert.equal(corrected.status(), 303);
  await owner.waitForURL(settings + '#bp-release');
  await owner.goto(settings + '?tab=release');
  assert.equal(await project.getByLabel('Статус перевода').inputValue(), 'ongoing');
  assert.equal(await project.getByLabel('Комментарий к состоянию проекта').inputValue(), correction);

  await owner.goto(status);
  const [retry] = await Promise.all([
    owner.waitForResponse(r => r.url() === retryPath && r.request().method() === 'POST'),
    owner.getByRole('button', { name: 'Отправить на модерацию повторно', exact: true }).click(),
  ]);
  assert.equal(retry.status(), 303);
  await owner.getByRole('heading', { name: 'Ожидает модерации', exact: true }).waitFor();
  assert.equal(await owner.getByRole('button', {
    name: 'Отправить на модерацию повторно', exact: true,
  }).count(), 0);
  assert.equal((await reviewer.request.get(base + '/books/' + book)).status(), 404);
  assert.equal(pg('SELECT count(*) FROM book_registration_resubmissions WHERE book_id=' + book), '1');
  await approveRegistration(owner, reviewer, book, 1);
  assert.equal(pg("SELECT string_agg(outcome,',' ORDER BY id) FROM book_registration_decisions WHERE book_id=" +
    book), 'rejected,approved');
  console.log('ENOT-04 REGISTRATION_RESUBMIT_BROWSER_OK: refusal, owner correction, private retry, independent approval');
}

async function createPublishedBook(owner, reviewer) {
  await owner.goto(base + '/me/books');
  await owner.locator('.account-main').getByRole('link', { name: 'Создать книгу', exact: true }).click();
  await owner.waitForURL(base + '/me/books/new');
  await owner.getByLabel('Название книги').fill('Архивная книга BR-060 ' + nonce);
  await owner.getByLabel('Язык', { exact: true }).fill('ru');
  await owner.getByRole('button', { name: 'Создать книгу' }).click();
  await owner.waitForURL(url => /^\/books\/\d+$/.test(url.pathname));
  const book = id(owner.url().split('/').pop());
  await owner.getByRole('link', { name: 'Добавить главу' }).click();
  await owner.waitForURL('**/chapters/new');
  await owner.getByLabel('Название главы').fill('Старая редакция');
  // Different UTF-16 lengths, paragraph boundaries and enough real scroll
  // distance to detect accidental top-of-page resume on mobile.
  const chapterBody = Array.from({ length: 24 }, (_, i) =>
    'Абзац ' + (i + 1) + ': Архив V1 😀 и символ &. ' +
    ('Сохраняем точную позицию чтения. ').repeat(24)
  ).join('\n\n');
  await owner.getByLabel('Текст главы').fill(chapterBody);
  await owner.getByRole('button', { name: 'Сохранить главу' }).click();
  await owner.waitForURL(base + '/books/' + book);
  await submitPublication(owner, book);
  await rejectAndResubmitRegistration(owner, reviewer, book);
  const chapter = id(pg('SELECT id FROM chapters WHERE book_id=' + book +
    ' AND chapter_no=1 AND visibility=\'public\''));
  return { book, chapter };
}

// ENOT-01: realistic multi-batch author journey. All book/chapter writes and
// approval use the actual UI. SQL is read-only evidence in the disposable DB.
async function createMultiBatchBook(owner, reviewer, reader) {
  const started = Date.now();
  await owner.goto(base + '/me/books/new');
  await owner.getByLabel('Название книги').fill('Енот: многоглавная книга ' + nonce);
  await owner.getByRole('button', { name: 'Создать книгу', exact: true }).click();
  await owner.waitForURL(url => /^\/books\/\d+$/.test(url.pathname));
  const book = id(owner.url().split('/').pop());
  const expected = Array.from({ length: 84 }, (_, i) => {
    const number = i + 1;
    const title = 'Глава ' + number + ': Проверка ' + number;
    const body = Array.from({ length: 30 }, (_, j) =>
      ('Параграф ' + (j + 1) + ', книга Енот, номер ' + number + '. ' +
      'Проверяем сохранность текста и символов: ё, 漢字, & и 😀. '.repeat(5)).trim()).join('\n\n');
    return { number, title, body };
  });
  const expectedRows = expected.map(c => [c.number, c.title, Buffer.byteLength(c.body),
    createHash('md5').update(c.body).digest('hex')]);
  for (let offset = 0; offset < expected.length; offset += 28) {
    const batch = expected.slice(offset, offset + 28);
    const text = batch.map(c => c.title + '\n' + c.body).join('\n\n');
    assert(Buffer.byteLength(text) <= 700000 && batch.length <= 500);
    const link = owner.locator('.book-chapter-actions')
      .getByRole('link', { name: 'Импорт глав из файла', exact: true });
    await link.click();
    await owner.waitForURL(base + '/me/books/' + book + '/chapters/import');
    await owner.locator('#chapter-import-file').setInputFiles({
      name: 'enot-' + (offset + 1) + '.txt', mimeType: 'text/plain',
      buffer: Buffer.from(text, 'utf8'),
    });
    await owner.getByRole('button', { name: 'Проверить главы' }).click();
    await owner.getByText('Найдено глав: ' + batch.length + '.', { exact: false }).waitFor();
    assert.deepEqual(await owner.locator('#chapter-import-results li strong').allTextContents(),
      batch.map(c => c.title), 'preview changed chapter order or titles');
    await owner.getByRole('button', { name: 'Подтвердить и создать главы' }).click();
    await owner.waitForURL(base + '/books/' + book);
    assert.equal(pg('SELECT COUNT(*) FROM chapters WHERE book_id=' + book),
      String(offset + batch.length), 'batch lost or duplicated chapters');
    assert.equal((await reader.goto(base + '/books/' + book)).status(), 404);
  }
  const actual = JSON.parse(pg('SELECT json_agg(json_build_array(c.chapter_no,c.title,' +
    'octet_length(v.body_markdown),md5(v.body_markdown)) ORDER BY c.chapter_no) ' +
    'FROM chapters c JOIN chapter_versions v ON v.chapter_id=c.id ' +
    'WHERE c.book_id=' + book));
  assert.deepEqual(actual, expectedRows, 'chapter number/title/bytes/hash differ from input');
  await submitPublication(owner, book);
  assert.equal((await reader.goto(base + '/books/' + book)).status(), 404);
  await approveRegistration(owner, reviewer, book);
  assert.equal((await reader.goto(base + '/books/' + book)).status(), 200);
  for (const number of [1, 42, 84]) {
    const chapter = id(pg('SELECT id FROM chapters WHERE book_id=' + book +
      ' AND chapter_no=' + number));
    assert.equal((await reader.goto(base + '/reader/' + chapter)).status(), 200);
    assert((await reader.locator('#chapter-text').innerText()).includes('номер ' + number + '.'));
  }
  console.log('ENOT-01 multi-batch PASS chapters=84 batches=3 bytes=' +
    expectedRows.reduce((sum, row) => sum + row[2], 0) + ' elapsed_ms=' + (Date.now() - started));
  await owner.goto(base + '/me/books/' + book);
  for (let number = 85; number <= 90; number++) {
    await owner.getByRole('link', { name: 'Добавить главу', exact: true }).click();
    const title = 'Продолжение ' + number;
    const body = 'Текст новой главы ' + number + ' после одобрения книги.';
    await owner.getByLabel('Название главы').fill(title);
    await owner.getByLabel('Текст главы').fill(body);
    const saveUrl = base + '/me/books/' + book + '/chapters';
    const [submission] = await Promise.all([
      owner.waitForRequest(req => req.method() === 'POST' && req.url() === saveUrl),
      owner.getByRole('button', { name: 'Сохранить главу' }).click(),
    ]);
    await owner.waitForURL(base + '/books/' + book);
    if (number === 85) {
      // Resend the committed command as a client could after losing its response.
      const payload = submission.postDataBuffer();
      assert(payload && payload.length > 0);
      const replay = await owner.request.post(saveUrl, {
        data: payload,
        headers: { origin: base, 'content-type': submission.headers()['content-type'] },
        maxRedirects: 0,
      });
      assert.equal(replay.status(), 303, 'replaying the same save should succeed');
      assert.equal(pg('SELECT count(*) FROM chapters WHERE book_id=' + book), '85');
      await replay.dispose();
    }
    const chapter = id(pg('SELECT id FROM chapters WHERE book_id=' + book +
      ' AND chapter_no=' + number + " AND visibility='public'"));
    assert.equal((await reader.goto(base + '/reader/' + chapter)).status(), 200);
    assert((await reader.locator('#chapter-text').innerText()).includes(body));
  }
  assert.equal(pg('SELECT count(*) FROM chapters WHERE book_id=' + book), '90');

}

// Real server markup and real actor-scoped cursor API, on both grid widths.
// The independent PG map is the oracle; no cursor replies are intercepted.
async function sweepRealArchive(page, root, expected, middle) {
  const close = root.locator('[data-archive-toc-close]');
  const trigger = root.locator('summary');
  const scroller = root.locator('[data-archive-toc-scroll]');
  const visited = new Set();
  let peakRows = 0, pages = 0;
  async function rows() {
    const list = await root.locator('.archive-toc__row').evaluateAll(nodes =>
      nodes.map(node => ({
        number:Number(node.dataset.archiveTocNo),
        id:node.dataset.archiveTocId,
        links:[...node.querySelectorAll('a[href]')].map(a=>a.getAttribute('href')),
        current:!!node.querySelector('a[aria-current="page"]'),
        text:node.textContent,
      })));
    assert(list.length > 0 && list.length <= 340, 'archive live TOC cap');
    peakRows=Math.max(peakRows,list.length);
    list.forEach((row,index)=>{
      assert.equal(row.id,expected.get(row.number),'archive PG identity mismatch');
      if(index)assert.equal(row.number,list[index-1].number+1,'archive gap or duplicate');
      assert.deepEqual(row.links,['/me/library/saved/'+row.id],'archive exact V1 link');
      assert.equal(row.current,row.number===middle,'archive current marker');
      assert(row.text.includes('Закреплённая бесплатная V1') &&
        !row.text.includes('ARCHIVE_HISTORY_V1_') &&
        !row.text.includes('BR060_UNPINNED_FREE_V2'),'archive body or wrong pinned edition');
      visited.add(row.number);
    });
    return list;
  }
  async function open() {
    await trigger.click();
    await page.waitForFunction(()=>{
      const root=document.querySelector('[data-archive-toc]');
      return root.open && document.activeElement===root.querySelector('[data-archive-toc-close]') &&
        document.body.style.overflow==='hidden';
    });
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
  }
  async function dismiss() {
    await close.click();
    await page.waitForFunction(()=>{
      const root=document.querySelector('[data-archive-toc]');
      return !root.open && root.querySelector('.archive-toc__list').children.length===50 &&
        document.activeElement===root.querySelector('summary') &&
        document.body.style.overflow!=='hidden';
    });
  }
  const edge=(list,side)=>(side==='before'?list[0]:list.at(-1)).number;
  async function advance(list,side) {
    const previous=edge(list,side);
    await scroller.evaluate(async (el,side)=>{
      const end=el.scrollHeight-el.clientHeight;
      if(side==='before'?el.scrollTop<=1:el.scrollTop>=end-1){
        el.scrollTop=end/2;
        await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
      }
      el.scrollTop=side==='before'?0:el.scrollHeight;
    },side);
    await page.waitForFunction(({side,previous})=>{
      const list=document.querySelector('.archive-toc__list');
      const row=side==='before'?list.firstElementChild:list.lastElementChild;
      const n=Number(row?.dataset.archiveTocNo);
      return side==='before'?n<previous:n>previous;
    },{side,previous},{timeout:15000});
    pages++;
    const next=await rows();
    if(side==='before')assert(next.at(-1).number>=previous-1,'backward archive page gap');
    else assert(next[0].number<=previous+1,'forward archive page gap');
    return next;
  }
  async function sweep(list,side,target){
    for(let n=0;n<Math.ceil(expected.size/60)+3;n++){
      if(edge(list,side)===target)return list;
      list=await advance(list,side);
    }
    throw Error('archive cursor sweep failed to reach edge');
  }
  await open();
  let list=await rows();
  assert.equal(list.length,50);
  list=await sweep(list,'after',expected.size);
  list=await sweep(list,'before',1);
  assert.equal(visited.size,expected.size,'real archive chapters missing');
  // Reverse once more after eviction, then close and reopen at pinned edition.
  list=await advance(list,'after');
  await dismiss();
  await open();
  assert.equal((await rows()).length,50);
  assert.equal(await root.locator('a[aria-current="page"]').count(),1);
  await dismiss();
  return {chapters:expected.size,visited:visited.size,peakRows,pages};
}

async function finalizeOrdinaryDelete(owner, reviewer, reader, book) {
  const url = base + '/me/books/' + book + '/settings/delete';
  const workspace = await owner.goto(base + '/me/books/' + book);
  assert.equal(workspace.status(), 200);
  await owner.getByRole('link', { name: 'Свойства книги', exact: true }).click();
  await owner.locator('.bp-tabs [data-bp-tab="release"]').click();
  await owner.waitForURL(base + '/me/books/' + book + '/settings?tab=release');
  const settings = owner.locator('#bp-release #bp-status');
  const deletion = settings.getByRole('link', { name: 'Удалить книгу', exact: true });
  assert(await settings.isVisible(), 'deletion action belongs in Publication');
  assert.equal(await settings.getByRole('link', { name: 'Жизненный цикл', exact: true }).count(), 0,
    'V8 must not reintroduce the old lifecycle shortcut');
  assert.equal(await deletion.count(), 1);
  assert(await deletion.isVisible());
  assert.equal(await deletion.getAttribute('href'), '/me/books/' + book + '/settings/delete');
  const [request] = await Promise.all([
    owner.waitForResponse(response => response.url() === url && response.request().method() === 'GET'),
    deletion.click(),
  ]);
  assert.equal(request.status(), 200);
  assert(await owner.getByText(/Ранее сохранённые главы и действующие покупки не стираются/).isVisible());
  assert.equal(await owner.locator('[name=action]').inputValue(), 'start');
  await owner.locator('[name=account_password]').fill(password);
  const [submitted] = await Promise.all([
    owner.waitForResponse(response =>
      response.url() === url && response.request().method() === 'POST'),
    owner.getByRole('button', { name: 'Начать удаление' }).click(),
  ]);
  assert.equal(submitted.status(), 303, 'owner must confirm a valid deletion request');
  assert.equal(pg('SELECT lifecycle_status FROM books WHERE id=' + book), 'pending_deletion');
  assert.equal(pg('SELECT COUNT(*) FROM book_ordinary_deletion_decisions WHERE book_id=' + book), '0');
  const pending = await owner.goto(url);
  assert.equal(pending.status(), 200);
  assert(await owner.getByText(/Заявка направлена на модерацию/).isVisible());
  // STATE-02 allows withdrawal, not owner approval or finalization.
  const ownerActions = await owner.locator('[name=action]').evaluateAll(nodes =>
    nodes.map(node => node.value));
  assert.deepEqual(ownerActions, ['cancel'],
    'only withdrawal may be offered while the independent decision is pending');
  assert(await owner.getByRole('button', { name: 'Отозвать заявку на удаление', exact: true }).isVisible());
  assert.equal(pg('SELECT COUNT(*) FROM book_ordinary_deletion_decisions WHERE book_id=' + book), '0');
  assert.equal(pg('SELECT COUNT(*) FROM book_ordinary_deletion_cancellations WHERE book_id=' + book), '0');
  assert.equal((await reader.goto(base + '/moderation/books/deletions')).status(), 403,
    'ordinary reader has no moderator queue permission');

  const pendingReview = pg(
    'SELECT COUNT(*) FROM book_ordinary_deletion_requests r JOIN books b ' +
    'ON b.id=r.book_id AND b.lifecycle_revision=r.request_revision ' +
    'WHERE r.book_id=' + book + " AND b.lifecycle_status='pending_deletion'"
  );
  assert.equal(pendingReview, '1', 'owner request not committed at current Book revision');
  const queue = await reviewer.goto(base + '/moderation/books/deletions');
  assert.equal(queue.status(), 200, 'independent site moderator cannot view deletion queue');
  assert.equal(reviewer.url(), base + '/moderation/books/deletions',
    'unexpected navigation while opening moderator queue');
  const form = reviewer.locator('form[action="/moderation/books/' + book + '/deletion"]');
  const forms = await form.count();
  if (forms !== 1) {
    // Never block diagnostic output on a missing H1: capture the actual page
    // structure and independently prove the request exists in the disposable DB.
    const diagnosis = await reviewer.evaluate(() => ({
      title: document.title,
      headings: [...document.querySelectorAll('h1')].map(h => h.textContent?.trim()).slice(0, 3),
      formActions: [...document.forms].map(f => f.getAttribute('action')).slice(0, 8),
      emptyQueue: document.body?.textContent?.includes('Ожидающих решения заявок нет.'),
      pageLength: document.documentElement.outerHTML.length,
    }));
    const reviewerId = id(pg(
      "SELECT id FROM users WHERE email_normalized='" + address('reviewer') + "'"
    ));
    const eligible = pg(
      'SELECT COUNT(*) FROM book_ordinary_deletion_requests r ' +
      'JOIN books b ON b.id=r.book_id WHERE r.book_id=' + book +
      " AND b.lifecycle_status='pending_deletion'" +
      ' AND b.lifecycle_revision=r.request_revision AND NOT b.is_deleted' +
      " AND r.owner_user_id<>" + reviewerId +
      ' AND NOT EXISTS (SELECT 1 FROM book_ordinary_deletion_decisions d ' +
      ' WHERE d.book_id=r.book_id AND d.request_revision=r.request_revision)'
    );
    assert.equal(forms, 1,
      'pending request missing in moderator UI: ' +
      JSON.stringify({ diagnosis, queueStatus: queue.status(), pendingReview, eligible }));
  }
  const revision = await form.locator('[name=request_revision]').inputValue();
  assert.match(revision, /^[1-9]\d*$/);
  // Expand the in-place destructive decision, then explicitly confirm it.
  const decisionUrl = base + '/moderation/books/' + book + '/deletion';
  const details = reviewer.locator('details.moderation-review-confirm').filter({ has: form });
  assert(await details.evaluate(node => !node.open));
  await details.locator('summary').click();
  const confirmation = form.locator('input[type=checkbox][name=confirmed][value=yes]');
  assert(await confirmation.isVisible());
  assert.equal(await confirmation.isChecked(), false);
  assert.equal(await confirmation.getAttribute('required'), '');
  await form.getByRole('button', { name: 'Подтвердить удаление', exact: true }).click();
  assert.equal(reviewer.url(), base + '/moderation/books/deletions');
  assert.equal(pg('SELECT lifecycle_status FROM books WHERE id=' + book), 'pending_deletion',
    'unchecked confirmation cannot finalize deletion');
  assert.equal(pg('SELECT COUNT(*) FROM book_ordinary_deletion_decisions WHERE book_id=' + book), '0');
  await confirmation.check();
  const [decision] = await Promise.all([
    reviewer.waitForResponse(response =>
      response.url() === decisionUrl && response.request().method() === 'POST'),
    form.getByRole('button', { name: 'Подтвердить удаление', exact: true }).click(),
  ]);
  assert.equal(decision.status(), 303, 'independent moderation approval refused');
  assert.equal(pg('SELECT lifecycle_status FROM books WHERE id=' + book), 'ordinary_deleted');
  assert.equal(pg('SELECT COUNT(*) FROM book_ordinary_deletion_decisions WHERE book_id=' +
    book + " AND request_revision=" + revision + " AND decision='approve'"), '1');
  assert.equal(pg('SELECT COUNT(*) FROM book_ordinary_deletion_events WHERE book_id=' +
    book), '2', 'owner request and moderator finalization must both be audited');
  const closed = await owner.goto(url);
  assert.equal(closed.status(), 200);
  assert(await owner.getByText('Книга удалена из публичного доступа.').isVisible());
}

async function checkViewport(page, screen) {
  const result = await page.evaluate(() => ({
    width: document.documentElement.scrollWidth,
    viewport: document.documentElement.clientWidth,
  }));
  assert(result.width <= result.viewport + 1, screen + ' horizontal overflow');
  const surface = await page.locator('.saved-reader').evaluate(column => {
    const text = column.querySelector('article.reader-markdown');
    const toc = column.querySelector('[data-archive-toc]');
    const trigger = toc.querySelector('summary').getBoundingClientRect();
    const back = column.querySelector('.reader-page__return a').getBoundingClientRect();
    const rect = text.getBoundingClientRect();
    const shell = column.closest('.container').getBoundingClientRect();
    return {
      centered: Math.abs(rect.left + rect.right - shell.left - shell.right) <= 2,
      width: rect.width,
      triggerVisible: trigger.top >= 0 && trigger.bottom <= innerHeight + 1 &&
        trigger.left >= 0 && trigger.right <= document.documentElement.clientWidth + 1,
      bounded: getComputedStyle(toc).position === 'sticky' && trigger.bottom <= back.top,
    };
  });
  assert(surface.centered && surface.width <= 820 && surface.width >= 280,
    screen + ' saved chapter must use the centered reading column');
  assert(surface.triggerVisible && surface.bounded, screen + ' archive trigger must stay above the return link');
  const root = process.env.TOR_READER_SHOTS;
  if (root) {
    await fs.mkdir(root, { recursive: true });
    await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'br060-archived-v1-' + screen + '.png');
    if (manualVisualReviewEnabled()) await page.screenshot({
      path: path.join(root, 'br060-archived-v1-' + screen + '.png'),
      fullPage: true,
    });
  }
}

// A role is the only database fixture needed by the author-to-reader journey.
// The site decides the registration and writes the associated audit trail.
async function registerStaff(page, role) {
  assert(['moderator', 'administrator'].includes(role));
  const email = address(role + '-' + page.viewportSize().width);
  assert.match(email, /^br060\.[a-z]+-\d+\.[a-z0-9]+-\d+@example\.invalid$/);
  await register(page, email, 'Енот ' + role + ' ' + page.viewportSize().width);
  const user = id(pg("SELECT id FROM users WHERE email_normalized='" + email + "'"));
  pg("INSERT INTO account_roles(user_id,role,is_active) VALUES(" + user + ",'" + role + "',TRUE)");
}

module.exports = { registerStaff, rejectAndResubmitRegistration };

async function main() {
  const browser = await chromium.launch({ headless: true });
  const ownerContext = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const readerContext = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const outsiderContext = await browser.newContext({ viewport: { width: 390, height: 844 } });
  const reviewerContext = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const readerMail = address('reader');
  let freshContext;
  try {
    const owner = await ownerContext.newPage();
    const reader = await readerContext.newPage();
    await register(owner, address('owner'), 'Владелец BR-060');
    require('./book_creation_permission_ci.cjs').grantBookCreationForIsolatedCi(address('owner'));
    await register(reader, readerMail, 'Читатель BR-060');
    const reviewer = await reviewerContext.newPage();
    const reviewerMail = address('reviewer');
    await register(reviewer, reviewerMail, 'Сайт-модератор BR-060');
    const reviewerId = id(pg("SELECT id FROM users WHERE email_normalized='" + reviewerMail + "'"));
    pg("INSERT INTO account_roles(user_id,role,is_active) VALUES(" +
      reviewerId + ",'moderator',TRUE)");
    await createMultiBatchBook(owner, reviewer, reader);
    const { book, chapter } = await createPublishedBook(owner, reviewer);

    // C-08: a Book bookmark cannot pin an unread FREE chapter.
    // Open V1 through the actual authenticated reader before saving the Book.
    const opened = await reader.goto(base + '/reader/' + chapter);
    assert.equal(opened.status(), 200);
    assert((await reader.locator('#chapter-text').innerText()).includes('Архив V1'));
    // Actual browser bookmark action pins the published free V1.
    await reader.goto(base + '/me/library/add/' + book);
    await Promise.all([
      reader.waitForURL(base + '/me/library'),
      reader.getByRole('button', { name: 'Сохранить книгу' }).click(),
    ]);
    const pin = pg(
      'SELECT v.version_no FROM reader_saved_free_chapters p ' +
      'JOIN chapter_versions v ON v.id=p.version_id ' +
      'JOIN users u ON u.id=p.user_id ' +
      'WHERE u.email_normalized=\'' + readerMail + '\' AND p.chapter_id=' + chapter
    );
    assert.equal(pin, '1', 'bookmark must pin exact V1 before author replaces it');
    // A 1000-chapter archived book exercises both real keyset directions.
    // These are disposable fixture pins created BEFORE the moderated deletion.
    pg('INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level) ' +
      'SELECT ' + book + ',n,\'Archive extra \'||n,\'public\',\'free\' ' +
      'FROM generate_series(2,1000) AS n');
    pg('INSERT INTO chapter_versions(chapter_id,version_no,body_markdown) ' +
      'SELECT id,1,\'ARCHIVE_HISTORY_V1_\'||chapter_no ' +
      'FROM chapters WHERE book_id=' + book + ' AND chapter_no BETWEEN 2 AND 1000');
    pg('INSERT INTO chapter_publications(chapter_id,version_id) ' +
      'SELECT c.id,v.id FROM chapters c ' +
      'JOIN chapter_versions v ON v.chapter_id=c.id ' +
      'WHERE c.book_id=' + book + ' AND c.chapter_no BETWEEN 2 AND 1000');
    pg('INSERT INTO reader_saved_free_chapters(user_id,chapter_id,version_id) ' +
      'SELECT li.user_id,c.id,p.version_id FROM reader_library_items li ' +
      'JOIN chapters c ON c.book_id=li.book_id ' +
      'JOIN chapter_publications p ON p.chapter_id=c.id ' +
      'WHERE li.book_id=' + book + ' AND c.chapter_no BETWEEN 2 AND 1000 ' +
      'AND li.user_id=(SELECT id FROM users WHERE email_normalized=\'' +
        readerMail + '\') ON CONFLICT DO NOTHING');


    // Simulate the author's later publication without modifying the old pin.
    const v2 = id(pg(
      'INSERT INTO chapter_versions(chapter_id,version_no,body_markdown) ' +
      'VALUES(' + chapter + ',2,\'BR060_UNPINNED_FREE_V2\') RETURNING id'
    ));
    assert.equal(pg('UPDATE chapter_publications SET version_id=' + v2 +
      ' WHERE chapter_id=' + chapter + ' RETURNING version_id'), v2);
    await finalizeOrdinaryDelete(owner, reviewer, reader, book);
    assert.equal(pg('SELECT lifecycle_status FROM books WHERE id=' + book),
      'ordinary_deleted');
    assert.equal((await reader.goto(base + '/books/' + book)).status(), 404);
    assert.equal((await reader.goto(base + '/read/' + chapter)).status(), 404);

    const archivedURL = base + '/me/library/saved/' + chapter;
    const original = await reader.goto(archivedURL, { waitUntil: 'domcontentloaded' });
    assert.equal(original.status(), 200, 'private free V1 vanished after removal');
    assert(await reader.locator('[data-free-progress-archive="1"]').count() === 1);
    assert((await reader.content()).includes('Архив V1 😀'));
    assert(!(await reader.content()).includes('BR060_UNPINNED_FREE_V2'));
    await reader.waitForFunction(() =>
      document.querySelector('[data-free-progress-chapter]')?.dataset.freeProgressReady === '1'
    );
    await checkViewport(reader, 'desktop-before-save');
    await reader.setViewportSize({ width: 390, height: 844 });
    await checkViewport(reader, 'mobile-before-save');
    await reader.setViewportSize({ width: 1440, height: 900 });
    const archiveToc = reader.locator('[data-archive-toc]');
    assert.equal(await archiveToc.count(), 1, 'private archive TOC missing');
    assert.equal(await archiveToc.locator('.archive-toc__row--current').count(), 1);
    assert.equal(await archiveToc.locator('a[aria-current="page"]').count(), 1);
    assert.equal(await archiveToc.locator('a[href*="purchase_id="]').count(), 0,
      'no direct purchase was made, so archive cannot invent a paid link');
    await archiveToc.locator('summary').click();
    assert(await archiveToc.evaluate(el => el.open), 'archive TOC did not open');
    const desktopModal = await archiveToc.locator('[data-archive-toc-modal]')
      .evaluate(el => {
        const rect = el.getBoundingClientRect();
        return { left: rect.left, right: rect.right, top: rect.top,
          bottom: rect.bottom, width: innerWidth, height: innerHeight,
          columns: getComputedStyle(el.querySelector('.archive-toc__list'))
            .gridTemplateColumns.split(' ').length };
      });
    assert(desktopModal.left >= 0 && desktopModal.top >= 0 &&
      desktopModal.right <= desktopModal.width + 1 &&
      desktopModal.bottom <= desktopModal.height + 1 &&
      desktopModal.columns === 3, 'desktop archive modal must be viewport-fixed and 3-column');
    await archiveToc.locator('[data-archive-toc-close]').click();
    assert(!(await archiveToc.evaluate(el => el.open)), 'archive TOC close failed');
    assert(await archiveToc.locator('summary')
      .evaluate(el => el === document.activeElement), 'archive focus was not restored');
    await archiveToc.locator('summary').click();
    await reader.keyboard.press('Escape');
    assert(!(await archiveToc.evaluate(el => el.open)), 'Escape did not close archive TOC');

    const savedResponse = reader.waitForResponse(response =>
      response.url() === base + '/api/v1/me/progress/archived-free' &&
      response.request().method() === 'PUT', { timeout: 15000 });
    await reader.evaluate(() => window.scrollTo(
      0, Math.round(document.documentElement.scrollHeight * 0.66)
    ));
    const receipt = await savedResponse;
    assert.equal(receipt.status(), 200, 'real Chromium scroll save failed');
    const progress = await receipt.json();
    assert.equal(progress.chapter_id, chapter);
    assert.equal(progress.version_id, pg('SELECT version_id FROM ' +
      'reader_saved_free_chapters WHERE chapter_id=' + chapter +
      ' AND user_id=(SELECT id FROM users WHERE email_normalized=\'' + readerMail + '\')'));
    assert(progress.block_id > 1 || progress.char_offset > 100,
      'scrolled viewport produced top-of-chapter progress');
    const stored = pg(
      'SELECT version_id::text || \',\' || block_index::text || \',\' || char_offset::text ' +
      'FROM reader_book_positions WHERE book_id=' + book +
      ' AND user_id=(SELECT id FROM users WHERE email_normalized=\'' + readerMail + '\')'
    ).split(',');
    assert.deepEqual(stored, [
      progress.version_id, String(progress.block_id), String(progress.char_offset),
    ], 'server cursor differs from the browser save');
    assert.equal(pg('SELECT COUNT(*) FROM reader_chapter_completions ' +
      'WHERE chapter_id=' + chapter), '0', 'scroll must not mark chapter read');

    // A different browser context, smaller screen, and a brand-new session.
    await readerContext.close();
    freshContext = await browser.newContext({ viewport: { width: 390, height: 844 } });
    const fresh = await freshContext.newPage();
    await login(fresh, readerMail);
    const library = await fresh.goto(base + '/me/library');
    assert.equal(library.status(), 200);
    assert((await fresh.content()).includes('Удалена'),
      'personal library lost the ordinary-deleted tombstone');
    const toc = await fresh.goto(base + '/me/library/' + book + '/saved');
    assert.equal(toc.status(), 200);
    assert(await fresh.locator('a[href="/me/library/saved/' + chapter + '"]').count() === 1);
    assert.equal((await fresh.goto(archivedURL, { waitUntil: 'networkidle' })).status(), 200);
    await fresh.waitForFunction(() =>
      document.querySelector('[data-free-progress-chapter]')?.dataset.freeProgressRestored === '1'
    );
    const scroll = await fresh.evaluate(() => window.scrollY);
    assert(scroll > 100, 'fresh mobile login did not restore saved text position');
    assert(await fresh.locator('#saved-resume').count() === 1);
    await checkViewport(fresh, 'mobile-after-login');
    const mobileToc = fresh.locator('[data-archive-toc]');
    await mobileToc.locator('summary').click();
    const mobileModal = await mobileToc.locator('[data-archive-toc-modal]')
      .evaluate(el => {
        const rect = el.getBoundingClientRect();
        return { left: rect.left, right: rect.right, bottom: rect.bottom,
          width: innerWidth, height: innerHeight,
          columns: getComputedStyle(el.querySelector('.archive-toc__list'))
            .gridTemplateColumns.split(' ').length };
      });
    assert(mobileModal.left >= 0 && mobileModal.right <= mobileModal.width + 1 &&
      Math.abs(mobileModal.bottom - mobileModal.height) <= 2 &&
      mobileModal.columns === 1, 'mobile archive TOC must be a 1-column bottom sheet');
    await mobileToc.locator('[data-archive-toc-close]').click();
    const positionAfterToc = await fresh.evaluate(() => window.scrollY);
    assert(Math.abs(positionAfterToc - scroll) < 12,
      'opening archive TOC must not replace the pinned reading scroll position');
    const archivedMobileViewport = fresh.viewportSize();
    await fresh.setViewportSize({ width: 1440, height: 900 });
    await checkViewport(fresh, 'desktop-after-login');
    await fresh.setViewportSize(archivedMobileViewport);
    assert(!(await fresh.content()).includes('BR060_UNPINNED_FREE_V2'));
    const midChapter = id(pg('SELECT id FROM chapters WHERE book_id=' +
      book + ' AND chapter_no=500'));
    const midUrl = base + '/me/library/saved/' + midChapter;
    assert.equal((await fresh.goto(midUrl, { waitUntil: 'networkidle' })).status(), 200);
    const middleToc = fresh.locator('[data-archive-toc]');
    assert.equal(await middleToc.locator('.archive-toc__row').count(), 50,
      'initial archived window should be 25 older plus 25 newer editions');
    assert.match(await middleToc.getAttribute('data-archive-toc-before'), /^\d+\.\d+$/);
    assert.match(await middleToc.getAttribute('data-archive-toc-after'), /^\d+\.\d+$/);
    assert.equal(await middleToc.locator('.archive-toc__row--current').count(), 1);
    const currentArchiveTitle = await middleToc
      .locator('.archive-toc__row--current .archive-toc__title').textContent();
    assert.equal(currentArchiveTitle, 'Archive extra 500',
      'archived current row changed the authored title');
    const archiveApi = '/api/v1/me/library/saved/' + midChapter + '/toc/window';
    const archiveWindow = await fresh.evaluate(async url => {
      const reply = await fetch(url, { credentials: 'same-origin' });
      return { code: reply.status, cache: reply.headers.get('cache-control'),
        data: await reply.json() };
    }, archiveApi + '?before=500.' + midChapter + '&limit=60');
    assert.equal(archiveWindow.code, 200);
    assert.equal(archiveWindow.cache, 'no-store');
    assert.equal(archiveWindow.data.items.length, 60);
    assert(!JSON.stringify(archiveWindow.data).includes('ARCHIVE_HISTORY_V1_'),
      'private TOC must not deliver archived body text');
    const invalidArchive = await fresh.evaluate(async url =>
      (await fetch(url, { credentials: 'same-origin' })).status,
    archiveApi + '?before=0500.' + midChapter);
    assert.equal(invalidArchive, 400, 'noncanonical cursor must be rejected');
    const wideArchive = await fresh.evaluate(async url =>
      (await fetch(url, { credentials: 'same-origin' })).status,
    archiveApi + '?before=500.' + midChapter + '&limit=61');
    assert.equal(wideArchive, 400, 'archive pages must be bounded at 60');
    const expected = new Map(pg('SELECT chapter_no::text || \':\' || id::text ' +
      'FROM chapters WHERE book_id=' + book + ' ORDER BY chapter_no')
      .split('\n').map(line => {
        const [number, chapterId] = line.split(':');
        return [Number(number), id(chapterId)];
      }));
    assert.equal(expected.size, 1000, 'real archive fixture chapter count');
    for (const [device, width, height] of [['mobile',390,844],['desktop',1440,900]]) {
      await fresh.setViewportSize({width,height});
      const result = await sweepRealArchive(fresh, middleToc, expected, 500);
      console.log('TOR_CLIENT_PERF_ARCHIVE_REAL ' + JSON.stringify({device,...result}));
    }
    await fresh.setViewportSize(archivedMobileViewport);
    console.log('BR-060 archive TOC PASS: 1000 pinned chapters, private JSON, both edges, mobile and desktop');


    // Another signed-in user has neither a Book shelf item nor the old V1.
    const outsider = await outsiderContext.newPage();
    await register(outsider, address('outsider'), 'Посторонний BR-060');
    assert.equal((await outsider.goto(archivedURL)).status(), 404);
    const outsiderReply = await outsiderContext.request.get(
      base + '/api/v1/me/library/saved/' + chapter + '/toc/window?after=1.' + chapter,
    );
    const outsiderToc = outsiderReply.status();
    assert.equal(outsiderToc, 404, 'other signed-in account cannot enumerate archive');

    const outsidersLibrary = await outsider.goto(base + '/me/library');
    assert.equal(outsidersLibrary.status(), 200);
    assert(!(await outsider.content()).includes('Архивная книга BR-060 ' + nonce));
    assert.equal(pg('SELECT COUNT(*) FROM reader_chapter_completions ' +
      'WHERE chapter_id=' + chapter), '0');
    console.log('BR-060 PASS: owner request + independent moderator approval, Chromium archived V1 autosave, ' +
      'fresh mobile login restore, immutable pin, outsider denial and no completion');
  } finally {
    await ownerContext.close();
    await outsiderContext.close();
    await reviewerContext.close();
    if (freshContext) await freshContext.close();
    await browser.close();
  }
}

if (require.main === module) {
  main().catch(error => {
    console.error(error);
    process.exitCode = 1;
  });
}
