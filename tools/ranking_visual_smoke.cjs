const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// F-05: actual Chromium + disposable PostgreSQL.
// S008 browser acceptance: only actual C-owned chapter completion may make
// a book eligible for ranking. Never seed private ranking tables from SQL.
const { chromium } = require('playwright');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');

const base = 'http://127.0.0.1:3098';
const db = process.env.APP_URL;
const shots = process.env.TOR_RANKING_SHOTS || 'ranking-shots';
fs.mkdirSync(shots, { recursive: true });
function assert(ok, message) { if (!ok) throw new Error(message); }
function pg(sql) {
  assert(db && db.endsWith('/tor_ci'), 'F05 refuses non-test PostgreSQL');
  return execFileSync('psql', ['-X', '-v', 'ON_ERROR_STOP=1', '-At', '-d', db, '-c', sql],
    { encoding: 'utf8', timeout: 10000, stdio: ['ignore', 'pipe', 'pipe'] }).trim();
}
function positive(value) {
  // psql prints a command tag after INSERT ... RETURNING even with -At.
  // Select the single numeric row and reject missing/multiple IDs.
  const rows = String(value).split(/\r?\n/).map(v => v.trim())
    .filter(v => /^[1-9][0-9]*$/.test(v));
  assert(rows.length === 1, 'non-numeric database ID');
  return rows[0];
}
async function openAchievements(page, viewport, completed) {
  const panel = page.locator('details.me-home-achievements');
  const summary = panel.locator('summary');
  assert(await summary.getByText('Достижения', { exact: true }).isVisible(),
    viewport + ': achievement disclosure missing');
  assert(!await panel.evaluate(node => node.open),
    viewport + ': achievement details must start collapsed');
  const stats = await summary.locator('.me-home-achievements__stats').innerText();
  const counts = stats.trim().match(/^(\d+)\/([1-9]\d*) · Прочитано глав: (\d+)$/);
  assert(counts && Number(counts[1]) === completed && Number(counts[3]) === completed,
    viewport + ': achievement summary does not match the first verified completion');
  await summary.click();
  assert(await panel.locator('.achievement-grid').isVisible(),
    viewport + ': achievement details did not open');
}
async function screenshot(page, name) {
  const size = await page.evaluate(() => ({
    content: document.documentElement.scrollWidth,
    viewport: document.documentElement.clientWidth,
    body: document.body.scrollWidth
  }));
  assert(size.content <= size.viewport + 1 && size.body <= size.viewport + 1,
    name + ': mobile horizontal overflow ' + JSON.stringify(size));
  await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'ranking-' + name + '.png');
  if (manualVisualReviewEnabled()) await page.screenshot({ path: path.join(shots, 'ranking-' + name + '.png'), fullPage: true });
}

(async () => {
  const browser = await chromium.launch({ headless: true });
  try {
    for (const [viewport, width, height] of [['desktop', 1440, 900], ['mobile', 390, 844]]) {
      const context = await browser.newContext({ viewport: { width, height } });
      const page = await context.newPage();
      const email = 'f05.visual.' + viewport + '@example.test';
      await page.goto(base + '/register');
      await page.getByLabel('Электронная почта').fill(email);
      await page.getByLabel('Пароль (8–128 символов)').fill('F05BrowserSafePassword2026');
      await page.getByLabel('Повторите пароль', { exact: true }).fill(await page.getByLabel('Пароль (8–128 символов)', { exact: true }).inputValue());
      await page.getByRole('button', { name: 'Создать учётную запись' }).click();
      await page.waitForURL('**/me');
      const navigation = await require('./workspace_navigation.cjs').openAccountNavigation(page);
      const rankingGroup = navigation.locator('details').filter({ has: page.locator('a[href="/me/rankings"]') });
      assert(await rankingGroup.count() === 1, 'ranking navigation group missing');
      if (!(await rankingGroup.evaluate(node => node.open))) await rankingGroup.locator('summary').click();
      await rankingGroup.getByRole('link', { name: 'Мой рейтинг', exact: true }).click();
      await page.waitForURL('**/me/rankings');
      assert(await page.getByText('Пока нет книг для сравнения').isVisible(),
        viewport + ': empty ranking must not invent completed reads');
      await screenshot(page, viewport + '-empty');

      const uid = positive(pg("SELECT id FROM users WHERE email_normalized='" + email + "'"));
      const a = positive(pg("INSERT INTO books(source_identity,target_language,title,visibility,access_level) " +
        "VALUES('ci:f05:visual:" + viewport + ":a','ru','Знакомая книга','public','basic') RETURNING id"));
      const b = positive(pg("INSERT INTO books(source_identity,target_language,title,visibility,access_level) " +
        "VALUES('ci:f05:visual:" + viewport + ":b','ru','Любимая книга','public','basic') RETURNING id"));
      // The public book records are fixtures, but chapter completion and
      // ranking eligibility must travel through real browser + C + outbox + F.
      const chapterA = positive(pg("INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount) " +
        "VALUES(" + a + ",1,'Глава А','public','free',0) RETURNING id"));
      const chapterB = positive(pg("INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount) " +
        "VALUES(" + b + ",1,'Глава Б','public','free',0) RETURNING id"));
      for (const chapterId of [chapterA, chapterB]) {
        const versionId = positive(pg("INSERT INTO chapter_versions(chapter_id,version_no,body_markdown) " +
          "VALUES(" + chapterId + ",1,'Проверенная глава рейтинга: **последний абзац**.') RETURNING id"));
        pg("INSERT INTO chapter_publications(chapter_id,version_id) VALUES(" +
          chapterId + "," + versionId + ")");
      }
      for (const [chapterId, expectedBookId] of [[chapterA, a], [chapterB, b]]) {
        const opened = await page.goto(base + '/read/' + chapterId, { waitUntil: 'networkidle' });
        assert(opened && opened.status() === 200,
          viewport + ': S008 verified public chapter unavailable');
        assert(await page.getByRole('button', { name: 'Глава прочитана' }).isVisible(),
          viewport + ': S008 C-owned completion button missing');
        assert(pg("SELECT count(*) FROM reader_chapter_completions WHERE user_id=" + uid +
          " AND book_id=" + expectedBookId) === '0',
          viewport + ': S008 GET falsely completed the chapter');
        await page.getByRole('button', { name: 'Глава прочитана' }).click();
        await page.waitForURL(base + '/read/' + chapterId + '#continuation');
        assert(pg("SELECT count(*) FROM reader_chapter_completions WHERE user_id=" + uid +
          " AND book_id=" + expectedBookId) === '1',
          viewport + ': S008 completion fact not stored exactly once');
      }
      assert(pg("SELECT count(*) FROM user_book_rank WHERE user_id=" + uid) === '1',
        viewport + ': S008 first trusted completion did not start a ranking');
      assert(pg("SELECT count(*) FROM user_book_ranking_state WHERE user_id=" + uid) === '1',
        viewport + ': S008 second trusted completion did not start a comparison');

      const active = await page.goto(base + '/me/rankings', { waitUntil: 'networkidle' });
      assert(active && active.status() === 200, viewport + ': ranked question HTTP failed');
      // A ranked book also appears in the private history; scope the active
      // question to avoid Playwright strict-mode ambiguity.
      const questionPair = page.locator('.ranking-pair');
      assert(await questionPair.getByRole('link', { name: 'Знакомая книга', exact: true }).isVisible(),
        viewport + ': original A title missing from question');
      assert(await questionPair.getByRole('link', { name: 'Любимая книга', exact: true }).isVisible(),
        viewport + ': original B title missing from question');
      assert(await page.getByRole('button', { name: 'Первая лучше' }).isVisible(),
        viewport + ': comparison controls missing');
      assert(await page.getByRole('button', { name: 'Отложить вторую' }).isVisible(),
        viewport + ': defer control missing');
      await screenshot(page, viewport + '-question');

      await page.getByRole('button', { name: 'Пропустить' }).click();
      await page.waitForURL('**/me/rankings');
      assert(await page.getByText('Все предложенные пары пропущены').isVisible(),
        viewport + ': skipped pair reappeared without explicit resume');
      await screenshot(page, viewport + '-exhausted');

      await page.getByRole('button', { name: 'Повторить вопросы' }).click();
      await page.waitForURL('**/me/rankings');
      assert(await page.getByRole('button', { name: 'Равнозначны' }).isVisible(),
        viewport + ': question was not explicitly resumed');
      await page.getByRole('button', { name: 'Равнозначны' }).click();
      await page.waitForURL('**/me/rankings');
      await page.getByRole('heading', { name: 'Мои книги' }).waitFor();
      const savedBooks = page.locator('.ranking-books .ranking-book');
      assert(await savedBooks.count() === 2, viewport + ': both tied books must be visible');
      assert(await page.locator('.ranking-book__tie').count() === 2,
        viewport + ': tie group not marked');
      assert((await page.locator('.ranking-book__place').allTextContents())
        .every(label => label === 'Место 1'), viewport + ': tied books got different places');
      assert(pg('SELECT count(*) FROM user_book_comparison WHERE user_id=' + uid) === '2',
        viewport + ': skip and tie were not recorded once each');
      await screenshot(page, viewport + '-placed');

      // Defer is a durable reader choice, not an automatic negative signal.
      // The deferred book may return only after a NEW verified C completion.
      const deferred = positive(pg("INSERT INTO books(source_identity,target_language,title,visibility,access_level) " +
        "VALUES('ci:f05:visual:" + viewport + ":deferred','ru','Книга после отсрочки','public','basic') RETURNING id"));
      const deferredChapter = positive(pg("INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount) " +
        "VALUES(" + deferred + ",1,'Первая проверенная глава','public','free',0) RETURNING id"));
      const deferredVersion = positive(pg("INSERT INTO chapter_versions(chapter_id,version_no,body_markdown) " +
        "VALUES(" + deferredChapter + ",1,'Первая глава для отсрочки ' || repeat('д',1200)) RETURNING id"));
      pg("INSERT INTO chapter_publications(chapter_id,version_id) VALUES(" +
        deferredChapter + "," + deferredVersion + ")");
      await page.goto(base + '/read/' + deferredChapter);
      await page.getByRole('button', { name: 'Глава прочитана' }).click();
      await page.waitForURL(base + '/read/' + deferredChapter + '#continuation');
      await page.goto(base + '/me/rankings');
      const deferPair = page.locator('.ranking-pair');
      assert(await deferPair.getByRole('link', { name: 'Книга после отсрочки' }).isVisible(),
        viewport + ': S008 third verified book did not start a comparison');
      await page.getByRole('button', { name: 'Отложить вторую' }).click();
      await page.waitForURL('**/me/rankings');
      assert(pg("SELECT count(*) FROM user_book_ranking_defer WHERE user_id=" + uid +
        " AND book_id=" + deferred) === '1',
        viewport + ': S008 deferred book was not recorded');
      await page.reload();
      assert(await page.locator('.ranking-pair').count() === 0,
        viewport + ': S008 deferred book reappeared without fresh reading');

      const secondChapter = positive(pg("INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount) " +
        "VALUES(" + deferred + ",2,'Новая глава для возвращения','public','free',0) RETURNING id"));
      const secondVersion = positive(pg("INSERT INTO chapter_versions(chapter_id,version_no,body_markdown) " +
        "VALUES(" + secondChapter + ",1,'Новая глава после отсрочки ' || repeat('ч',1200)) RETURNING id"));
      pg("INSERT INTO chapter_publications(chapter_id,version_id) VALUES(" +
        secondChapter + "," + secondVersion + ")");
      await page.goto(base + '/read/' + secondChapter);
      await page.getByRole('button', { name: 'Глава прочитана' }).click();
      await page.waitForURL(base + '/read/' + secondChapter + '#continuation');
      assert(pg("SELECT count(*) FROM reader_chapter_completions WHERE user_id=" + uid +
        " AND book_id=" + deferred) === '2',
        viewport + ': S008 fresh C completion missing');
      assert(pg("SELECT count(*) FROM user_book_ranking_defer WHERE user_id=" + uid +
        " AND book_id=" + deferred) === '0',
        viewport + ': S008 fresh completion did not clear deferral');
      await page.goto(base + '/me/rankings');
      assert(await page.locator('.ranking-pair').getByRole('link',
        { name: 'Книга после отсрочки' }).isVisible(),
        viewport + ': S008 deferred book did not return after fresh reading');
      await page.getByRole('button', { name: 'Первая лучше' }).click();
      await page.waitForURL('**/me/rankings');
      assert(await page.locator('.ranking-books .ranking-book').count() === 3,
        viewport + ': S008 accepted fresh completion did not rank third book');
      await screenshot(page, viewport + '-defer-and-fresh-read');

      // Achievement isolation: S008 already completed several real chapters.
      // F12 must use its own reader, so it still proves zero-before/one-after.
      const badgeContext = await browser.newContext({ viewport: { width, height } });
      try {
        const badgePage = await badgeContext.newPage();
        const badgeEmail = 'f12.visual.' + viewport + '@example.test';
        await badgePage.goto(base + '/register');
        await badgePage.getByLabel('Электронная почта').fill(badgeEmail);
        await badgePage.getByLabel('Пароль (8–128 символов)').fill('F12BrowserSafePassword2026');
        await badgePage.getByLabel('Повторите пароль', { exact: true }).fill(await badgePage.getByLabel('Пароль (8–128 символов)', { exact: true }).inputValue());
        await badgePage.getByRole('button', { name: 'Создать учётную запись' }).click();
        await badgePage.waitForURL('**/me');
        const badgeUid = positive(pg("SELECT id FROM users WHERE email_normalized='" + badgeEmail + "'"));

      // F-12/S046: real Chromium -> C verified completion -> private badge.
      // An empty personal dashboard does not pretend that reading occurred.
      const beforeBadge = await badgePage.goto(base + '/me', { waitUntil: 'networkidle' });
      assert(beforeBadge && beforeBadge.status() === 200,
        viewport + ': private achievement dashboard unavailable');
      await openAchievements(badgePage, viewport, 0);
      assert(await badgePage.getByText('Пока не получено: 0/1 глав').isVisible(),
        viewport + ': opening the dashboard must not grant a badge');

      const chapter = await badgePage.goto(base + '/read/101', { waitUntil: 'networkidle' });
      assert(chapter && chapter.status() === 200,
        viewport + ': trusted free chapter unavailable');
      await badgePage.locator('[data-free-progress-ready="1"]').waitFor();
      const bottomNext = badgePage.locator('[data-reader-nav="bottom"] a[rel="next"]');
      const topNext = badgePage.locator('[data-reader-nav="top"] a[rel="next"]');
      const nextHref = await bottomNext.getAttribute('href');
      assert(nextHref && await topNext.getAttribute('href') === nextHref,
        viewport + ': inconsistent adjacent chapter links');
      assert(await badgePage.locator('form[action="/read/101/complete"]').count() === 1 &&
        await badgePage.locator('form[action="/read/101/complete"]').isHidden(),
        viewport + ': enhanced navigation must retain the server-validated completion form');
      assert(pg('SELECT count(*) FROM reader_chapter_completions WHERE user_id=' + badgeUid) === '0',
        viewport + ': opening a chapter must not grant completion');
      // Keep the paid neighbour out of this isolated achievement scenario.
      const target = new URL(nextHref, base).href;
      const stopAtBoundary = route => route.fulfill({ status: 204 });
      await badgePage.route(target, stopAtBoundary);
      await bottomNext.scrollIntoViewIfNeeded();
      const completionPost = badgePage.waitForResponse(r =>
        r.request().method() === 'POST' && new URL(r.url()).pathname === '/read/101/complete');
      const nextRequest = badgePage.waitForRequest(target);
      await bottomNext.click();
      assert((await completionPost).status() === 204,
        viewport + ': lower navigation did not confirm completion');
      await nextRequest;
      await badgePage.unroute(target, stopAtBoundary);
      assert(pg('SELECT count(*) FROM reader_chapter_completions WHERE user_id=' + badgeUid) === '1',
        viewport + ': missing or duplicate completion fact');
      await badgePage.goto(base + '/read/101', { waitUntil: 'networkidle' });
      const rankings = badgePage.getByRole('link', { name: 'Мои рейтинги' });
      assert(await rankings.isVisible(),
        viewport + ': completed chapter must offer a voluntary rankings link');
      await rankings.click();
      await badgePage.waitForURL('**/me/rankings');

      const withBadge = await badgePage.goto(base + '/me', { waitUntil: 'networkidle' });
      assert(withBadge && withBadge.status() === 200,
        viewport + ': profile unavailable after completion');
      await openAchievements(badgePage, viewport, 1);
      assert(await badgePage.getByText('Получено: 1/1 глав').isVisible(),
        viewport + ': verified chapter did not award the first badge');
      assert(await badgePage.getByText('Дата получения:', { exact: false }).count() === 1,
        viewport + ': first achievement timestamp missing or duplicated');
      assert(pg('SELECT count(*) FROM user_achievement_grants WHERE user_id=' + badgeUid) === '1',
        viewport + ': duplicate or absent immutable achievement grant');
      await screenshot(badgePage, viewport + '-achievement');

      await badgePage.goto(base + '/read/101');
      assert(await badgePage.getByText('Глава уже отмечена прочитанной.').isVisible(),
        viewport + ': completed chapter is still offered for completion');
      await badgePage.goto(base + '/me');
      await openAchievements(badgePage, viewport, 1);
      assert(await badgePage.getByText('Получено: 1/1 глав').isVisible(),
        viewport + ': badge lost after returning to the profile');

      // A different browser identity must not receive these personal facts.
      const guestContext = await browser.newContext({ viewport: { width, height } });
      try {
        const guest = await guestContext.newPage();
        await guest.goto(base + '/me', { waitUntil: 'networkidle' });
        assert(new URL(guest.url()).pathname === '/login',
          viewport + ': guest could see private achievements');
        assert(!(await guest.content()).includes('Получено: 1/1 глав'),
          viewport + ': private badge leaked to a guest');
      } finally {
        await guestContext.close();
      }

      } finally {
        await badgeContext.close();
      }

      await context.close();
      console.log('F05 Chromium ' + viewport + ' PASS: session, skip, resume, tie and real PG');
    }
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error.stack || error); process.exitCode = 1; });
