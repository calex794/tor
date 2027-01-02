'use strict';
const { noIndexResponse: privateResponse } = require('./browser_private_response.cjs');
const { registerFixture } = require('./browser_auth_fixture.cjs');
const { captureManualReview } = require('./manual_visual_review.cjs');
const { assertShellGeometry, assertStableNavigationItems } = require('./shared_shell_geometry.cjs');
// Actual no-JS browser acceptance for REC/ATTN share controls and rollback.
// Strictly isolated loopback tor_ci, no private-data export or live deployment.
const {chromium} = require('playwright');
const {execFileSync} = require('node:child_process');
const assert = require('node:assert/strict');
const {createHash} = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const db = process.env.APP_URL || '';
const base = process.env.TOR_REC_BASE || 'http://127.0.0.1:3108';
const parsed = new URL(db);
assert.equal(parsed.protocol, 'postgresql:');
assert.equal(parsed.username, 'tor_app');
assert.equal(parsed.hostname, '127.0.0.1');
assert.equal(parsed.port, '5432');
assert.equal(parsed.pathname, '/tor_ci');
assert.match(base, /^http:\/\/127\.0\.0\.1:\d+$/);
const PAGE = '/odmen/recommendations';
const MODERATION_ROUTES = [
  '/moderation/books/registrations','/moderation/covers',
  '/moderation/books/deletions','/moderation/books/control',
  '/moderation/books/reviews','/moderation/books/alerts',
  '/moderation/layers/covers','/moderation/teams/media',
];

async function assertModerationDestinations(links, route) {
  const destinations=await links.evaluateAll(nodes=>nodes.map(a=>a.getAttribute('href')));
  assert.deepEqual(destinations.sort(), [...MODERATION_ROUTES].sort(),
    route+': every moderation destination must occur exactly once, with no admin links');
}

function sql(query) {
  return execFileSync('psql',
    ['-XAtq', '-v', 'ON_ERROR_STOP=1', '--dbname', db, '-c', query],
    {encoding: 'utf8', env: {...process.env, PGOPTIONS: '-c statement_timeout=5000 -c lock_timeout=2000'}}).trim();
}
function snapshot() {
  const parts = sql("SELECT revision||'|'||author_pct||'|'||teammate_pct||'|'||" +
    "other_authors_pct||'|'||no_team_author_pct||'|'||no_team_other_authors_pct||'|'||editorial_limit" +
    " FROM rec_shelf_share_policy WHERE singleton").split('|').map(Number);
  assert.equal(parts.length, 7);
  assert.ok(parts.every(Number.isSafeInteger));
  return {revision: parts[0], shares: parts.slice(1,6), editorialLimit:parts[6]};
}
async function submit(page, button) {
  const [response] = await Promise.all([
    page.waitForResponse(r => r.url() === base + PAGE && r.request().method() === 'POST'),
    button.click()
  ]);
  await privateResponse(response, 303);
  await page.waitForURL(url => url.pathname === PAGE);
  await page.waitForLoadState('load');
}
(async () => {
  const stamp = Date.now();
  const email = 'rec-share-browser-' + stamp + '@example.invalid';
  let browser, actor;
  try {
    assert.equal(sql('SELECT count(*) FROM _sqlx_migrations WHERE version=202612079483 AND success'), '1');
    browser = await chromium.launch({headless: true});
    const guest = await browser.newContext({javaScriptEnabled: false, viewport: {width: 390, height: 900}});
    const guestPage = await guest.newPage();
    await privateResponse(await guestPage.goto(base + PAGE), 401);
    assert.equal((await guestPage.goto(base + '/odmen')).status(), 404);
    assert.equal(await guestPage.locator('.admin-shell__nav').count(), 0);
    assert.equal(await guestPage.getByTestId('admin-release-version').count(), 0);
    assert.equal(await guestPage.getByTestId('admin-build-time').count(), 0);
    assert.equal(await guestPage.getByTestId('admin-build-age').count(), 0);

    const ctx = await browser.newContext({javaScriptEnabled: false, viewport: {width: 390, height: 900}});
    const page = await ctx.newPage();
    await registerFixture(page, base, email, 'RecommendationShareBrowser2026');
    actor = Number(sql("SELECT id FROM users WHERE email_normalized='" + email + "'"));
    assert.ok(Number.isSafeInteger(actor) && actor > 0);
    await privateResponse(await page.goto(base + PAGE), 403);
    assert.equal((await page.goto(base + '/odmen')).status(), 404);
    assert.equal(await page.locator('.admin-shell__nav').count(), 0);
    assert.equal(await page.getByTestId('admin-release-version').count(), 0);
    assert.equal(await page.getByTestId('admin-build-time').count(), 0);
    assert.equal(await page.getByTestId('admin-build-age').count(), 0);
    assert.equal((await page.goto(base + '/me')).status(),200);
    assert.equal(await page.locator('#tor-account-menu a[href="/odmen"]').count(),0);
    sql("INSERT INTO account_roles(user_id,role) VALUES(" + actor + ",'administrator')");
    assert.equal((await page.goto(base + '/me')).status(),200);
    assert.equal(await page.locator('.account-sidebar a[href^="/odmen"]').count(),0);
    assert.equal(await page.locator('#tor-account-menu a[href="/odmen"]').count(),1);
    // Reuse the authorized session; GET-only, no session revocation or mail reads.
    for (const [route, current, name] of [
      ['/odmen', '/odmen', 'landing'],
      ['/odmen/security/sessions', '/odmen/users', 'sessions'],
      ['/odmen/finance/refunds', '/odmen/finance/refunds', 'refunds'],
      ['/odmen/users', '/odmen/users', 'users'],
      [PAGE, PAGE, 'recommendations'],
    ]) {
      await privateResponse(await page.goto(base + route));
      const nav = page.locator('.admin-shell__nav');
      assert.equal(await nav.count(), 1);
      assert.equal(await nav.locator('[aria-current]').count(), 1);
      assert.equal(await nav.locator('[aria-current]').getAttribute('href'), current);
      const tabs = page.locator('.admin-shell__tabs');
      if (name === 'landing') {
        assert.equal(await tabs.count(), 0);
      } else {
        assert.equal(await tabs.count(), 1);
        assert.equal(await tabs.locator('[aria-current="page"]').count(), 1);
        assert.equal(await tabs.locator('[aria-current="page"]').getAttribute('href'), name === 'sessions' ? '/odmen/users' : route);
      }
      if (name === 'landing') {
        assert.equal(await nav.getByRole('link', {name:'Обзор', exact:true, includeHidden:true}).count(), 1);
        assert.equal(await nav.locator('.admin-shell__brand').count(), 0);
        const heading = page.locator('.admin-dashboard-heading');
        assert.equal(await heading.textContent(), 'Обзор');
        const headingBox = await heading.boundingBox();
        assert.ok(headingBox && headingBox.width <= 1 && headingBox.height <= 1);
        assert.equal(await page.getByText('Обзор платформы и рабочие очереди.', {exact:true}).count(), 0);
        assert.equal(await page.locator('.admin-dashboard-build-meta > [data-testid="admin-build-time"]').count(), 1);
        assert.equal(await page.locator('.admin-dashboard-build-meta > [data-testid="admin-build-age"]').count(), 1);
        const version = page.getByTestId('admin-release-version');
        assert.equal(await version.count(), 1);
        assert.ok(await version.isVisible());
        assert.match(await version.innerText(), /^Версия проекта: \d+\.\d+\.\d+/);
        const expectedSha = process.env.TOR_TEST_BUILD_SHA;
        const sha = version.locator('[data-build-sha]');
        if (expectedSha) {
          assert.match(expectedSha, /^[0-9a-f]{40}$/);
          assert.equal(await sha.getAttribute('data-build-sha'), expectedSha);
          assert.equal(await sha.innerText(), expectedSha.slice(0, 8));
        } else if (await sha.count()) {
          const fullSha = await sha.getAttribute('data-build-sha');
          assert.match(fullSha, /^[0-9a-f]{40}$/);
          assert.equal(await sha.innerText(), fullSha.slice(0, 8));
        } else {
          assert.match(await version.innerText(), /сборка не определена/);
        }
        const buildTime = page.getByTestId('admin-build-time');
        assert.equal(await buildTime.count(), 1);
        assert.ok(await buildTime.isVisible());
        const stamp = buildTime.locator('time');
        const expectedTime = process.env.TOR_TEST_BUILD_STARTED_AT;
        if (expectedTime) {
          assert.equal(await stamp.getAttribute('datetime'), expectedTime);
          assert.equal(await buildTime.innerText(), 'Собрано: 01.01.2027 в 00:59 МСК');
        } else if (await stamp.count()) {
          assert.match(await stamp.getAttribute('datetime'), /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:00Z$/);
          assert.match(await buildTime.innerText(), /^Собрано: \d{2}\.\d{2}\.\d{4} в \d{2}:\d{2} МСК$/);
        } else {
          assert.equal(await buildTime.innerText(), 'Время сборки не определено');
        }
        const age = page.getByTestId('admin-build-age');
        assert.equal(await age.count(), 1);
        assert.ok(await age.isVisible());
        if (await stamp.count()) {
          const seconds = await age.getAttribute('data-build-age-seconds');
          assert.match(seconds, /^-?\d+$/);
          assert.match(await age.innerText(), Number(seconds) < 0 ?
            /^Дата сборки в будущем$/ : /^С момента сборки: (только что|\d+)/);
          // The same authorized dashboard also progresses with JavaScript enabled.
          const live = await browser.newContext({
            storageState: await ctx.storageState(), viewport: {width: 390, height: 900}
          });
          try {
            const livePage = await live.newPage();
            await livePage.clock.install();
            const headers = await privateResponse(await livePage.goto(base + '/odmen'));
            const script = fs.readFileSync(path.join(__dirname, '../crates/web/assets/admin-build-age.js'), 'utf8');
            const hash = createHash('sha256').update(script).digest('base64');
            const directive = headers['content-security-policy'].split(';')
              .map(value => value.trim()).find(value => value.startsWith('script-src '));
            assert.equal(directive, "script-src 'sha256-" + hash + "'");
            assert.equal(await livePage.locator('script:not([src])').allTextContents()
              .then(values => values.filter(value => value === script).length), 1);
            const liveAge = livePage.getByTestId('admin-build-age');
            const initial = Number(await liveAge.getAttribute('data-build-age-seconds'));
            assert.ok(Number.isSafeInteger(initial));
            const before = await liveAge.innerText();
            const step = initial < 0 ? -initial + 61 :
              initial < 86400 ? 61 : initial < 604800 ? 3601 : 86401;
            await livePage.clock.fastForward(step * 1000);
            await livePage.clock.runFor(60000);
            const after = await liveAge.innerText();
            assert.notEqual(after, before, 'build age must progress without reloading');
            assert.match(after, /^С момента сборки: /);
          } finally {
            await live.close();
          }
        } else {
          assert.equal(await age.getAttribute('data-build-age-seconds'), null);
          assert.equal(await age.innerText(), 'Возраст сборки неизвестен');
        }
        const attention = page.getByTestId('admin-attention-covers');
        const count = attention.locator('[data-attention-known]');
        const pending = sql("SELECT count(*) FROM book_cover_review_requests WHERE state='pending'");
        assert.equal(await count.getAttribute('data-attention-known'), 'true');
        assert.equal(await count.innerText(), pending, 'landing must show the real pending count');
        for (const [testId, expected] of [
          ['admin-attention-registrations', sql("SELECT count(*) FROM books WHERE registration_requires_review AND visibility_status='pending_moderation' AND registration_approval_decision_id IS NULL AND NOT is_deleted")],
          ['admin-attention-deletions', sql("SELECT count(*) FROM book_ordinary_deletion_requests r JOIN books b ON b.id=r.book_id WHERE b.lifecycle_status='pending_deletion' AND b.lifecycle_revision=r.request_revision AND NOT b.is_deleted AND NOT EXISTS (SELECT 1 FROM book_ordinary_deletion_decisions d WHERE d.book_id=r.book_id AND d.request_revision=r.request_revision)")],
        ]) {
          const value = page.getByTestId(testId).locator('[data-attention-known]');
          assert.equal(await value.getAttribute('data-attention-known'), 'true');
          assert.equal(await value.innerText(), expected, testId + ': exact private queue count');
        }
        for (const [label, href] of [
          ['Открыть очередь обложек','/moderation/covers'],
          ['Рассмотреть заявки','/moderation/books/registrations'],
          ['Проверить заявки на удаление','/moderation/books/deletions'],
          ['Перейти к обращениям','/odmen/support'],
        ]) {
          assert.equal(await page.getByRole('link',{name:label,exact:true}).getAttribute('href'),href);
        }
        assert.equal(await nav.getByRole('link',{name:'Система',exact:true,includeHidden:true}).count(),1);
        assert.equal(await page.getByText('Рабочие направления',{exact:true}).count(),0);
        assert.equal(await page.locator('.admin-dashboard-shortcuts a').count(),3);
      }
      for (const width of (name === 'landing' ? [320, 390, 768, 800, 801, 1024, 1440] : [320, 390, 768, 1440])) {
        await page.setViewportSize({width, height: 900});
        for (const scheme of ['light', 'dark']) {
          await page.emulateMedia({colorScheme: scheme});
          // Each initial-layout observation starts on a newly loaded GET page.
          // Previous keyboard disclosure tests leave focus on sticky summaries;
          // reusing that document after a resize confounds initial geometry
          // with Chromium's legitimate restoration of focus/scroll position.
          // The authorized session and PostgreSQL fixture are unchanged.
          await privateResponse(await page.goto(base + route));
          assert.ok(await page.evaluate(() => Math.abs(window.scrollY) <= 1),
            name + '/' + width + '/' + scheme + ': initial document not at top');
          await assertShellGeometry(page, name + '/' + width + '/' + scheme, '.admin-shell__layout');
          await require('./ui_shell_audit.cjs').measureRegisteredScreen(page, 'GET ' + new URL(page.url()).pathname);
          const toggle = page.locator('#admin-workspace-nav-toggle');
          const compact = width <= 800;
          if (compact) {
            const label = page.locator('label[for="admin-workspace-nav-toggle"]');
            assert.ok(await nav.isHidden(), 'mobile admin menu must start collapsed');
            const title = await nav.locator('[aria-current]').textContent();
            assert.equal((await label.locator('.workspace-nav-toggle__current').textContent()).trim(), title.trim());
            assert.ok((await label.boundingBox()).height >= 43.9);
            await toggle.focus();
            await page.keyboard.press('Space');
            assert.ok(await nav.isVisible(), 'keyboard cannot open admin navigation');
          } else {
            assert.ok(await nav.isVisible(), 'desktop/landing navigation hidden');
          }
          assert.equal(await nav.locator('details').count(),0);
          const sections = nav.locator('a.admin-shell__section-link');
          assert.deepEqual((await sections.locator('span:not(.admin-shell__nav-count)').allTextContents()).map(value=>value.trim()), [
            'Обзор', 'Модерация', 'Жалобы и апелляции', 'Пользователи',
            'Финансы', 'Продвижение', 'Аналитика', 'Система',
          ]);
          for (let i=0; i<await sections.count(); i++) {
            assert.ok(await sections.nth(i).isVisible(), name + ': section is not visible');
          }
          if (name !== 'landing') {
            assert.equal(await tabs.locator('[aria-current="page"]').getAttribute('href'),route);
            assert.ok(await tabs.evaluate(node=>node.getBoundingClientRect().right<=innerWidth+1),
              name+': tabs overflow their workspace');
            assert.ok(await tabs.evaluate(node=>[...node.querySelectorAll('a')].every(a=>a.getBoundingClientRect().height>=43.9)),
              name+': undersized tab');
          }
          const metrics = await nav.evaluate(node => {
            const box = node.getBoundingClientRect();
            const links = [...node.querySelectorAll('a')].map(a => a.getBoundingClientRect());
            const active = node.querySelector('[aria-current]').getBoundingClientRect();
            return {
              viewport: innerWidth, doc: document.documentElement.scrollWidth,
              navWidth: box.width, navOverflow: node.scrollWidth - node.clientWidth,
              allLinksInNav: links.every(r => r.left >= box.left - 1 && r.right <= box.right + 1),
              activeInNav: active.left >= box.left - 1 && active.right <= box.right + 1,
              linkHeights: links.map(r => r.height),
              contentLeft: document.querySelector('.admin-shell__content').getBoundingClientRect().left,
              navRight: box.right,
            };
          });
          assert.ok(metrics.doc <= metrics.viewport + 1, name + ': overflow ' + JSON.stringify(metrics));
          assert.ok(metrics.navWidth <= metrics.viewport + 1);
          assert.ok(metrics.linkHeights.every(h => h >= 43.9), name + ': undersized navigation link');
          assert.ok(metrics.navOverflow <= 1 && metrics.allLinksInNav && metrics.activeInNav,
            name + '/' + width + ': hidden navigation destination ' + JSON.stringify(metrics));
          if (!compact) {
            assert.ok(metrics.navWidth <= 288.1 && metrics.contentLeft >= metrics.navRight + 8,
              name + ': desktop sidebar overlaps the work area ' + JSON.stringify(metrics));
          }
          if (name === 'landing') await assertStableNavigationItems(page,'.admin-shell__nav','a',name+'/'+width+'/'+scheme);
          assert.ok(await nav.locator('[aria-current]').isVisible(), name + ': active destination must stay visible');
          if (compact) {
            await toggle.focus();
            await page.keyboard.press('Space');
            assert.ok(await nav.isHidden(), 'keyboard cannot close admin navigation');
            await page.evaluate(() => window.scrollTo(0,0));
          }
        }
      }
    }
    // Reproduce the original two complaint routes using real authorized SSR navigation.
    for (const width of [1024,1440]) {
      await page.setViewportSize({width,height:900});
      const reports='/odmen/free-comment-reports', appeals='/odmen/free-comment-appeals';
      await privateResponse(await page.goto(base+reports));
      const group=page.locator('.admin-shell__tabs');
      const geometry=()=>group.evaluate(node=>{
        const box=node.getBoundingClientRect();
        return [...node.querySelectorAll('a')].map(a=>{
          const r=a.getBoundingClientRect();
          return [r.x-box.x+node.scrollLeft,r.y-box.top,r.width,r.height];
        });
      });
      const before=await geometry();
      await group.locator('a[href="'+appeals+'"]').click();
      await page.waitForURL(base+appeals);
      assert.equal(await group.locator('[aria-current="page"]').getAttribute('href'),appeals);
      assert.equal(await page.locator('.admin-shell__nav [aria-current]').getAttribute('href'),'/odmen/book-reports');
      const after=await geometry();
      assert.equal(after.length,before.length);
      assert.ok(after.every((r,i)=>r.every((v,k)=>Math.abs(v-before[i][k])<=1)), 
        'complaint/appeal switch moved navigation items '+width);
    }
    // Real authenticated moderator GETs, preserving existing REC save/rollback isolation.
    sql("INSERT INTO account_roles(user_id,role) VALUES(" + actor + ",'moderator')");
    for (const [route,name] of [
      ['/moderation/books/registrations','registrations'],
      ['/moderation/covers','covers'],
      ['/moderation/books/deletions','deletions'],
      ['/moderation/books/control','control'],
    ]) {
      const target = route + (name === 'control' ? '' : '?q=missing-review-' + stamp + '&level=basic&wait=lt24');
      await privateResponse(await page.goto(base + target));
      const nav = page.locator('.moderation-queues');
      const adminNav = page.locator('.admin-shell__nav');
      assert.equal(await adminNav.count(),1);
      assert.equal(await adminNav.locator('[aria-current]').getAttribute('href'),MODERATION_ROUTES[0]);
      const adminTabs = page.locator('.admin-shell__tabs');
      assert.equal(await adminTabs.locator('[aria-current="page"]').getAttribute('href'),route);
      await assertModerationDestinations(adminTabs.locator('a[href]'),route);
      assert.equal(await nav.locator('[aria-current="page"]').getAttribute('href'), route);
      assert.equal(await nav.isVisible(),false,'legacy moderation menu must not duplicate admin navigation');
      assert.equal(await page.locator('.mod-tools').isVisible(),false);
      for (const width of [390,1440]) {
        await page.setViewportSize({width,height:900});
        for (const scheme of ['light','dark']) {
          await page.emulateMedia({colorScheme:scheme});
          const geometry = await page.locator('.moderation-workspace').evaluate(node => ({
            viewport:innerWidth, doc:document.documentElement.scrollWidth,
            links:[...node.querySelectorAll('.moderation-queues a')].map(a=>a.getBoundingClientRect().height),
            controls:[...node.querySelectorAll('.admin-report-filters select,.admin-report-filters input:not([type=hidden]),.admin-report-filters button')].map(a=>a.getBoundingClientRect().height),
          }));
          assert.ok(geometry.doc<=geometry.viewport+1 &&
            geometry.links.length===4 && geometry.links.every(h=>h===0) && geometry.controls.every(h=>h>=43.9),
            name+'/'+width+'/'+scheme+': '+JSON.stringify(geometry));
          if(name !== 'control') {
            for (const queueRoute of MODERATION_ROUTES.slice(0,3)) {
              const legacy = await nav.locator('a[href="'+queueRoute+'"]').textContent();
              const expected = legacy.match(/\((\d+)\)$/);
              assert.ok(expected,queueRoute+': missing known queue count');
              const badge = adminTabs.locator('a[href="'+queueRoute+'"] [data-queue-count]');
              if (Number(expected[1])>0) {
                assert.equal(await badge.count(),1);
                assert.equal(await badge.getAttribute('data-queue-count'),expected[1]);
              } else {
                assert.equal(await badge.count(),0,'zero badge must be hidden');
              }
            }
            assert.equal(await page.locator('.admin-report-filters select[name="level"]').inputValue(),'basic');
            assert.equal(await page.locator('.admin-report-filters select[name="wait"]').inputValue(),'lt24');
            assert.ok(await page.locator('.admin-report-empty').isVisible());
          } else {
            assert.equal(await page.locator('form[action$="/visibility"]:not(.admin-record form)').count(),0);
          }
        }
      }
    }
    // Read-only specialized views: same authenticated role and real data.
    for (const [route,name] of [
      ['/moderation/books/reviews?kind=cover&outcome=rejected','reviews'],
      ['/moderation/books/alerts','alerts'],
      ['/moderation/layers/covers','package-covers'],
      ['/moderation/teams/media','team-media'],
    ]) {
      const response = await page.goto(base+route);
      assert.equal(response.status(),200);
      assert.equal((await response.allHeaders())['cache-control'],'no-store');
      const workspace = page.locator('.moderation-workspace');
      assert.equal(await workspace.count(),1);
      assert.equal(await page.locator('.admin-shell__nav [aria-current]').getAttribute('href'),MODERATION_ROUTES[0]);
      const adminTabs = page.locator('.admin-shell__tabs');
      assert.equal(await adminTabs.locator('[aria-current="page"]').getAttribute('href'),route.split('?')[0]);
      await assertModerationDestinations(adminTabs.locator('a[href]'),route);
      const current = workspace.locator(':is(.moderation-queues,.mod-tools) a[aria-current="page"]');
      assert.equal(await current.count(),1);
      assert.equal(await current.getAttribute('href'),route.split('?')[0]);
      await assertModerationDestinations(workspace.locator(':is(.moderation-queues,.mod-tools) a[href]'),route);
      if(name === 'reviews') {
        assert.equal(await workspace.locator('select[name="kind"]').inputValue(),'cover');
        assert.equal(await workspace.locator('select[name="outcome"]').inputValue(),'rejected');
      }
      for(const width of [390,1440]) {
        await page.setViewportSize({width,height:900});
        for(const scheme of ['light','dark']) {
          await page.emulateMedia({colorScheme:scheme});
          assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),name+' overflow');
          assert.ok(await workspace.locator('.moderation-queues').isHidden(),'legacy queue menu must be hidden only for admins');
          assert.ok(await workspace.locator('.mod-tools').isHidden(),'additional local menu must not duplicate admin navigation');
        }
      }
    }
    sql("DELETE FROM account_roles WHERE user_id="+actor+" AND role='moderator'");
    await page.emulateMedia({colorScheme: 'light'});
    await page.setViewportSize({width: 390, height: 900});
    await privateResponse(await page.goto(base + PAGE));
    const initial = snapshot();
    const first = page.locator('[data-testid="rec-share-policy"]');
    assert.equal(Number(await first.getAttribute('data-revision')), initial.revision);
    assert.equal(await page.locator('[data-testid="rec-policy-history"]').count(), 1);
    assert.equal(await page.locator('[data-flow-proof]').count(), 0);

    for (const width of [390, 1440]) {
      await page.setViewportSize({width, height: 900});
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false);
      await captureManualReview(page, process.env.TOR_REC_SHOTS || '/tmp/rec-shares-admin-shots', `rec-share-admin-${width}.png`, {fullPage:true,animations:'disabled'});
    }
    const enhanced = await browser.newContext({storageState:await ctx.storageState(),viewport:{width:390,height:900}});
    try {
      const editable = await enhanced.newPage();
      await privateResponse(await editable.goto(base+PAGE));
      const group = editable.locator('[data-share-group="with-team"]');
      const field = group.locator('input[name="author_pct"]');
      const saved = Number(await field.inputValue());
      await field.fill(String(saved===100?99:saved+1));
      await group.locator('[data-share-warning]').getByText(/Сумма должна равняться/).waitFor();
      assert.equal(await group.getAttribute('data-share-invalid'),'true');
      assert.notEqual(await group.locator('[data-share-sum]').innerText(),'100%');
      await field.fill(String(saved));
      assert.equal(await group.locator('[data-share-sum]').innerText(),'100%');
      assert.equal(await group.getAttribute('data-share-invalid'),'false');
      assert.deepEqual(snapshot(),initial,'local arithmetic must not persist changes');
    } finally {await enhanced.close();}

    const alt = initial.shares.join(',') === '0,70,30,100,0' ?
      [50, 40, 10, 70, 30] : [0, 70, 30, 100, 0];
    const names = ['author_pct', 'teammate_pct', 'other_authors_pct',
      'no_team_author_pct', 'no_team_other_authors_pct'];
    const form = page.locator('[data-testid="rec-shares-form"]');
    assert.equal(await form.locator('[data-share-sum]').count(),2);
    for (const value of await form.locator('[data-share-sum]').allTextContents()) assert.equal(value,'100%');
    const invalid = form.locator('input[name="author_pct"]');
    const original = Number(await invalid.inputValue());
    await invalid.fill(String(original===100?99:original+1));
    const [rejected] = await Promise.all([
      page.waitForResponse(r=>r.url()===base+PAGE&&r.request().method()==='POST'),
      form.getByRole('button',{name:'Сохранить доли'}).click(),
    ]);
    await privateResponse(rejected,422);
    await page.getByTestId('rec-share-invalid').waitFor();
    assert.deepEqual(snapshot(),initial,'invalid total cannot persist');
    await privateResponse(await page.goto(base+PAGE));
    for (let i = 0; i < names.length; i++) {
      await form.locator('input[name="' + names[i] + '"]').fill(String(alt[i]));
    }
    const cap = form.locator('input[name="editorial_limit"]');
    assert.equal(Number(await cap.inputValue()),initial.editorialLimit);
    const nextCap=initial.editorialLimit===0?4:0;
    await cap.fill(String(nextCap));
    await submit(page, form.getByRole('button', {name: 'Сохранить доли'}));
    const changed = snapshot();
    assert.equal(changed.editorialLimit,nextCap);
    assert.equal(changed.revision, initial.revision + 1);
    assert.deepEqual(changed.shares, alt);
    assert.equal(await page.locator('[data-flow-proof]').count(), 0);
    assert.equal(Number(await page.locator('[data-testid="rec-share-policy"]').getAttribute('data-revision')), changed.revision);

    await form.getByText('Восстановить исходные доли',{exact:true}).click();
    await submit(page,form.getByRole('button',{name:'Восстановить 50/40/10 и 70/30'}));
    assert.deepEqual(snapshot().shares,[50,40,10,70,30]);
    assert.equal(snapshot().editorialLimit,1);
    const rollback = page.getByRole('button', {name: 'Вернуть ревизию ' + initial.revision, exact: true});
    assert.equal(await rollback.count(), 1);
    await submit(page, rollback);
    const restored = snapshot();
    assert.equal(restored.revision, initial.revision + 3);
    assert.deepEqual(restored.shares, initial.shares);
    assert.equal(restored.editorialLimit,initial.editorialLimit);
    assert.equal(sql('SELECT count(*) FROM rec_shelf_share_policy_audit WHERE revision IN (' +
      (initial.revision + 1) + ',' + (initial.revision + 2) + ',' + (initial.revision + 3) + ')'), '3');

    // A real moderator keeps moderation rights but must lose the admin shell
    // and all administrative links after only the administrator grant is revoked.
    sql("INSERT INTO account_roles(user_id,role) VALUES(" + actor + ",'moderator')");
    sql("DELETE FROM account_roles WHERE user_id=" + actor + " AND role='administrator'");
    assert.equal((await page.goto(base + '/me')).status(),200);
    assert.equal(await page.locator('#tor-account-menu a[href="/odmen"]').count(),0);
    assert.equal(await page.locator('.account-sidebar a[href^="/odmen"]').count(),0);
    for (const route of MODERATION_ROUTES) {
      assert.equal((await page.goto(base+route)).status(),200,route+': remaining moderator role must retain access');
      assert.equal(await page.locator('.moderation-workspace').count(),1);
      assert.equal(await page.locator('.admin-shell__nav').count(),0,route+': admin-only navigation must disappear');
      assert.equal(await page.locator('.admin-shell__tabs').count(),0,route+': admin-only tabs must disappear');
      assert.ok(await page.locator('.moderation-queues').isVisible(),route+': moderator queue navigation must remain available');
      const queueLinks=page.locator('.moderation-workspace :is(.moderation-queues,.mod-tools) a[href]');
      await assertModerationDestinations(queueLinks,route);
      const active=page.locator('.moderation-workspace :is(.moderation-queues,.mod-tools) a[aria-current]');
      assert.equal(await active.count(),1,route+': one active moderation destination');
      assert.equal(await active.getAttribute('href'),route);
    }
    assert.equal((await page.goto(base+'/odmen')).status(),404);
    sql("DELETE FROM account_roles WHERE user_id=" + actor);
    await privateResponse(await page.goto(base + PAGE), 403);
    const moderationDenied = await page.goto(base + '/moderation/books/registrations');
    assert.equal(moderationDenied.status(), 403);
    assert.equal(await page.locator('.moderation-workspace').count(),0);
    for(const route of ['/moderation/books/reviews','/moderation/books/alerts',
      '/moderation/layers/covers','/moderation/teams/media']) {
      assert.equal((await page.goto(base+route)).status(),403);
      assert.equal(await page.locator('.moderation-workspace').count(),0);
    }
    // Refund denial uses the common status-only private response (no HTML or robots tag).
    // Keep the authorized refund-page noindex check above and verify denial separately.
    const refundDenied = await page.goto(base + '/odmen/finance/refunds');
    assert.equal(refundDenied.status(), 403);
    assert.equal((await refundDenied.allHeaders())['cache-control'], 'no-store');
    assert.equal(await refundDenied.text(), '');
    assert.equal(await page.locator('.admin-shell__nav').count(), 0);
    assert.equal((await page.goto(base + '/odmen')).status(), 404);
    assert.equal(await page.locator('.admin-shell__nav').count(), 0);
    console.log('REC_SHARES_ADMIN_BROWSER_PASS guest/reader denied; no-JS 390/1440; CAS save; audit rollback; ACL revoked; no FLOW proofs');
  } finally {
    if (browser) await browser.close();
    if (actor) {
      sql("DELETE FROM account_roles WHERE user_id=" + actor);
      sql("DELETE FROM sessions WHERE user_id=" + actor);
      sql("DELETE FROM users WHERE id=" + actor);
    }
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
