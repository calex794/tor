'use strict';
// Native recommendations, real C progress and independent choices after runtime retirement.
const {chromium} = require('playwright');
const {assertCurrentSchema,optionalSnapshot,assertNoControls,retiredConsent} = require('./collection_retirement_fixtures.cjs')(sql);
const preview = require('./ci_browser_preview.cjs');
const {benchmarkOrganicActivation} = require('./rec13_organic_load.cjs');
const {execFileSync} = require('node:child_process');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {attachPageProbe}=require('./client_perf_metrics.cjs');
const {captureHome,reportHome}=require('./client_perf_home.cjs');
const db = process.env.APP_URL || '';
const base = process.env.TOR_REC_BASE || 'http://127.0.0.1:3108';
const shots = process.env.TOR_REC_SHOTS || '/tmp/rec13-shots';
const database = new URL(db);
if (database.protocol!=='postgresql:' || database.hostname!=='127.0.0.1'
    || database.port!=='5432' || database.pathname!=='/tor_ci'
    || !/^http:\/\/127\.0\.0\.1:\d+$/.test(base)) throw new Error('isolated loopback tor_ci only');
assert.equal(process.env.GITHUB_ACTIONS,'true','REC13 compatibility load is isolated CI only');
fs.mkdirSync(shots, {recursive:true});
function sql(statement) {
  return execFileSync('psql', ['-X','-A','-t','-q','-v','ON_ERROR_STOP=1','--dbname',db,'--command',statement], {encoding:'utf8'}).trim();
}
function scalar(statement) {
  const result = sql(statement).split('\n').find(line => /^\d+$/.test(line));
  if (result === undefined) throw new Error('expected numeric SQL result');
  return Number(result);
}
async function register(page, email) {
  await page.goto(base+'/register');
  await page.getByLabel('Электронная почта').fill(email);
  await page.getByLabel('Пароль (12–128 символов)').fill('BrowserRec13SafePassword2026');
  await page.getByRole('button',{name:'Создать учётную запись'}).click();
  await page.waitForURL('**/me');
}
async function homeLinks(page) {
  assert.equal((await page.goto(base+'/')).status(),200);
  const links=await page.locator('a[data-flow-link][href^="/books/"]').evaluateAll(
    nodes=>nodes.map(node=>node.getAttribute('href')));
  assert.ok(links.length,'homepage must retain discoverable books');
  assert.equal(new Set(links).size,links.length,'canonical book repeated across homepage shelves');
  return links;
}
async function completeFreeChapter(page, chapter, version) {
  // Functional progress belongs to the AJAX reader; the manual /read route
  // intentionally keeps connect-src closed and submits ordinary POST forms.
  assert.equal((await page.goto(base+`/reader/${chapter}`)).status(),200);
  await page.waitForFunction(() =>
    document.querySelector('[data-free-progress-chapter]')?.dataset.freeProgressReady==='1');
  const progress=await page.evaluate(async ({chapter,version})=>{
    const csrf=document.querySelector('[data-free-progress-chapter]')?.dataset.freeProgressCsrf;
    async function save(offset,revision) {
      const response=await fetch('/api/v1/me/progress/free',{method:'PUT',credentials:'same-origin',headers:{'Content-Type':'application/json','X-CSRF-Token':csrf},body:JSON.stringify({chapter_id:String(chapter),version_id:String(version),block_id:1,char_offset:offset,expected_revision:revision})});
      if (!response.ok) throw new Error('validated progress rejected: '+response.status);
      return response.json();
    }
    const first=await save(3,0);
    await save(13,first.revision);
    return true;
  },{chapter,version});
  assert.equal(progress, true);
}
(async()=>{
  const run = Date.now().toString();
  const email = 'rec13-browser-'+run+'@tor-ci.example';
  const mobileEmail = 'rec13-mobile-'+run+'@tor-ci.example';
  const books=[],denseBooks=[];
  let browser;
  try {
    assertCurrentSchema();
    for (let n=0;n<3;n++) {
      const book=scalar(`INSERT INTO books(source_identity,target_language,title,visibility,access_level)
        VALUES('ci:rec13:browser:${run}:${n}','ru','Browser recommendation ${n}','public','basic') RETURNING id`);
      books.push(book);
      sql(`INSERT INTO book_recommendation_audiences(book_id,audience) VALUES(${book},'general')`);
    }
    const chapters=books.map((id,n)=>{
      const chapter=scalar(`INSERT INTO chapters(book_id,chapter_no,title,visibility)
        VALUES(${id},1,'Настоящее чтение ${n}','public') RETURNING id`);
      const version=scalar(`INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
        VALUES(${chapter},1,'Readable text') RETURNING id`);
      sql(`INSERT INTO chapter_publications(chapter_id,version_id) VALUES(${chapter},${version})`);
      return {chapter,version};
    });
    const book=books[2],{chapter,version}=chapters[2];
    browser=await chromium.launch({headless:true});
    const desktop=await browser.newContext({viewport:{width:1440,height:900}});
    const page=await desktop.newPage();
    const errors=[],unexpectedAnalytics=[];
    let explicitCompatibilityLoad=false;
    page.on('pageerror',error=>errors.push(error.message));
    page.on('request',request=>{
      if (!explicitCompatibilityLoad && /\/api\/v1\/(?:recommendations\/(?:impressions|activate)|discovery\/activate)$/.test(new URL(request.url()).pathname)) {
        unexpectedAnalytics.push(new URL(request.url()).pathname);
      }
    });
    await register(page,email);
    const user=scalar(`SELECT id FROM users WHERE email_normalized='${email}'`);
    // Historical SQL fixtures may be unowned, but this browser test models
    // ordinary Book records: an accountable actor and matching B09 owner rows.
    sql(`BEGIN;
      UPDATE books SET owner_user_id=${user} WHERE id IN(${books.join(',')});
      INSERT INTO book_members(book_id,user_id,role)
        SELECT id,${user},'owner' FROM books WHERE id IN(${books.join(',')})
        ON CONFLICT(book_id,user_id) DO NOTHING;
      COMMIT;`);
    assert.equal(scalar(`SELECT count(*) FROM books WHERE id IN(${books.join(',')}) AND owner_user_id=${user}`),books.length);
    sql(`UPDATE books SET description='Герой исследует мир и развивает систему.',
      genres=ARRAY['Фэнтези','Система'] WHERE id=${books[0]}`);
    await assertNoControls(page);
    assert.equal(scalar(`SELECT count(*) FROM rec_subjects WHERE user_id=${user}`),0);
    assert.equal(scalar(`SELECT count(*) FROM rec_public_books WHERE id IN(${books.join(',')})`),books.length);
    sql(`UPDATE chapters SET title='Исправленное название главы' WHERE id=${chapter}`);
    assert.equal(scalar(`SELECT count(*) FROM rec_public_books WHERE id IN(${books.join(',')})`),books.length);
    await page.goto(base+'/me/recommendations');
    await assertNoControls(page);
    await retiredConsent(page,'/me/recommendations/consent',true);
    assert.equal(scalar(`SELECT count(*) FROM rec_subjects WHERE user_id=${user}`),0);

    let before=optionalSnapshot(user);
    for (const [index,target] of [[0,'/catalog?q=Browser%20recommendation%200'],[1,'/catalog?sort=newest']]) {
      assert.equal((await page.goto(base+target)).status(),200);
      await assertNoControls(page);
      const link=page.locator(`a.book-mini-card__link[href='/books/${books[index]}']`).first();
      assert.ok(await link.isVisible());
      await link.click();
      await page.waitForURL(base+`/books/${books[index]}`);
      await page.goto(base+`/read/${chapters[index].chapter}`);
      await completeFreeChapter(page,chapters[index].chapter,chapters[index].version);
      assert.deepEqual(optionalSnapshot(user),before);
    }

    // The retained 150-request/25rps gate now proves private410 and zero writes
    // for syntactically valid old-client tokens, without seeding retired raw rows.
    explicitCompatibilityLoad=true;
    const organicLoadStarted=process.hrtime.bigint();
    try {
      await benchmarkOrganicActivation({page,sql,user,book:books[0],base,db});
    } finally {
      explicitCompatibilityLoad=false;
      const elapsedSeconds=Number(process.hrtime.bigint()-organicLoadStarted)/1e9;
      console.log(`CI_REC13_STEP_SECONDS stage=organic_post_load seconds=${elapsedSeconds.toFixed(3)}`);
    }
    before=optionalSnapshot(user);

    const disabledJS=await browser.newContext({javaScriptEnabled:false,viewport:{width:1440,height:900}});
    await disabledJS.addCookies(await desktop.cookies());
    const plain=await disabledJS.newPage();
    // A small inventory can place every candidate in a higher-priority
    // homepage shelf. Keep the specific-book native REC check on catalog.
    await homeLinks(plain);
    await plain.goto(base+'/catalog');
    await assertNoControls(plain);
    const nativeRec=plain.locator(`a[data-rec-link][href='/books/${book}']`).first();
    assert.ok(await nativeRec.count());
    await nativeRec.click();
    await plain.waitForURL(base+`/books/${book}`);
    await plain.goto(base+'/catalog?sort=newest');
    const nativeOrganic=plain.locator(`a.book-mini-card__link[href='/books/${books[0]}']`).first();
    assert.ok(await nativeOrganic.count());
    await nativeOrganic.click();
    await plain.waitForURL(base+`/books/${books[0]}`);
    await plain.goto(base+`/reader/${chapter}`);
    const nativeShelfCover=plain.locator('.reader-end-shelf a.book-mini-card__cover-link').first();
    assert.ok(await nativeShelfCover.count(), 'no-JS cover remains a direct Book link');
    assert.match(await nativeShelfCover.getAttribute('href'), /^\/books\/\d+$/);
    await nativeShelfCover.hover();
    await plain.waitForTimeout(380);
    await plain.locator('.reader-end-shelf a.book-mini-card__flip-back-link').first().click();
    await plain.waitForURL(/\/books\/\d+$/);
    assert.deepEqual(optionalSnapshot(user),before);
    await disabledJS.close();

    await homeLinks(page);
    for (const target of ['/catalog', `/books/${book}`, '/me/library', `/read/${chapter}`]) {
      assert.equal((await page.goto(base+target)).status(),200,target);
      assert.ok(await page.locator('[data-rec-panel]').count(),'panel absent on '+target);
      if (target === `/read/${chapter}`) {
        assert.equal(await page.locator('.reader-end-shelf[data-rec-panel]').count(),1,'free /read must use one relation-weighted shelf');
        assert.equal(await page.locator('[data-rec-panel]').count(),1,'free /read has duplicate placement');
      }
      await assertNoControls(page);
    }
    assert.equal((await page.goto(base+`/reader/${chapter}`)).status(),200);
    assert.equal(await page.locator('.reader-end-shelf[data-rec-panel]').count(),1,'free /reader must use one relation-weighted shelf');
    assert.equal(await page.locator('[data-rec-panel]').count(),1,'free /reader has duplicate placement');
    await page.goto(base+'/catalog');
    const card=page.locator('[data-rec-card]').filter({has:page.locator(`a[href='/books/${book}']`)}).first();
    await card.scrollIntoViewIfNeeded();
    assert.equal(await card.getAttribute('data-rec-ticket'),null);
    await card.locator('a[data-rec-link]').click();
    await page.waitForURL(base+`/books/${book}`);
    await page.goto(base+`/read/${chapter}`);
    await completeFreeChapter(page,chapter,version);
    assert.equal(scalar(`SELECT count(*) FROM reader_chapter_starts WHERE user_id=${user}`),3);
    assert.equal(scalar(`SELECT count(*) FROM reader_chapter_completions WHERE user_id=${user}`),3);
    assert.deepEqual(optionalSnapshot(user),before);

    // Hover scrolls the reader. Check preview after the canonical free-progress
    // CAS flow so native scroll persistence cannot race our explicit revision 0.
    assert.equal((await page.goto(base+`/reader/${chapter}`)).status(),200);
    const flipped=page.locator('.reader-end-shelf [data-reader-shelf-card]')
      .filter({has:page.locator(`a.book-mini-card__cover-link[href='/books/${books[0]}']`)}).first();
    assert.equal(await flipped.count(),1,'source-owned candidate must have a cover');
    assert.match(await flipped.locator('.book-mini-card__flip-back').textContent(),
      /Герой исследует мир и развивает систему/);
    assert.match(await flipped.locator('.book-mini-card__flip-back').textContent(),/Фэнтези/);
    assert.equal(await flipped.locator('.book-mini-card__flip-info').getAttribute('aria-expanded'),'false');
    await flipped.locator('.book-mini-card__cover-link').hover();
    await page.waitForTimeout(420);
    const transform=await flipped.locator('.book-mini-card__flip-inner')
      .evaluate(el=>getComputedStyle(el).transform);
    assert.notEqual(transform,'none','desktop hover must rotate cover');
    await assertNoControls(page);
    const touch=await browser.newContext({viewport:{width:390,height:844},isMobile:true,hasTouch:true});
    const touchPage=await touch.newPage();
    assert.equal((await touchPage.goto(base+`/reader/${chapter}`)).status(),200);
    const touchCard=touchPage.locator('.reader-end-shelf [data-reader-shelf-card]').first();
    assert.ok(await touchCard.count(),'touch shelf must be visible');
    const info=touchCard.locator('[data-reader-shelf-info]');
    await info.tap();
    assert.equal(await info.getAttribute('aria-expanded'),'true');
    assert.equal(await touchCard.getAttribute('data-flipped'),'true');
    await info.tap();
    assert.equal(await info.getAttribute('aria-expanded'),'false');
    assert.equal(await touchCard.getAttribute('data-flipped'),null);
    await touch.close();

    await page.goto(base+'/catalog');
    const hiding=page.locator('[data-rec-card]').filter({has:page.locator(`a[href='/books/${book}']`)}).first();
    await hiding.getByRole('button',{name:'Не интересно'}).click();
    await page.waitForURL('**/me/recommendations');
    await assertNoControls(page);
    const saved=sql(`SELECT row_to_json(p) FROM rec_book_preferences p WHERE user_id=${user} AND book_id=${book}`);
    await retiredConsent(page,'/me/recommendations/consent',false);
    await retiredConsent(page,'/me/recommendations/flow-consent',true);
    assert.equal(sql(`SELECT row_to_json(p) FROM rec_book_preferences p WHERE user_id=${user} AND book_id=${book}`),saved);
    await page.goto(base+'/catalog');
    assert.equal(await page.locator(`a[data-rec-link][href='/books/${book}']`).count(),0);

    const mobile=await browser.newContext({viewport:{width:390,height:844}});
    const mobilePage=await mobile.newPage();
    mobilePage.on('pageerror',error=>errors.push(error.message));
    await register(mobilePage,mobileEmail);
    const mobileUser=scalar(`SELECT id FROM users WHERE email_normalized='${mobileEmail}'`);
    const mobileBefore=optionalSnapshot(mobileUser);
    await assertNoControls(mobilePage);
    await mobilePage.goto(base+'/catalog');
    assert.ok(await mobilePage.locator(`a[data-rec-link][href='/books/${book}']`).count(),
      'explicit choice leaked to another actor');
    await mobilePage.goto(base+'/catalog?q=Browser%20recommendation%201');
    await assertNoControls(mobilePage);
    await mobilePage.locator(`a.book-mini-card__link[href='/books/${books[1]}']`).first().click();
    await mobilePage.waitForURL(base+`/books/${books[1]}`);
    await mobilePage.goto(base+`/read/${chapters[1].chapter}`);
    await completeFreeChapter(mobilePage,chapters[1].chapter,chapters[1].version);
    assert.equal(scalar(`SELECT count(*) FROM reader_chapter_completions WHERE user_id=${mobileUser}`),1);
    assert.deepEqual(optionalSnapshot(mobileUser),mobileBefore);
    await page.goto(base+'/me/recommendations');
    const restoring=page.locator('article').filter({has:page.locator(`a[href='/books/${book}']`)}).first();
    await restoring.getByRole('button',{name:'Вернуть в рекомендации'}).click();
    await page.waitForURL('**/me/recommendations');
    assert.deepEqual(optionalSnapshot(user),before);
    assert.equal(scalar(`SELECT count(*) FROM reader_chapter_completions WHERE user_id=${user}`),3);

    // Independent dense inventory: exceed the complete reservation bound
    // (116) without changing the three chapter fixtures used above.
    const extra=sql(`INSERT INTO books(source_identity,target_language,title,visibility,access_level)
      SELECT 'ci:rec13:dense:${run}:'||n,'ru','Home candidate '||n,'public','basic'
      FROM generate_series(1,130) n RETURNING id`).split('\n').map(Number);
    assert.equal(extra.length,130);
    assert.ok(extra.every(id=>Number.isSafeInteger(id)&&id>0));
    denseBooks.push(...extra);
    const desktopProbe=await attachPageProbe(page);
    const mobileProbe=await attachPageProbe(mobilePage);
    desktopProbe.resetNetwork();
    const links=await homeLinks(page);
    const desktopHome=await captureHome(page,desktopProbe,'personalized-home');
    // Different reading histories reserve different books on earlier shelves.
    // Prove the precondition for both users before testing isolation of Hide.
    mobileProbe.resetNetwork();
    await homeLinks(mobilePage);
    const mobileHome=await captureHome(mobilePage,mobileProbe,'personalized-home');
    const recLinks=actor=>actor.locator('[data-rec-panel] a[data-rec-link]').evaluateAll(
      nodes=>nodes.map(node=>node.getAttribute('href')));
    const desktopRec=await recLinks(page);
    const mobileRec=await recLinks(mobilePage);
    assert.ok(desktopRec.length && mobileRec.length,'both readers need native homepage REC');
    assert.equal(desktopHome.home.recommendationLinks,desktopRec.length);
    assert.equal(mobileHome.home.recommendationLinks,mobileRec.length);
    reportHome(browser,shots,'client-perf-home-personalized.json',
      'real-pg-two-readers-distinct-history-dense-inventory',[
        {device:'desktop',phase:'existing-context',sample:desktopHome},
        {device:'mobile',phase:'existing-context',sample:mobileHome},
      ]);
    const href=desktopRec.find(link=>mobileRec.includes(link) &&
      denseBooks.includes(Number(link.split('/').pop())));
    assert.ok(href,'two readers must share a visible REC control before Hide');
    assert.equal(mobileRec.filter(link=>link===href).length,1);
    assert.match(href,/^\/books\/\d+$/);
    assert.equal(links.filter(link=>link===href).length,1);
    await page.locator('[data-rec-panel]').scrollIntoViewIfNeeded();
    await page.screenshot({path:path.join(shots,'rec13-desktop.png'),fullPage:true});
    await preview(page,'rec13-desktop','[data-rec-panel]');

    const native=await browser.newContext({javaScriptEnabled:false,viewport:{width:1440,height:900}});
    await native.addCookies(await desktop.cookies());
    const nativePage=await native.newPage();
    await homeLinks(nativePage);
    const nativeLink=nativePage.locator('[data-rec-panel] a[data-rec-link]').first();
    assert.ok(await nativeLink.count(),'dense no-JS homepage REC link missing');
    const nativeHref=await nativeLink.getAttribute('href');
    await nativeLink.click();
    await nativePage.waitForURL(base+nativeHref);
    await native.close();

    const homeCard=page.locator('[data-rec-panel] [data-rec-card]').filter({
      has:page.locator(`a[data-rec-link][href='${href}']`)
    }).first();
    // HOME-V10 deliberately keeps the native feedback form inside a collapsed menu.
    const actions=homeCard.locator('details.home-rec-actions');
    assert.equal(await actions.count(),1,'REC card must expose its native actions');
    await actions.locator('summary').click();
    assert.equal(await actions.getAttribute('open'),'');
    await homeCard.getByRole('button',{name:'Не интересно'}).click();
    await page.waitForURL('**/me/recommendations');
    const target=Number(href.split('/').pop());
    assert.ok(denseBooks.includes(target),'target must be an owned disposable fixture book');
    // The global strip and optional ranks can rotate between requests.
    // Pin this isolated fixture's recency, not any production policy or
    // actor state. Test live homepage visibility and independent feed ACL
    // instead of requiring a book to stay in the same rotating placement.
    sql(`UPDATE books SET created_at=clock_timestamp() WHERE id=${target}`);
    const isHidden=actor=>scalar(`SELECT count(*) FROM rec_book_preferences
      WHERE user_id=${actor} AND book_id=${target} AND hidden AND expires_at>now()`);
    const independentFeed=async actorPage=>{
      const response=await actorPage.request.get(base+'/api/v1/recommendations?surface=home&limit=20');
      assert.equal(response.status(),200);
      const feed=await response.json();
      return feed.items.filter(item=>String(item.book_id)===String(target)).length;
    };
    assert.equal(isHidden(user),1);
    assert.equal(isHidden(mobileUser),0,'Hide mutated another actor preference');
    assert.equal(await independentFeed(page),0,'hidden book entered the independent feed');
    assert.equal(await independentFeed(mobilePage),1,'Hide affected another actor feed');
    const hiddenLinks=await homeLinks(page);
    assert.ok(!hiddenLinks.includes(href),'hidden book leaked to another homepage shelf');
    assert.equal(await page.locator(`[data-rec-panel] a[data-rec-link][href='${href}']`).count(),0);
    const otherLinks=await homeLinks(mobilePage);
    assert.equal(otherLinks.filter(link=>link===href).length,1,
      'homepage exclusion leaked to another actor');
    await mobilePage.locator('[data-rec-panel]').scrollIntoViewIfNeeded();
    assert.ok(await mobilePage.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
    await mobilePage.screenshot({path:path.join(shots,'rec13-mobile.png'),fullPage:true});
    await preview(mobilePage,'rec13-mobile','[data-rec-panel]');
    await mobile.close();

    await page.goto(base+'/me/recommendations');
    await page.locator('article').filter({has:page.locator(`a[href='${href}']`)}).first()
      .getByRole('button',{name:'Вернуть в рекомендации'}).click();
    await page.waitForURL('**/me/recommendations');
    assert.equal(isHidden(user),0);
    assert.equal(isHidden(mobileUser),0);
    assert.equal(await independentFeed(page),1,'restore did not restore independent feed');
    const restoredLinks=await homeLinks(page);
    assert.equal(restoredLinks.filter(link=>link===href).length,1,
      'restored book missing from homepage');
    assert.deepEqual(optionalSnapshot(user),before);
    assert.deepEqual(unexpectedAnalytics,[]);
    assert.deepEqual(errors,[]);
    console.log('REC13 browser PASS: native contextual links on five surfaces, search/catalog and mobile real C completions, current194 barrier, 150 private410 old-client payloads/zero writes, explicit hide/restore, no-JS links');
  } finally {
    if (browser) await browser.close();
    // Fixtures live only in tor_ci; preserve unrelated data and immutable events.
    if (denseBooks.length) sql(`DELETE FROM books WHERE id IN(${denseBooks.join(',')})`);
    if (books.length) sql(`BEGIN;
      DELETE FROM book_members WHERE book_id IN(${books.join(',')});
      DELETE FROM books WHERE id IN(${books.join(',')});
      COMMIT;`);
    sql(`DELETE FROM users WHERE email_normalized IN('${email}','${mobileEmail}')`);
  }
})().catch(error=>{console.error(error);process.exitCode=1;});
