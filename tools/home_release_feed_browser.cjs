'use strict';
// HOME-FEED: real HTTP, native navigation and actor isolation on disposable PG18.
// Runs last in the current REC browser lane; retains immutable fixture releases.
const { registerFixture } = require('./browser_auth_fixture.cjs');
const {chromium}=require('playwright');
const {execFileSync}=require('node:child_process');
const assert=require('node:assert/strict');

const db=process.env.APP_URL || '';
const base=process.env.TOR_REC_BASE || '';
const database=new URL(db);
assert.equal(process.env.GITHUB_ACTIONS,'true');
assert.equal(database.protocol,'postgresql:');
assert.equal(database.hostname,'127.0.0.1');
assert.equal(database.port,'5432');
assert.equal(database.pathname,'/tor_ci');
assert.match(base,/^http:\/\/127\.0\.0\.1:\d+$/);

function sql(statement) {
  return execFileSync('psql',['-X','-A','-t','-q','-v','ON_ERROR_STOP=1',
    '--dbname',db,'--command',statement],{encoding:'utf8'}).trim();
}

function number(value) {
  const id=Number(value);
  assert.ok(Number.isSafeInteger(id) && id>0,'invalid fixture identity');
  return id;
}

async function register(page,email) {
  await registerFixture(page, base, email, 'HomeFeedBrowserSafe2026Password');
  return number(sql(`SELECT id FROM users WHERE email_normalized='${email}'`));
}

async function feed(page,path) {
  const response=await page.goto(base+path);
  assert.equal(response.status(),200,path);
  assert.match(response.headers()['cache-control']||'',/no-store/);
  assert.match(await page.locator('meta[name=robots]').getAttribute('content'),/noindex/);
  assert.equal(await page.locator('#home-feed-title').count(),1);
  assert.equal(await page.locator('[data-rec-panel]').count(),0);
  assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),'feed overflow');
}

const rows=page=>page.locator('[data-home-feed-book]').evaluateAll(nodes=>
  nodes.map(node=>Number(node.dataset.homeFeedBook)));
const chapterLinks=page=>page.locator('[data-release-feed] a[href^="/reader/"]').evaluateAll(nodes=>
  nodes.map(node=>Number(node.getAttribute('href').split('/').pop())));
const fixtureRow=(page,id)=>page.locator(`[data-home-feed-book="${id}"]`);

(async()=>{
  const browser=await chromium.launch({headless:true});
  const books=[];
  try {
    const run=Date.now().toString();
    const desktop=await browser.newContext({viewport:{width:1440,height:900}});
    const reader=await desktop.newPage();
    const user=await register(reader,'home-feed-a-'+run+'@tor-ci.example');
    const mobile=await browser.newContext({viewport:{width:390,height:844},isMobile:true,hasTouch:true});
    const other=await mobile.newPage();
    const otherUser=await register(other,'home-feed-b-'+run+'@tor-ci.example');
    for (const n of [1,2]) {
      books.push(number(sql(`INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
        VALUES('ci:home-feed:${run}:${n}','ru',btrim(left('Home feed ${n} '||repeat('Длинное название ',20),200)),
          'public','basic',${user}) RETURNING id`)));
    }
    const [reading,saved]=books;
    // Equal timestamps exercise the exact (time,book,chapter) tie-break.
    // 26 visible releases cross the 24-fact page boundary. Two additional
    // releases are ineligible: current chapter hold and future availability.
    sql(`BEGIN;
      INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
        SELECT b.id,n,btrim(left('Глава '||n||' '||repeat('длинное название ',20),200)),'public','free',0
        FROM books b CROSS JOIN LATERAL generate_series(1,CASE WHEN b.id=${reading} THEN 26 ELSE 2 END) n
        WHERE b.id IN(${books.join(',')});
      INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
        SELECT id,1,'Readable fixture text' FROM chapters WHERE book_id IN(${books.join(',')});
      INSERT INTO chapter_publications(chapter_id,version_id)
        SELECT c.id,v.id FROM chapters c JOIN chapter_versions v ON v.chapter_id=c.id
        WHERE c.book_id IN(${books.join(',')});
      INSERT INTO chapter_first_release_events(chapter_id,version_id,creator_user_id,created_at)
        SELECT c.id,p.version_id,${user},transaction_timestamp()
        FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
        WHERE c.book_id IN(${books.join(',')});
      UPDATE chapters SET admin_hold=true WHERE book_id=${reading} AND chapter_no=26;
      UPDATE chapters SET reader_released_at=now()+interval '1 day' WHERE book_id=${reading} AND chapter_no=25;
      INSERT INTO reader_library_items(user_id,book_id) VALUES(${user},${saved}),(${otherUser},${reading});
      INSERT INTO reader_book_positions(user_id,book_id,chapter_id,chapter_no,chapter_revision,version_id,block_index)
        SELECT ${user},c.book_id,c.id,c.chapter_no,0,p.version_id,1
        FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
        WHERE c.book_id=${reading} AND c.chapter_no=1;
      COMMIT;`);
    const expected=sql(`SELECT c.id FROM chapters c JOIN chapter_first_release_events e ON e.chapter_id=c.id
      WHERE c.book_id IN(${books.join(',')}) AND NOT c.admin_hold
        AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
      ORDER BY e.created_at DESC,c.book_id DESC,c.id DESC`).split('\n').map(number);
    assert.equal(expected.length,26);

    const guest=await browser.newContext({javaScriptEnabled:false,viewport:{width:390,height:844}});
    const plain=await guest.newPage();
    assert.equal((await plain.goto(base+'/')).status(),200);
    await plain.getByRole('link',{name:'Все обновления',exact:true}).click();
    await plain.waitForURL(base+'/?updates=all');
    assert.equal(await plain.locator('[aria-label="Фильтр обновлений"]').count(),0);
    assert.equal(await plain.locator('[data-home-feed-book] .home-update-state').count(),0);
    const first=await chapterLinks(plain);
    assert.equal(first.length,24);
    assert.deepEqual(new Set(first),new Set(expected.slice(0,24)));
    assert.deepEqual(await rows(plain),[saved,reading]);
    const times=plain.locator('[data-release-feed] time.home-update-time');
    assert.equal(await times.count(),24);
    const stamp=await times.first().getAttribute('datetime');
    assert.match(stamp,/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/);
    const absolute=await times.first().textContent();
    assert.match(absolute,/^\d{2}\.\d{2}\.\d{4} \d{2}:\d{2} UTC$/);
    assert.equal(await times.first().getAttribute('title'),absolute);
    const next=plain.getByRole('link',{name:'Ранее',exact:true});
    const expectedCursor=sql(`SELECT (extract(epoch FROM released_at)*1000000)::bigint::text
      ||'.'||book_id||'.'||chapter_id FROM home_release_facts WHERE chapter_id=${expected[23]}`);
    assert.equal(new URL(await next.getAttribute('href'),base).searchParams.get('before'),expectedCursor);
    await next.click();
    await plain.waitForURL(/updates=all&before=/);
    const second=await chapterLinks(plain);
    assert.ok(second.includes(expected[24]) && second.includes(expected[25]));
    assert.ok(second.every(id=>!first.includes(id)));
    await plain.getByRole('link',{name:'К последним обновлениям',exact:true}).click();
    await plain.waitForURL(base+'/?updates=all');
    assert.deepEqual(await chapterLinks(plain),first);
    await plain.locator(`a[href="/reader/${expected[0]}"]`).click();
    await plain.waitForURL(base+'/reader/'+expected[0]);
    await feed(plain,'/?updates=saved');
    assert.equal((await rows(plain)).length,0);
    assert.ok(await plain.locator('a[href="/login"]').count());
    await guest.close();

    // Reopen the same feed with a different locale and zone. Display remains
    // Russian; the ISO timestamp is UTC and identical to the no-JS response.
    const dated=await browser.newContext({locale:'en-US',timezoneId:'America/New_York'});
    const clockPage=await dated.newPage();
    await clockPage.clock.install({time:new Date(Date.parse(stamp)+20*60000+1000)});
    await feed(clockPage,'/?updates=all');
    const relative=clockPage.locator('[data-release-feed] time.home-update-time').first();
    await relative.scrollIntoViewIfNeeded();
    await clockPage.waitForFunction(()=>document.querySelector('[data-release-feed] time.home-update-time')
      ?.textContent==='20 минут назад');
    assert.equal(await relative.getAttribute('datetime'),stamp);
    assert.equal(await relative.getAttribute('title'),absolute);
    const timedRequests=[];
    clockPage.on('request',request=>timedRequests.push(request.url()));
    await clockPage.clock.fastForward(60000);
    assert.equal(await relative.textContent(),'21 минуту назад');
    assert.deepEqual(timedRequests,[],'relative time must not poll');
    // A future clock must show the exact fallback; use a time more than
    // one minute in the future so advancing the timer cannot cross it.
    await clockPage.clock.setSystemTime(new Date(Date.parse(stamp)-5*60000));
    await clockPage.clock.fastForward(60000);
    assert.equal(await relative.textContent(),absolute);
    await dated.close();

    await feed(reader,'/?updates=all');
    assert.equal(await fixtureRow(reader,saved).getAttribute('data-library-state'),'saved');
    assert.equal(await fixtureRow(reader,reading).getAttribute('data-library-state'),'reading');
    const filters=reader.getByRole('navigation',{name:'Фильтр обновлений',exact:true});
    await filters.getByRole('link',{name:'Мои книги',exact:true}).click();
    await reader.waitForURL(base+'/?updates=saved');
    assert.deepEqual(await rows(reader),[saved]);
    assert.match(await fixtureRow(reader,saved).locator('.home-update-state').textContent(),/В закладках/);
    await filters.getByRole('link',{name:'Читаю',exact:true}).click();
    await reader.waitForURL(base+'/?updates=reading');
    assert.deepEqual(await rows(reader),[reading]);
    assert.match(await fixtureRow(reader,reading).locator('.home-update-state').textContent(),/Читаю/);
    await feed(other,'/?updates=saved');
    assert.deepEqual(await rows(other),[reading]);
    assert.equal(await fixtureRow(other,reading).getAttribute('data-library-state'),'saved');
    await feed(other,'/?updates=reading');
    assert.equal((await rows(other)).length,0);

    // Check layout using actual browser preferences; no screenshot artifacts.
    for (const page of [reader,other]) {
      for (const style of ['showcase','library','minimal']) {
        for (const theme of ['light','dark']) {
          await page.context().addCookies([{name:'tor-ui-theme-v1',value:theme,url:base}]);
          await page.evaluate(({style,theme})=>localStorage.setItem('torAppearance.v1',
            JSON.stringify({style,theme,density:'normal',catalog:'grid'})),{style,theme});
          await feed(page,'/?updates=all');
          assert.equal(await page.locator('html').getAttribute('data-tor-style'),style);
          assert.equal(await page.locator('html').getAttribute('data-tor-theme'),theme);
          assert.ok(await fixtureRow(page,saved).locator('.home-update-title').isVisible());
        }
      }
    }

    // A personal filter isolates precisely the 26 fixture facts from the
    // older shared-lane fixtures. The common pager must not advertise a
    // third page when only two eligible facts remain.
    sql(`INSERT INTO reader_library_items(user_id,book_id) VALUES(${user},${reading})`);
    await feed(reader,'/?updates=saved');
    assert.deepEqual(new Set(await chapterLinks(reader)),new Set(expected.slice(0,24)));
    const personalNext=reader.getByRole('link',{name:'Ранее',exact:true});
    assert.equal(new URL(await personalNext.getAttribute('href'),base).searchParams.get('before'),expectedCursor);
    await personalNext.click();
    await reader.waitForURL(/updates=saved&before=/);
    assert.deepEqual(new Set(await chapterLinks(reader)),new Set(expected.slice(24)));
    assert.equal(await reader.getByRole('link',{name:'Ранее',exact:true}).count(),0);
    sql(`DELETE FROM reader_library_items WHERE user_id=${user} AND book_id=${reading}`);

    sql(`DELETE FROM reader_library_items WHERE user_id=${user} AND book_id=${saved}`);
    await feed(reader,'/?updates=saved');
    assert.equal((await rows(reader)).length,0);
    sql(`UPDATE books SET admin_hold=true WHERE id=${reading}`);
    await feed(reader,'/?updates=reading');
    assert.equal((await rows(reader)).length,0);
    await feed(other,'/?updates=saved');
    assert.equal((await rows(other)).length,0);

    // H-02/S001: a genuinely empty authorized homepage, without deleting or
    // holding shared books. This fixture account has no continue-reading row.
    assert.equal(sql(`SELECT count(*) FROM rec_book_preferences WHERE user_id=${otherUser}`),'0');
    sql(`INSERT INTO rec_preference_accounts(user_id) VALUES(${otherUser}) ON CONFLICT DO NOTHING;
      INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision)
        SELECT ${otherUser},id,true,1 FROM books WHERE visibility='public';`);
    const emptyState = await other.context().storageState();
    const emptyContext = await browser.newContext({storageState:emptyState,viewport:{width:1440,height:900}});
    try {
      const emptyPage=await emptyContext.newPage();
      assert.equal((await emptyPage.goto(base+'/')).status(),200);
      const tracks=emptyPage.locator('.home-padded-track');
      assert.equal(await tracks.count(),2,'two decorative empty shelves');
      assert.equal(await emptyPage.locator('.home-empty-book').count(),24);
      assert.equal(await tracks.locator('a,button,input,textarea,select,[tabindex],[data-flow-link],img').count(),0);
      assert.equal(await tracks.locator('a[href^="/books/"]').count(),0);
      assert.equal(await tracks.first().getAttribute('aria-hidden'),'true');
      for (const width of [390,1440]) {
        await emptyPage.setViewportSize({width,height:900});
        for (const style of ['showcase','library','minimal']) {
          for (const theme of ['light','dark']) {
            await emptyPage.evaluate(({style,theme})=>{
              document.documentElement.dataset.torStyle=style;
              document.documentElement.dataset.torTheme=theme;
            },{style,theme});
            assert.ok(await tracks.first().isVisible(),`empty ${style}/${theme}/${width}`);
            assert.ok(await emptyPage.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
            const cover=tracks.first().locator('.home-empty-cover').first();
            const styleEvidence=await cover.evaluate(node=>{
              const css=getComputedStyle(node);
              const rect=node.getBoundingClientRect();
              return {pointer:css.pointerEvents,animation:css.animationName,width:rect.width,height:rect.height};
            });
            assert.equal(styleEvidence.pointer,'none');
            assert.equal(styleEvidence.animation,'none');
            assert.ok(styleEvidence.width>0 && Math.abs(styleEvidence.height/styleEvidence.width-1.5)<0.02);
          }
        }
      }
      const noJs=await browser.newContext({storageState:emptyState,javaScriptEnabled:false,viewport:{width:390,height:844}});
      try {
        const plainEmpty=await noJs.newPage();
        assert.equal((await plainEmpty.goto(base+'/')).status(),200);
        assert.equal(await plainEmpty.locator('.home-padded-track').count(),2);
        await noJs.addCookies([{name:'tor-home-hidden-v1',value:'rising',url:base}]);
        assert.equal((await plainEmpty.goto(base+'/')).status(),200);
        assert.equal(await plainEmpty.locator('[data-tor-home-block="rising"]').isVisible(),false);
        assert.equal(await plainEmpty.locator('[data-tor-home-block="latest"] .home-padded-track').isVisible(),true);
      } finally { await noJs.close(); }

      // New, genuinely public books without chapters or ranking facts.
      // Keep other optional allocations out of this controlled newest-shelf test.
      await emptyContext.addCookies([{name:'tor-home-hidden-v1',
        value:'releases.day.discovery.genres.recommendations.continue.packages.completed.collections',url:base}]);
      const added=sql(`INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
        SELECT 'ci:home-empty:${run}:'||n,'ru','Home empty fill '||n,'public','basic',${user}
        FROM generate_series(1,12) n RETURNING id`).split('\n').map(number);
      assert.equal(added.length,12);
      books.push(...added);
      sql(`INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision)
        SELECT ${otherUser},id,true,1 FROM books WHERE id IN(${added.join(',')});`);
      const latest=emptyPage.locator('[data-tor-home-block="latest"] .home-shelf__track');
      const rising=emptyPage.locator('[data-tor-home-block="rising"] .home-shelf__track');
      for (const count of [1,3,12]) {
        sql(`DELETE FROM rec_book_preferences WHERE user_id=${otherUser}
          AND book_id IN(${added.slice(0,count).join(',')});`);
        assert.equal((await emptyPage.goto(base+'/')).status(),200);
        const actual=latest.locator('a.book-mini-card__link[href^="/books/"]');
        assert.equal(await actual.count(),count);
        assert.equal(await latest.locator('.home-empty-book').count(),12-count);
        assert.equal(await rising.locator('.home-empty-book').count(),12);
        assert.equal(await rising.locator('a[href^="/books/"]').count(),0);
        const order=await latest.evaluate(node=>Array.from(node.children,child=>
          child.classList.contains('home-empty-book')?'empty':'real'));
        assert.deepEqual(order,[...Array(count).fill('real'),...Array(12-count).fill('empty')]);
        assert.equal(await latest.locator('.home-empty-book a,.home-empty-book [data-flow-proof],.home-empty-book img,.home-empty-book [tabindex]').count(),0);
        if(count<12) {
          assert.equal(await latest.evaluate(node=>node.classList.contains('home-v10-loop')),false);
          for(const style of ['showcase','library','minimal']) {
            await emptyPage.evaluate(style=>document.documentElement.dataset.torStyle=style,style);
            const real=await actual.first().locator('.book-mini-card__cover').boundingBox();
            const blank=await latest.locator('.home-empty-cover').first().boundingBox();
            assert.ok(real&&blank&&Math.abs(real.width-blank.width)<=1
              &&Math.abs(real.height-blank.height)<=1,style+' cover geometry differs');
          }
        }
      }
      // Hide the same books again: empty slots return without reloading code or data.
      sql(`INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision)
        SELECT ${otherUser},id,true,1 FROM books WHERE id IN(${added.join(',')});`);
      assert.equal((await emptyPage.goto(base+'/')).status(),200);
      assert.equal(await latest.locator('.home-empty-book').count(),12);
      assert.equal(await latest.locator('a[href^="/books/"]').count(),0);
    } finally {
      await emptyContext.close();
      sql(`DELETE FROM rec_book_preferences WHERE user_id=${otherUser}`);
    }
    assert.equal((await other.goto(base+'/')).status(),200);
    assert.equal(await other.locator('[data-tor-home-block="latest"] .home-shelf__track').count(),1);
    assert.ok(await other.locator('main a[href^="/books/"]').count()>0);

    sql(`UPDATE sessions SET revoked_at=now() WHERE user_id=${otherUser} AND revoked_at IS NULL`);
    await feed(other,'/?updates=saved');
    assert.equal(await other.locator('[aria-label="Фильтр обновлений"]').count(),0);
    assert.equal((await rows(other)).length,0);

    console.log('HOME_FEED_BROWSER_PASS: guest/no-JS, grouped ties, cursor, links, two accounts, saved/reading, remove/hold/revoke, 12 layout/theme combinations, no-store');
  } finally {
    await browser.close();
    if(books.length) sql(`UPDATE books SET admin_hold=true WHERE id IN(${books.join(',')})`);
  }
})().catch(error=>{console.error(error);process.exitCode=1;});
