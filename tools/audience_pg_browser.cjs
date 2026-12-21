'use strict';
const intents = require('./audience_intent_pg_helpers.cjs');
const canonical = require('./audience_canonical_pg_helpers.cjs');
const seo = require('./audience_seo_pg_helpers.cjs');
// FLOW: actual account forms, C progress, administrator page and two viewports.
// Reuses the already running isolated PostgreSQL/Chromium acceptance server.
const {chromium} = require('playwright');
const {execFileSync} = require('node:child_process');
const {randomBytes} = require('node:crypto');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const db = process.env.APP_URL || '';
const base = process.env.TOR_AUDIENCE_BASE || 'http://127.0.0.1:3108';
const shots = process.env.TOR_AUDIENCE_SHOTS || '/tmp/audience-browser-shots';
const parsed = new URL(db);
if (parsed.protocol !== 'postgresql:' || parsed.hostname !== '127.0.0.1'
    || parsed.port !== '5432' || parsed.pathname !== '/tor_ci'
    || !/^http:\/\/127\.0\.0\.1:\d+$/.test(base)) {
  throw new Error('Audience acceptance requires disposable loopback tor_ci');
}
fs.mkdirSync(shots, {recursive:true});

function sql(statement) {
  return execFileSync('psql', ['-X','-A','-t','-q','-v','ON_ERROR_STOP=1',
    '--dbname',db,'--command',statement], {encoding:'utf8'}).trim();
}
function scalar(statement) {
  const raw = sql(statement);
  assert.match(raw, /^\d+$/, 'expected scalar database fact');
  return Number(raw);
}
async function register(page, email) {
  await page.goto(base+'/register');
  await page.getByLabel('Электронная почта').fill(email);
  await page.getByLabel('Пароль (12–128 символов)').fill(randomBytes(24).toString('hex'));
  await page.getByRole('button', {name:'Создать учётную запись'}).click();
  await page.waitForURL('**/me');
}
async function privateResponse(response, status, label='private response') {
  assert.equal(response.status(), status, label);
  const headers = await response.allHeaders();
  assert.equal(headers['cache-control'], 'no-store');
  assert.match(headers['x-robots-tag'], /noindex/);
  assert.match(headers['x-robots-tag'], /nofollow/);
}
async function numbers(page, period='current') {
  return page.getByTestId('audience-'+period).evaluate(section => {
    const value = metric => {
      const element = section.querySelector(`[data-metric="${metric}"]`);
      // Missing measurements stay nonnumeric in the page; only this test's
      // before/after arithmetic needs a zero baseline for an empty source.
      return element ? Number(element.textContent.trim()) : 0;
    };
    return {starts:value('starts'), completions:value('completions'), readers:value('readers')};
  });
}
async function periodBoundaries(page, days) {
  const result = await page.evaluate(() => {
    const times = period => Array.from(document.querySelectorAll(
      `[data-testid="audience-${period}"] time[datetime]`
    ), node => Date.parse(node.getAttribute('datetime')));
    return {current:times('current'), previous:times('previous')};
  });
  assert.equal(result.current.length, 2);
  assert.equal(result.previous.length, 2);
  assert.equal(result.current[0], result.previous[1], 'comparison intervals must touch');
  for (const pair of [result.current, result.previous]) {
    assert.equal(pair[1]-pair[0], days*86400000, 'period must have exact duration');
  }
}

(async () => {
  const run = Date.now()+'-'+randomBytes(4).toString('hex');
  const adminEmail = `audience-admin-${run}@tor-ci.example`;
  const readerEmail = `audience-reader-${run}@tor-ci.example`;
  let browser, book, administrator, reader;
  try {
    browser = await chromium.launch({headless:true});
    const adminContext = await browser.newContext({viewport:{width:1440,height:900}});
    const readerContext = await browser.newContext({viewport:{width:390,height:844}});
    const guestContext = await browser.newContext({viewport:{width:390,height:844}});
    const adminPage = await adminContext.newPage();
    const readerPage = await readerContext.newPage();
    const guestPage = await guestContext.newPage();
    const errors = [];
    adminPage.on('pageerror', error => errors.push(error.message));
    await register(adminPage, adminEmail);
    await register(readerPage, readerEmail);
    administrator = scalar(`SELECT id FROM users WHERE email_normalized='${adminEmail}'`);
    reader = scalar(`SELECT id FROM users WHERE email_normalized='${readerEmail}'`);
    sql(`INSERT INTO account_roles(user_id,role) VALUES(${administrator},'administrator')`);

    assert.equal((await adminPage.goto(base+'/me')).status(), 200);
    const audienceLink = adminPage.getByRole('link', {name:'Аудитория',exact:true});
    assert.ok(await audienceLink.isVisible(), 'administrator must discover the report in their account');
    await audienceLink.click();
    await adminPage.waitForURL(base+'/odmen/audience');
    // A verified administrator must also fail to reach the retired namespace.
    // Test GET pages, a formerly privileged API, and a money-mutating POST.
    for (const obsolete of [
      '/admin/audience',
      '/admin/finance/refunds',
      '/api/v1/admin/recommendations/quality',
    ]) {
      const denied = await adminContext.request.get(base+obsolete);
      assert.equal(denied.status(), 404, 'obsolete admin GET must be absent: '+obsolete);
    }
    const obsoleteWrite = await adminContext.request.post(
      base+'/admin/finance/refunds/prepare', {data:{}});
    assert.equal(obsoleteWrite.status(), 404,
      'obsolete admin refund POST must be absent even for an administrator');
    assert.equal((await readerPage.goto(base+'/me')).status(), 200);
    assert.equal(await readerPage.locator('a[href="/odmen/audience"]').count(), 0,
      'reader account must not advertise the administrator report');

    await privateResponse(await guestPage.goto(base+'/odmen/audience'), 401);
    assert.equal(await guestPage.locator('[data-metric]').count(), 0);
    await privateResponse(await readerPage.goto(base+'/odmen/audience'), 403);
    assert.equal(await readerPage.locator('[data-metric]').count(), 0);
    await privateResponse(await adminPage.goto(base+'/odmen/audience?days=7'), 200);
    const before = await numbers(adminPage);
    const intentBefore = await intents.snapshot(adminPage);

    // Public reading does not need an owner or unrelated immutable share history.
    book = scalar(`INSERT INTO books(source_identity,target_language,title,visibility,access_level)
      VALUES('ci:audience:browser:${run}','ru','AUDIENCE-PRIVATE-SENTINEL-${run}','public','basic') RETURNING id`);
    const chapter = scalar(`INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
      VALUES(${book},1,'Audience browser chapter','public','free',0) RETURNING id`);
    const version = scalar(`INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
      VALUES(${chapter},1,'Audience text') RETURNING id`);
    sql(`INSERT INTO chapter_publications(chapter_id,version_id) VALUES(${chapter},${version})`);
    assert.equal((await readerPage.goto(base+`/reader/${chapter}`)).status(), 200);
    const csrf = (await readerContext.cookies()).find(cookie => cookie.name === 'tor-dev-csrf')?.value;
    assert.ok(csrf, 'normal account UI must issue the CSRF cookie');
    await readerPage.evaluate(async ({chapter,version,csrf}) => {
      async function save(offset, revision, expected=200) {
        const response = await fetch('/api/v1/me/progress/free', {
          method:'PUT', credentials:'same-origin',
          headers:{'Content-Type':'application/json','X-CSRF-Token':csrf},
          body:JSON.stringify({chapter_id:String(chapter), version_id:String(version),
            block_id:1, char_offset:offset, expected_revision:revision}),
        });
        if (response.status !== expected) throw new Error('C progress status: '+response.status+', expected '+expected);
        return expected === 200 ? (await response.json()).revision : null;
      }
      const first = await save(3, 0);
      const finished = await save(13, first);
      await save(13, finished, 409);
    }, {chapter,version,csrf});
    assert.equal(scalar(`SELECT count(*) FROM reader_chapter_starts WHERE user_id=${reader} AND chapter_id=${chapter}`), 1);
    assert.equal(scalar(`SELECT count(*) FROM reader_chapter_completions WHERE user_id=${reader} AND chapter_id=${chapter}`), 1);
    const event = sql(`SELECT source_event_id FROM reader_chapter_completions WHERE user_id=${reader} AND chapter_id=${chapter}`);
    await intents.choices(readerPage,book,csrf);
    await intents.choices(readerPage,book,csrf); // idempotent repeated user commands
    await privateResponse(await adminPage.goto(base+'/odmen/audience?days=7'),200);
    intents.delta(intentBefore,await intents.snapshot(adminPage),1);
    await intents.choices(readerPage,book,csrf,true);
    await privateResponse(await adminPage.goto(base+'/odmen/audience?days=7'),200);
    intents.delta(intentBefore,await intents.snapshot(adminPage),0);
    await intents.choices(readerPage,book,csrf);
    await canonical.check({adminPage,readerPage,guestPage,base,shots,book,run,sql,privateResponse,event});
    await seo.check({adminPage,readerPage,guestPage,base,shots,book,run,sql,privateResponse});
    sql(`UPDATE books SET admin_hold=true WHERE id=${book}`);

    for (const width of [390,1440]) {
      await adminPage.setViewportSize({width,height:width === 390 ? 844 : 900});
      await privateResponse(await adminPage.goto(base+'/odmen/audience?days=7'), 200);
      const nav = adminPage.locator('.admin-shell__nav');
      assert.equal(await nav.count(), 1);
      assert.equal(await nav.locator('[aria-current]').getAttribute('href'), '/odmen/audience');
      const after = await numbers(adminPage);
      for (const field of ['starts','completions','readers']) {
        assert.equal(after[field], before[field]+1, `C ${field} must count the real fact once`);
      }
      const summary = adminPage.locator('.audience-overview__summary');
      assert.equal(await summary.locator('[data-overview-metric]').count(), 4);
      await adminPage.evaluate(() => window.scrollTo(0, 0));
      assert.ok(await summary.locator('[data-overview-metric]').evaluateAll(metrics =>
        metrics.every(metric => metric.getBoundingClientRect().bottom <= innerHeight)),
        `all four audience metrics should be on the initial ${width}px screen`);
      for (const field of ['starts','completions','readers']) {
        assert.equal(Number(await summary.locator('[data-overview-metric="'+field+'"]').textContent()), after[field],
          'overview must use the same confirmed reading facts');
      }
      const observed = adminPage.locator('[data-testid="audience-observed-current"] [data-metric="observed-total"]');
      const saved = await observed.count() ? (await observed.textContent()).trim() : 'Нет измерения';
      assert.equal((await summary.locator('[data-overview-metric="views"]').textContent()).trim(), saved);
      const geometry = await adminPage.locator('.admin-report-filters').evaluate(form => ({
        width: form.clientWidth, scroll: form.scrollWidth,
        controls: [...form.querySelectorAll('select,button')].map(node => node.getBoundingClientRect().height),
      }));
      assert.ok(geometry.scroll <= geometry.width + 1 && geometry.controls.every(h => h >= 43.9),
        'overview filter geometry '+JSON.stringify(geometry));
      assert.ok(await adminPage.locator('.audience-overview__reports a').count() >= 12,
        'report destinations lost');
      const method = adminPage.locator('details').filter({hasText:'Как считается чтение глав'});
      assert.equal(await method.getAttribute('open'), null);
      await method.locator('summary').press('Enter');
      assert.notEqual(await method.getAttribute('open'), null);
      await method.locator('summary').press('Enter');
      await summary.screenshot({path:path.join(shots,`audience-overview-${width}.png`)});
      await periodBoundaries(adminPage, 7);
      intents.delta(intentBefore,await intents.snapshot(adminPage),1);
      await adminPage.getByTestId('audience-intents').screenshot({path:path.join(shots,`audience-intents-${width}.png`)});
      const html = await adminPage.content();
      for (const forbidden of ['AUDIENCE-PRIVATE-SENTINEL', readerEmail, 'Audience text', event]) {
        assert.ok(!html.includes(forbidden), 'aggregate page exposed a source identity or content');
      }
      assert.ok(await adminPage.evaluate(() => document.documentElement.scrollWidth <= innerWidth+1),
        'audience page has horizontal overflow');
      await adminPage.screenshot({path:path.join(shots,`audience-${width}.png`),fullPage:true});
      await adminPage.locator('select[name="days"]').selectOption('30');
      const filters = adminPage.locator('form[action="/odmen/audience"]');
      await filters.locator('select[name="time_zone"]').selectOption('Europe/Moscow');
      await filters.getByRole('button').click();
      await adminPage.waitForURL(url => url.pathname==='/odmen/audience' &&
        url.searchParams.get('days')==='30' && url.searchParams.get('time_zone')==='Europe/Moscow');
      await periodBoundaries(adminPage, 30);
      const readingTime = adminPage.locator('.audience-overview__reports').getByRole('link',
        {name:'Подтверждённое чтение по времени'});
      const readingUrl = new URL(await readingTime.getAttribute('href'), base);
      assert.equal(readingUrl.searchParams.get('days'), '30');
      assert.equal(readingUrl.searchParams.get('time_zone'), 'Europe/Moscow');
    }
    for (const days of [1,90]) {
      await privateResponse(await adminPage.goto(base+`/odmen/audience?days=${days}`), 200,
        'audience overview period '+days);
      await periodBoundaries(adminPage, days);
      assert.equal(await adminPage.locator('select[name="days"]').inputValue(), String(days));
    }
    for (const width of [1440,390]) {
      await require('./enot_reader_audit.cjs')(adminContext, base, shots,
        width === 1440 ? 'desktop' : 'mobile', width, width === 390 ? 844 : 900, [
          ['/odmen', '/odmen'],
          ['/odmen/audience/continuations', '/odmen/audience/continuations'],
          ['/odmen/book-comment-appeals', '/odmen/book-comment-appeals'],
          ['/odmen/book-reports', '/odmen/book-reports'],
          ['/odmen/finance/refunds', '/odmen/finance/refunds'],
          ['/odmen/free-comment-appeals', '/odmen/free-comment-appeals'],
          ['/odmen/free-comment-reports', '/odmen/free-comment-reports'],
          ['/odmen/mail', '/odmen/mail'],
          ['/odmen/mail/book-rooms', '/odmen/mail/book-rooms'],
          ['/odmen/mail/groups', '/odmen/mail/groups'],
          ['/odmen/paid-comment-appeals', '/odmen/paid-comment-appeals'],
          ['/odmen/paid-comment-reports', '/odmen/paid-comment-reports'],
          ['/odmen/recommendation-reports', '/odmen/recommendation-reports'],
          ['/odmen/recommendations/manage', '/odmen/recommendations/manage'],
          ['/odmen/recommendations/shelf-preview', '/odmen/recommendations/shelf-preview'],
          ['/odmen/security/sessions', '/odmen/security/sessions'],
          ['/odmen/storage/g09', '/odmen/storage/g09'],
          ['/odmen/storage/s3', '/odmen/storage/s3'],
          ['/odmen/support', '/odmen/support'],
          ['/odmen/surprises', '/odmen/surprises'],
          ['/odmen/system-mail', '/odmen/system-mail'],
        ], 'existing-admin');
    }
    // Read-only fixtures for the shared admin table and record components.
    for (const width of [390,1440]) {
      await adminPage.setViewportSize({width,height:900});
      const continuation = await adminPage.goto(base+'/odmen/audience/continuations');
      assert.equal(continuation.status(), 200);
      const table = adminPage.locator('.admin-table--continuations');
      assert.equal(await table.count(),1);
      await require('./enot_admin_table.cjs').assertAdminTable(table,{numericLast:true});
      await adminPage.screenshot({path:path.join(shots,`admin-continuations-${width}.png`),fullPage:true});
      await privateResponse(await adminPage.goto(base+'/odmen/security/sessions?user_id='+reader),200);
      const records = adminPage.locator('article.admin-record');
      assert.ok(await records.count() >= 1, 'reader session is missing');
      const action = records.first().locator('details');
      const password = action.locator('input[name="current_password"]');
      assert.equal(await action.getAttribute('open'), null);
      assert.equal(await password.isVisible(), false);
      await action.locator('summary').press('Enter');
      await password.waitFor({state:'visible'});
      assert.equal(await password.getAttribute('required'),'');
      assert.ok(await adminPage.evaluate(() => document.documentElement.scrollWidth<=innerWidth+1));
      await adminPage.screenshot({path:path.join(shots,`admin-session-records-${width}.png`),fullPage:true});
    }
    const episodes = base+'/odmen/audience?days=7&view=reading_episodes';
    await privateResponse(await guestPage.goto(episodes),401);
    await privateResponse(await readerPage.goto(episodes),403);
    await privateResponse(await adminPage.goto(episodes+'&time_zone=Europe/Moscow'),400);
    await privateResponse(await adminPage.goto(episodes+'&reader=1'),400);
    await privateResponse(await adminPage.goto(episodes),200);
    const nextCount = () => adminPage.getByTestId('episodes-current').evaluate(section =>
      Number(section.querySelector('[data-metric="next"]')?.textContent || 0));
    const oldNext = await nextCount();
    sql(`UPDATE books SET admin_hold=false WHERE id=${book}`);
    const next = scalar(`INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
      VALUES(${book},2,'Audience second chapter','public','free',0) RETURNING id`);
    const edition = scalar(`INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
      VALUES(${next},1,'Audience text') RETURNING id`);
    sql(`INSERT INTO chapter_publications(chapter_id,version_id) VALUES(${next},${edition})`);
    assert.equal((await readerPage.goto(base+'/reader/'+next)).status(),200);
    // Opening the page alone must never manufacture a confirmed transition.
    await privateResponse(await adminPage.reload(),200);
    assert.equal(await nextCount(),oldNext);
    await readerPage.evaluate(async ({next,edition,csrf})=>{
      const url='/api/v1/me/progress/free';
      const cursor=await (await fetch(url+'?chapter_id='+next)).json();
      const saved=await fetch(url,{method:'PUT',credentials:'same-origin',
        headers:{'Content-Type':'application/json','X-CSRF-Token':csrf},
        body:JSON.stringify({chapter_id:String(next),version_id:String(edition),
          block_id:1,char_offset:3,expected_revision:cursor.revision})});
      if(!saved.ok)throw Error('next chapter progress '+saved.status);
    },{next,edition,csrf});
    for (const width of [390,1440]) {
      await adminPage.setViewportSize({width,height:900});
      await privateResponse(await adminPage.goto(base+'/odmen/audience?days=7'),200);
      await adminPage.getByRole('link',{name:'Эпизоды чтения и переходы между главами'}).click();
      await adminPage.waitForURL(episodes);
      assert.equal(await nextCount(),oldNext+1);
      assert.equal(await adminPage.getByTestId('episodes-previous').count(),1);
      assert.ok(await adminPage.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
      const html=await adminPage.content();
      for(const token of [readerEmail,event,'AUDIENCE-PRIVATE-SENTINEL','Audience text']) {
        assert.ok(!html.includes(token),'chapter report leaked source data');
      }
      await adminPage.screenshot({path:path.join(shots,`reading-episodes-${width}.png`),fullPage:true});
    }
    const quality = base+'/odmen/audience/books?days=7&view=quality&after_id='+(Number(book)-1);
    await privateResponse(await readerPage.goto(quality),403);
    for(const width of [390,1440]) {
      await adminPage.setViewportSize({width,height:900});
      await privateResponse(await adminPage.goto(quality),200);
      const table=adminPage.getByTestId('flow-quality');
      assert.equal(await table.count(),1);
      const link=table.getByRole('link',{name:'AUDIENCE-PRIVATE-SENTINEL-'+run});
      assert.equal(await link.count(),1);
      assert.ok(await adminPage.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
      await link.click();
      await adminPage.waitForURL(url=>url.searchParams.get('view')==='chapters'
        &&url.searchParams.get('book_id')===String(book));
      const rows=adminPage.getByTestId('flow-duration').locator('tbody tr');
      assert.equal(await rows.count(),2);
      assert.match(await rows.first().innerText(),/Audience browser chapter/);
      assert.ok(await adminPage.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
      const chapterHtml=await adminPage.content();
      for(const token of [readerEmail,event,'Audience text']) assert.ok(!chapterHtml.includes(token));
      const catalogue=base+'/odmen/audience/books?days=7&view=catalog';
      await privateResponse(await adminPage.goto(catalogue+'&find_id='+book),200);
      await adminPage.locator('#duration-id').fill(String(book));
      await adminPage.locator('#duration-presence').selectOption('all');
      await Promise.all([
        adminPage.waitForNavigation(),
        adminPage.locator('form.audience-books-filters button[type=submit]').click()
      ]);
      const filtered=adminPage.getByTestId('flow-duration');
      assert.equal(await filtered.locator('tbody tr').count(),1);
      assert.match(await filtered.innerText(),/AUDIENCE-PRIVATE-SENTINEL/);
      assert.match(await filtered.innerText(),/Показы HOME, 24 ч\./);
      assert.ok(await adminPage.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
    }
    await require('./flow_report_visual.cjs').inspectReport(adminContext, base, shots);
    sql(`UPDATE account_roles SET is_active=false WHERE user_id=${administrator} AND role='administrator'`);
    await privateResponse(await adminPage.goto(base+'/odmen/audience/commerce?days=7'),403);
    assert.equal(await adminPage.getByTestId('flow-book-sales').count(),0);
    assert.equal(await adminPage.getByTestId('flow-layer-sales').count(),0);
    await privateResponse(await adminPage.goto(quality),403);
    assert.equal(await adminPage.getByTestId('flow-quality').count(),0);
    console.log('FLOW_QUALITY_BROWSER_OK widths=390,1440 chapters=2 revoked=403');
    await privateResponse(await adminPage.goto(episodes),403);
    console.log('FLOW_EPISODES_BROWSER_OK widths=390,1440 GET_delta=0 progress_delta=1 revoked=403');
    await privateResponse(await adminPage.goto(base+'/odmen/audience'), 403);
    await privateResponse(await adminPage.goto(base+'/odmen/audience/reading'), 403);
    await privateResponse(await adminPage.goto(base+'/odmen/audience/seo'), 403);
    assert.equal(await adminPage.locator('.admin-shell__nav').count(), 0);
    assert.equal(await adminPage.locator('[data-metric]').count(), 0,
      'revoked administrator must not receive audience data');
    assert.equal((await adminPage.goto(base+'/me')).status(), 200);
    assert.equal(await adminPage.locator('a[href="/odmen/audience"]').count(), 0,
      'revoked administrator must lose the report link without losing their session');
    assert.deepEqual(errors, []);
    console.log('FLOW audience browser PASS: actual C progress/replay, live admin role/revocation, private aggregates, 1/7/30/90 periods, 390/1440 px');
  } finally {
    if (browser) await browser.close();
    if (administrator) sql(`DELETE FROM account_roles WHERE user_id=${administrator}`);
    if (book) sql(`BEGIN;
      DELETE FROM reader_book_positions WHERE book_id=${book};
      DELETE FROM reader_chapter_starts WHERE book_id=${book};
      DELETE FROM reader_chapter_completions WHERE book_id=${book};
      DELETE FROM reader_saved_free_chapters WHERE user_id=${reader} AND chapter_id IN(SELECT id FROM chapters WHERE book_id=${book});
      DELETE FROM chapter_publications WHERE chapter_id IN(SELECT id FROM chapters WHERE book_id=${book});
      DELETE FROM book_members WHERE book_id=${book};
      DELETE FROM books WHERE id=${book};
      COMMIT`);
    sql(`DELETE FROM users WHERE email_normalized IN('${adminEmail}','${readerEmail}')`);
  }
})().catch(error => {console.error(error);process.exitCode=1;});
