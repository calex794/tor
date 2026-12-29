const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// E-08/S057: three real accounts, private mail, polling and blocking.
const { randomBytes } = require('node:crypto');
const { setFixtureDisplayName } = require('./browser_profile_fixture.cjs');
const assert = require('node:assert/strict');
const path = require('node:path');
const { performance } = require('node:perf_hooks');
const { openAccountNavigation } = require('./workspace_navigation.cjs');
const { reviewPrivateMatrix } = require('./ui_private_matrix.cjs');

async function assertMessageLayout(page, width, own, route) {
  const thread = page.locator('#mail-messages,#group-messages');
  const message = thread.locator('[data-message-id]').first();
  assert.ok(await message.isVisible());
  assert.equal(await message.evaluate(node => node.classList.contains('mail-message--outgoing')), own);
  assert.equal(await message.evaluate(node => node.classList.contains('mail-message--incoming')), !own);
  const geometry = await message.evaluate(node => {
    const box = node.getBoundingClientRect();
    const row = node.parentElement.getBoundingClientRect();
    const style = getComputedStyle(node.parentElement);
    return {
      left:box.left-row.left-node.parentElement.clientLeft-parseFloat(style.paddingLeft),
      right:row.left+node.parentElement.clientLeft+node.parentElement.clientWidth-box.right-parseFloat(style.paddingRight),
      viewport:innerWidth,doc:document.documentElement.scrollWidth,
    };
  });
  assert.ok(geometry.doc <= geometry.viewport + 1, 'thread overflows viewport');
  assert.ok(own ? geometry.right <= 2 : geometry.left <= 2, 'message direction is not aligned');
  if (route) {
    const sidebar = page.locator('.mail-workspace--thread > .mail-conversation-list');
    assert.equal(await sidebar.locator('[aria-current="page"]').getAttribute('href'), route);
    assert.equal(await sidebar.isVisible(), width > 800);
    assert.ok(await page.locator('.mail-thread-back').isVisible(), 'mobile return to list lost');
  }
}

async function openThreadActions(page) {
  const summary = page.locator('.mail-secondary-actions:not([open]) > summary');
  if (await summary.count()) await summary.click();
}

function reportMailPhase(viewport, phase, started) {
  const finished = performance.now();
  console.log(`CI_BROWSER_MAIL_PHASE_SECONDS scenario=tools/mail_browser_pg.cjs viewport=${viewport} phase=${phase} seconds=${((finished - started) / 1000).toFixed(3)}`);
  return finished;
}
const { execFileSync } = require('node:child_process');
// Fixture-only identity lookup for participant ACL checks; start uses real profile click.
function fixtureUser(email) {
  const db = process.env.TEST_DATABASE_URL || process.env.APP_URL || '';
  assert(db.endsWith('/tor_ci'), 'disposable mail fixture database required');
  const id = execFileSync('psql', ['-X', '-A', '-t', '-q', '-v', 'ON_ERROR_STOP=1',
    '-v', 'mail_email=' + email, '--dbname', db, '--file', '-'], {
    input: "SELECT id FROM users WHERE email_normalized=:'mail_email';", encoding: 'utf8',
  }).trim();
  assert(/^[1-9][0-9]*$/.test(id), 'one fixture account');
  return id;
}

function fixtureBook(visibility) {
  assert(['public', 'draft'].includes(visibility));
  const db = process.env.TEST_DATABASE_URL || process.env.APP_URL || '';
  assert(db.endsWith('/tor_ci'), 'disposable mail book fixture required');
  const nonce = require('node:crypto').randomUUID().replace(/-/g, '');
  const title = visibility === 'public' ? 'Browser book <safe>' : 'BROWSER-SECRET-TITLE';
  const statement = "INSERT INTO books(source_identity,target_language,title,visibility,access_level) VALUES('ci:e08:browser:"
    + nonce + "','ru','" + title + "','" + visibility + "','basic') RETURNING id";
  const id = execFileSync('psql', ['-X', '-A', '-t', '-q', '-v', 'ON_ERROR_STOP=1',
    '--dbname', db, '--command', statement], { encoding: 'utf8' }).trim();
  assert(/^[1-9][0-9]*$/.test(id), 'one book fixture ID');
  return id;
}
module.exports = async (browser, base, out) => {
  // Desktop and mobile own separate browser contexts, users, conversations,
  // notifications and book fixtures. Run both complete journeys concurrently.
  await Promise.all([['desktop', 1440], ['mobile', 390]].map(async ([name, width]) => {
    const clients = [];
    let checkpoint = performance.now();
    try {
      for (const suffix of ['a', 'b', 'c', 'd']) {
        const context = await browser.newContext({ viewport: { width, height: 900 } });
        const page = await context.newPage();
        await page.goto(base + '/register');
        await page.getByLabel('Электронная почта').fill(`mail.${name}.${suffix}@example.test`);
        await page.getByLabel('Пароль (8–128 символов)').fill(randomBytes(24).toString('hex'));
        await page.getByLabel('Повторите пароль', { exact: true }).fill(await page.getByLabel('Пароль (8–128 символов)', { exact: true }).inputValue());
        await page.getByRole('button', { name: 'Создать учётную запись' }).click();
        await page.waitForURL('**/me');
        await setFixtureDisplayName(page, 'Почта ' + name + ' ' + suffix);
        const navigation = await openAccountNavigation(page);
        await navigation.getByRole('link', { name: 'Личная почта', exact: true }).click();
        await page.waitForURL('**/mail');
        assert.equal(await page.getByLabel('Номер получателя').count(), 0);
        const id = fixtureUser(`mail.${name}.${suffix}@example.test`);
        clients.push({ context, page, id });
      }
      checkpoint = reportMailPhase(name, 'registration_4_accounts', checkpoint);
      const [a, b, c, d] = clients;
      // S038: creator financial statement is private even for accounts
      // with zero earnings, and external cash-out stays default OFF.
      await a.page.goto(base + '/me');
      const workspace = await openAccountNavigation(a.page);
      const group = workspace.locator('details').filter({ hasText:'Книги и авторство' });
      if (!(await group.evaluate(node => node.open))) await group.locator('summary').press('Enter');
      await workspace.getByRole('link', {name:'Финансы автора',exact:true}).press('Enter');
      await a.page.waitForURL(base + '/me/finance');
      const checkFinance = async tab => {
        const nav = a.page.getByRole('navigation', {name:'Разделы финансов'});
        assert.equal(await nav.locator('a[aria-current="page"]').getAttribute('href'),
          '/me/finance?tab=' + tab);
        assert.equal(await a.page.locator('.account-sidebar a[aria-current="page"][href="/me/finance"]').count(), 1);
        assert.equal(await a.page.locator('section[aria-label="Сводка баланса"] strong').count(), 3);
        assert.ok(await a.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
        assert.equal(await a.page.locator('input[name="intent_key"]').count(), 0);
      };
      await checkFinance('stats');
      const summary = a.page.getByText('Расчёт баланса и удержания', {exact:true});
      await summary.press('Enter');
      assert.ok(await a.page.getByText('Зарезервировано под заявки', {exact:true}).isVisible());
      await summary.press('Enter');
      assert.ok(await a.page.getByText('Зарезервировано под заявки', {exact:true}).isHidden());
      assert(await a.page.getByRole('heading', { name: 'Финансы автора' }).isVisible());
      assert((await a.page.locator('main').innerText()).includes('Баланс кошелька'));
      assert((await a.page.locator('main').innerText()).includes('Общий расчётный баланс'));
      // NEwBOO S038 parity: stats, refunds and payouts remain private,
      // read-only and distinguish missing events from completed transfers.
      await a.page.locator('nav[aria-label="Разделы финансов"]').getByRole('link', { name: 'Возвраты' }).press('Enter');
      await checkFinance('refunds');
      assert(a.page.url().includes('tab=refunds'));
      assert((await a.page.locator('main').innerText()).includes('Подтверждённых возвратов пока нет'));
      await a.page.locator('nav[aria-label="Разделы финансов"]').getByRole('link', { name: 'Заявки' }).click();
      assert(a.page.url().includes('tab=payouts'));
      await checkFinance('payouts');
      assert((await a.page.locator('main').innerText()).includes('Заявок пока нет'));
      assert(!(await a.page.locator('main').innerText()).includes('Деньги переведены'));
      await a.page.locator('nav[aria-label="Разделы финансов"]').getByRole('link', { name: 'Начисления' }).click();
      assert(a.page.url().includes('tab=stats'));
      await checkFinance('stats');
      assert.ok((await a.page.locator('main').innerText()).includes('Приём заявок на резервирование сейчас выключен'));
      assert((await a.page.locator('main').innerText()).includes('Подтверждённых начислений пока нет'));
      assert.equal(await a.page.locator('form[action="/me/finance"]').count(), 0,
        'cash-out/payout reservation must not be enabled by default');
      const deniedPayout = await a.context.request.post(base + '/me/finance', {
        form: { amount_rub: '1.00', csrf_token: 'invalid', intent_key: 'A'.repeat(42) + '8' },
        headers: { Origin: base }, maxRedirects: 0,
      });
      assert.equal(deniedPayout.status(), 404, 'default-off creator payout POST');
      const financeSize = await a.page.evaluate(() => [document.documentElement.scrollWidth, innerWidth]);
      assert(financeSize[0] <= financeSize[1] + 1, 'creator finance has no horizontal overflow');
      console.log('ENOT08_CREATOR_FINANCE_OK', width);
      checkpoint = reportMailPhase(name, 'finance_and_access', checkpoint);
      // E2E profile entry: no fixture POST or invented recipient picker.
      await a.page.goto(base + '/users/' + encodeURIComponent('Почта ' + name + ' b'));
      await reviewPrivateMatrix(a.page, {surface:'profile',variant:'signed-in-visitor',width,out,
        check:async label=>{
          assert.equal(await a.page.locator('.tor-profile-hero').count(),1,label+': profile header missing');
          assert.ok(await a.page.getByRole('button',{name:'Почта',exact:true}).isVisible(),
            label+': authorized mail action missing');
          assert.equal(await a.page.locator('form[action^="/mail/start/"] input[name="csrf_token"]').count(),
            1,label+': profile action missing CSRF');
        }
      });
      await a.page.getByRole('button', { name: 'Почта', exact: true }).click();
      await a.page.waitForURL('**/mail/*');
      const conversation = new URL(a.page.url()).pathname;
      await b.page.goto(base + conversation); // Open empty transcript before first send.
      const marker = 'PRIVATE-MAIL-' + name;
      await a.page.getByLabel('Ваше сообщение', { exact: true }).fill(marker + '\n<img src=x onerror="window.mailXss=1"> /books/2');
      const form = a.page.locator('form[data-mail-compose]');
      await form.locator('[name="client_message_id"]').evaluate((el, value) => { el.value = value; }, 'mail-replay-' + name);
      const submitted = await form.evaluate(el => Object.fromEntries(new FormData(el)));
      // Fail with the actual network status and visible error, not a generic DOM timeout.
      const sentResponse = a.page.waitForResponse(response =>
        response.url().endsWith(conversation + '/messages') && response.request().method() === 'POST',
      { timeout: 15000 });
      await form.getByRole('button', { name: 'Отправить сообщение', exact: true }).click();
      const sendReply = await sentResponse;
      assert.equal(sendReply.status(), 200, 'AJAX POST status; composer error: ' +
        await a.page.locator('#mail-send-error').textContent());
      assert.match(sendReply.request().headers()['content-type'] || '',
        /^application\/x-www-form-urlencoded/i, 'Axum Form accepts URL-encoded AJAX, not multipart');
      await a.page.locator('.mail-message-body').filter({ hasText: marker }).waitFor({ timeout: 15000 });
      const replay = await a.context.request.post(base + conversation + '/messages', {
        form: submitted, headers: { Origin: base }, maxRedirects: 0,
      });
      assert.equal(replay.status(), 303);
      await b.page.locator('.mail-message-body').filter({ hasText: marker }).waitFor({ timeout: 15000 });
      assert.equal(await b.page.locator('[data-message-id]').count(), 1, 'polling and retry deliver one canonical message');
      await assertMessageLayout(a.page, width, true, conversation);
      await assertMessageLayout(b.page, width, false, conversation);
      await reviewPrivateMatrix(a.page, {surface:'mail',variant:'direct-thread',width,out,
        check:async (label,size)=>{
          await assertMessageLayout(a.page,size,true,conversation);
          assert.ok(await a.page.getByLabel('Ваше сообщение',{exact:true}).isVisible(),
            label+': composer missing');
          assert.equal(await a.page.locator('form[data-mail-compose] input[name="csrf_token"]').count(),
            1,label+': composer missing CSRF');
        }
      });
      checkpoint = reportMailPhase(name, 'mail_send_and_replay', checkpoint);
      // An actual browser recipient gets one in-app notification. This is
      // separate from the NEwBOO mail read state; retries create no duplicates.
      await b.page.goto(base + '/notifications');
      let notificationReady = false;
      for (let attempt = 0; attempt < 18; attempt++) {
        await b.page.reload();
        if (await b.page.locator('[data-notification-kind="mail"]').count() === 1) {
          notificationReady = true;
          break;
        }
        await b.page.waitForTimeout(650);
      }
      assert(notificationReady, 'mail notification must arrive via the durable outbox consumer');
      const notification = b.page.locator('[data-notification-kind="mail"]');
      const notificationText = await notification.innerText();
      assert(notificationText.includes('Новое сообщение'), 'recipient notification title');
      assert(!notificationText.includes(marker), 'notification must never disclose the message body');
      const notificationId = await notification.getAttribute('data-notification-id');
      assert(/^\d+$/.test(notificationId), 'notification id');
      await reviewPrivateMatrix(b.page, {surface:'notifications',variant:'unread-mail',width,out,
        check:async label=>{
          assert.equal(await b.page.locator('[data-notification-kind="mail"]').count(),1,
            label+': notification missing or duplicated');
          assert.ok(await notification.getByRole('button',{name:'Открыть',exact:true}).isVisible(),
            label+': notification action missing');
          assert.ok(!(await notification.innerText()).includes(marker),
            label+': notification exposed the message body');
        }
      });
      await c.page.goto(base + '/notifications');
      assert.equal(await c.page.locator('[data-notification-kind="mail"]').count(), 0,
        'unrelated account has no access to the recipient feed');
      const cCsrf = await c.page.locator('form[action="/notifications/read-all"] [name="csrf_token"]').inputValue();
      const deniedRead = await c.context.request.post(base + '/notifications/' + notificationId + '/read', {
        form: { csrf_token: cCsrf }, headers: { Origin: base }, maxRedirects: 0,
      });
      assert.equal(deniedRead.status(), 404, 'another logged-in user cannot mark recipient notification read');
      const bCsrf = await b.page.locator('form[action="/notifications/read-all"] [name="csrf_token"]').inputValue();
      const wrongOrigin = await b.context.request.post(base + '/notifications/' + notificationId + '/read', {
        form: { csrf_token: bCsrf }, headers: { Origin: 'https://attacker.invalid' }, maxRedirects: 0,
      });
      assert.equal(wrongOrigin.status(), 403, 'notification mark-read rejects cross-origin requests');
      // Open acknowledges the alert and navigates to the source conversation.
      await notification.getByRole('button', { name: 'Открыть', exact: true }).click();
      await b.page.waitForURL('**' + conversation);
      await b.page.goto(base + '/notifications');
      assert((await b.page.locator('[data-notification-id="' + notificationId + '"]').innerText()).includes('Прочитано'));
      checkpoint = reportMailPhase(name, 'notification_delivery_and_acl', checkpoint);
      // S018: yesterday's on-site release digest must never borrow private mail
      // text, current-day events, or another reader's notification projection.
      await b.page.goto(base + '/notifications?tab=digest');
      assert(await b.page.getByRole('heading', { name: 'Сводка новых глав за вчера (UTC)' }).isVisible());
      assert.equal(await b.page.locator('[data-digest-notification-id]').count(), 0,
        'only completed previous-day chapter releases can appear');
      assert(!(await b.page.locator('main').innerText()).includes(marker),
        'private mail body must not enter the digest');
      assert((await b.page.locator('main').innerText()).includes('не отправка письма'),
        'on-site digest must not claim external delivery');
      const digestSizes = await b.page.evaluate(() => [document.documentElement.scrollWidth, innerWidth]);
      assert(digestSizes[0] <= digestSizes[1] + 1, 'digest has no horizontal overflow');
      await c.page.goto(base + '/notifications?tab=digest');
      assert.equal(await c.page.locator('[data-digest-notification-id]').count(), 0,
        'unrelated recipient cannot see another reader digest');
      await b.page.goto(base + conversation);
      assert.equal(await b.page.locator('#mail-messages img, #mail-messages script').count(), 0);
      assert.equal(await b.page.evaluate(() => window.mailXss), undefined);
      assert.equal(await b.page.locator('#mail-messages a[href="/books/2"]').count(), 0, 'no hidden-book preview');
      assert.equal((await c.context.request.get(base + conversation)).status(), 404, 'third account denied');
      const conversationId = conversation.split('/').at(-1);
      checkpoint = reportMailPhase(name, 'digest_and_acl', checkpoint);
      // CI simulates a real signed BIGINT ID beyond Number.MAX_SAFE_INTEGER.
      // Never truncate the cursor in JS: first poll returns this synthetic ID,
      // the next GET must carry exactly the same decimal digits. The fixture
      // stays entirely within this browser page; no DB sequences are changed.
      const largeId = '9007199254740993';
      // Clock emulation is BrowserContext-scoped. This synthetic cursor check
      // must never affect the real mail/notification polling in b.context.
      const probeContext = await browser.newContext({
        storageState: await b.context.storageState(),
        viewport: { width, height: 900 }
      });
      const probe = await probeContext.newPage();
      // Install before loading the real production polling script.
      await probe.clock.install();
      const seenCursors = [];
      let firstProbe = true;
      try {
        await probe.route('**/mail/*/messages?*', async route => {
          const url = new URL(route.request().url());
          if (url.pathname !== conversation + '/messages' ||
              route.request().method() !== 'GET') {
            await route.continue();
            return;
          }
          seenCursors.push(url.searchParams.get('after_id'));
          const messages = firstProbe ? [{
            id: largeId, sender_id: a.id, text: 'BIGINT cursor probe',
            body_without_book_links: 'BIGINT cursor probe', book_previews: [],
            created_at: '2026-11-01T00:00:00Z', created_at_display: '01.11.2026 03:00'
          }] : [];
          firstProbe = false;
          await route.fulfill({
            status: 200, contentType: 'application/json',
            headers: { 'Cache-Control': 'no-store' },
            body: JSON.stringify({ ok: true, messages, blocked: false, has_more_older: false })
          });
        });
        const nextPoll = probe.waitForResponse(response => {
          const url = new URL(response.url());
          return url.pathname === conversation + '/messages' &&
            url.searchParams.get('after_id') === largeId;
        }, { timeout: 12000 });
        await probe.goto(base + conversation);
        // Exercise both real 3s polling timers without sleeping for 6s.
        // The initial GET installs the huge ID; the next GET must return it
        // byte-for-byte as after_id (no Number.MAX_SAFE_INTEGER rounding).
        await probe.clock.fastForward(3000);
        await probe.locator('[data-message-id="' + largeId + '"]').waitFor({ timeout: 8000 });
        await probe.clock.fastForward(3000);
        await nextPoll;
        assert(seenCursors.includes(largeId), 'BIGINT polling cursor was rounded');
      } finally {
        await probeContext.close();
      }
      assert.equal((await c.context.request.get(base + '/api/v1/me/messages?conversation_id=' + conversationId)).status(), 404);
      assert.equal(await b.page.getByRole('button', { name: /прочитанными/ }).count(), 0,
        'NEwBOO mail has no manual read receipt action');
      await b.page.getByLabel('Ваше сообщение', { exact: true }).fill('Ответ ' + marker);
      await b.page.getByRole('button', { name: 'Отправить сообщение', exact: true }).click();
      await b.page.locator('.mail-message-body').filter({ hasText: 'Ответ ' + marker }).waitFor({ timeout: 15000 });
      await a.page.locator('.mail-message-body').filter({ hasText: 'Ответ ' + marker }).waitFor({ timeout: 15000 });
      checkpoint = reportMailPhase(name, 'cursor_and_reply', checkpoint);
      // A transcript longer than the initial 50-message page: older AJAX prepends
      // into the current transcript without losing recent messages or duplicating IDs.
      for (let n = 0; n < 53; n++) {
        const reply = await a.context.request.post(base + conversation + '/messages', {
          form: { body: 'История ' + n, client_message_id: 'history-' + name + '-' + n,
            csrf_token: submitted.csrf_token }, headers: {Origin: base}, maxRedirects: 0,
        });
        assert.equal(reply.status(), 303);
      }
      await a.page.reload();
      assert.equal(await a.page.locator('.mail-secondary-actions form[action$="/friend"] button').textContent(),
        'Добавить в друзья', 'unblocked users can start a friendship');
      assert.equal(await a.page.locator('[data-message-id]').count(), 50);
      const transcript = a.page.locator('#mail-messages');
      await a.page.waitForFunction(() => {
        const node=document.getElementById('mail-messages');
        return node.scrollHeight>node.clientHeight &&
          node.scrollHeight-node.clientHeight-node.scrollTop<=2;
      });
      const historyGeometry = await transcript.evaluate(node=>({
        height:node.clientHeight,scrollHeight:node.scrollHeight,
        firstId:node.querySelector('[data-message-id]').dataset.messageId,
        firstTop:node.querySelector('[data-message-id]').getBoundingClientRect().top-node.getBoundingClientRect().top,
        gap:node.closest('.mail-thread').querySelector('.mail-composer').getBoundingClientRect().top-node.getBoundingClientRect().bottom
      }));
      assert.ok(historyGeometry.height<=514 && historyGeometry.scrollHeight>historyGeometry.height,
        'long history must be a bounded scrollable region');
      assert.ok(historyGeometry.gap<110,'composer must remain immediately below the history');
      await a.page.getByRole('link', {name: 'Предыдущие сообщения', exact: true}).click();
      await a.page.waitForFunction(() => document.querySelectorAll('[data-message-id]').length === 55);
      assert.equal(await a.page.locator('[data-message-id]').count(), 55);
      assert.equal(await a.page.locator('.mail-message-body').filter({hasText: marker}).count(), 2);
      const messageIds = await a.page.locator('[data-message-id]').evaluateAll(els => els.map(e => e.dataset.messageId));
      assert.equal(new Set(messageIds).size, 55);
      const retainedTop=await transcript.evaluate((node,id)=>
        node.querySelector('[data-message-id="'+id+'"]').getBoundingClientRect().top-node.getBoundingClientRect().top,
        historyGeometry.firstId);
      assert.ok(Math.abs(retainedTop-historyGeometry.firstTop)<=3,'prepend must preserve the viewed history');
      checkpoint = reportMailPhase(name, 'history_pagination_53', checkpoint);
      // Public numeric links become cards via the same ACL in AJAX, polling and SSR.
      const publicBook = fixtureBook('public');
      const hiddenBook = fixtureBook('draft');
      await a.page.getByLabel('Ваше сообщение', { exact: true })
        .fill('Card /books/' + publicBook + ' hidden /books/' + hiddenBook);
      await a.page.getByRole('button', { name: 'Отправить сообщение', exact: true }).click();
      await a.page.locator('[data-mail-book-preview="' + publicBook + '"]').waitFor({ timeout: 15000 });
      await b.page.locator('[data-mail-book-preview="' + publicBook + '"]').waitFor({ timeout: 20000 });
      await b.page.reload();
      assert.equal(await b.page.locator('[data-mail-book-preview="' + publicBook + '"]').count(), 1);
      assert.equal(await b.page.locator('a[href="/books/' + hiddenBook + '"]').count(), 0);
      assert.equal((await b.page.locator('#mail-messages').innerText()).includes('BROWSER-SECRET-TITLE'), false);
      assert.equal((await b.page.locator('[data-mail-book-preview="' + publicBook + '"]').innerText()).includes('Browser book <safe>'), true);
      const projected = await b.context.request.get(base + '/api/v1/me/messages?conversation_id=' + conversationId);
      assert.equal(projected.status(), 200);
      const projectedMessages = (await projected.json()).messages;
      const bookMessage = projectedMessages.find(item => item.text.includes('/books/' + publicBook));
      assert(bookMessage, 'book link must occur in visible conversation');
      assert.equal(bookMessage.book_previews.length, 1);
      assert.equal(bookMessage.book_previews[0].url, '/books/' + publicBook);
      assert.equal(bookMessage.book_previews[0].cover_url, '');
      assert(bookMessage.body_without_book_links.includes('/books/' + hiddenBook));
      assert.equal((await c.context.request.get(base + conversation)).status(), 404, 'third user is still denied');
      checkpoint = reportMailPhase(name, 'book_preview_acl', checkpoint);
      // S015: both pending-request exits must be usable from each HTML surface.
      for (const surface of ['profile', 'mail']) {
        const aUrl = surface === 'profile'
          ? base + '/users/' + encodeURIComponent('Почта ' + name + ' b') : base + conversation;
        const bUrl = surface === 'profile'
          ? base + '/users/' + encodeURIComponent('Почта ' + name + ' a') : base + conversation;
        await a.page.goto(aUrl);
        await openThreadActions(a.page);
        await a.page.getByRole('button', { name: 'Добавить в друзья', exact: true }).click();
        await a.page.waitForURL(aUrl);
        await b.page.goto(bUrl);
        await openThreadActions(b.page);
        assert.equal(await b.page.getByRole('button', { name: 'Принять в друзья', exact: true }).count(), 1);
        const cancelForm = a.page.locator('form[action="/users/' + b.id + '/unfriend"]');
        const cancelData = await cancelForm.evaluate(el => Object.fromEntries(new FormData(el)));
        assert.equal((await a.context.request.post(base + '/users/' + b.id + '/unfriend', {
          form: { csrf_token: 'invalid' }, headers: { Origin: base }, maxRedirects: 0,
        })).status(), 403, 'forged cancellation must not change pending friendship');
        await openThreadActions(a.page);
        await a.page.getByRole('button', { name: 'Отменить заявку', exact: true }).click();
        await a.page.waitForURL(aUrl);
        assert.equal((await a.context.request.post(base + '/users/' + b.id + '/unfriend', {
          form: cancelData, headers: { Origin: base }, maxRedirects: 0,
        })).status(), 303, 'repeated cancellation is harmless');
        await b.page.reload();
        await openThreadActions(b.page);
        assert.equal(await b.page.getByRole('button', { name: 'Принять в друзья', exact: true }).count(), 0);
        await openThreadActions(b.page);
        assert.equal(await b.page.getByRole('button', { name: 'Добавить в друзья', exact: true }).count(), 1);
        await openThreadActions(a.page);
        await a.page.getByRole('button', { name: 'Добавить в друзья', exact: true }).click();
        await a.page.waitForURL(aUrl);
        await b.page.reload();
        await openThreadActions(b.page);
        await b.page.getByRole('button', { name: 'Отклонить заявку', exact: true }).click();
        await b.page.waitForURL(bUrl);
        await a.page.reload();
        await openThreadActions(a.page);
        assert.equal(await a.page.getByRole('button', { name: 'Отменить заявку', exact: true }).count(), 0);
        await openThreadActions(a.page);
        assert.equal(await a.page.getByRole('button', { name: 'Добавить в друзья', exact: true }).count(), 1);
      }
      await a.page.goto(base + conversation);
      await b.page.goto(base + conversation);
      await openThreadActions(a.page);
      await a.page.getByRole('button', { name: 'Добавить в друзья', exact: true }).click();
      await a.page.waitForURL(base + conversation);
      await b.page.reload();
      await openThreadActions(b.page);
      await b.page.getByRole('button', { name: 'Принять в друзья', exact: true }).click();
      await b.page.waitForURL(base + conversation);
      await a.page.reload();
      await openThreadActions(a.page);
      assert.equal(await a.page.getByRole('button', { name: 'Удалить из друзей', exact: true }).count(), 1,
        'friendship is accepted only on reciprocal request');
      await openThreadActions(a.page);
      await a.page.getByRole('button', { name: 'Удалить из друзей', exact: true }).click();
      await a.page.waitForURL(base + conversation);
      await b.page.reload();
      await openThreadActions(b.page);
      assert.equal(await b.page.getByRole('button', { name: 'Добавить в друзья', exact: true }).count(), 1);
      await openThreadActions(a.page);
      await a.page.getByRole('button', { name: 'Добавить в друзья', exact: true }).click();
      await a.page.waitForURL(base + conversation);
      await b.page.reload();
      await openThreadActions(b.page);
      await b.page.getByRole('button', { name: 'Принять в друзья', exact: true }).click();
      await b.page.waitForURL(base + conversation);
      await openThreadActions(b.page);
      await b.page.getByRole('button', { name: 'Заблокировать собеседника', exact: true }).click();
      await b.page.waitForURL(base + conversation);
      assert.equal(await b.page.getByLabel('Ваше сообщение', { exact: true }).count(), 0);
      const denied = await a.context.request.post(base + conversation + '/messages', {
        form: submitted, headers: { Origin: base }, maxRedirects: 0,
      });
      assert.equal(denied.status(), 403, 'stale form cannot bypass a committed block');
      const cannotUnblock = await a.context.request.post(base + conversation + '/block', {
        form: { blocked: 'false', csrf_token: submitted.csrf_token }, headers: { Origin: base }, maxRedirects: 0,
      });
      assert.equal(cannotUnblock.status(), 303);
      assert.equal((await a.context.request.post(base + conversation + '/messages', {
        form: submitted, headers: { Origin: base }, maxRedirects: 0,
      })).status(), 403, 'only blocker can remove their block');
      await a.page.reload();
      await openThreadActions(a.page);
      assert.equal(await a.page.getByRole('button', { name: /Добавить в друзья|Принять в друзья|Отменить заявку|Отклонить заявку|Удалить из друзей/ }).count(), 0, 'blocked account has no friendship controls');
      assert.equal(await a.page.locator('[data-message-id]').count(), 50, 'blocked participants retain the latest history page');
      await a.page.locator('.mail-secondary-actions > summary').click();
      await require('./ui_shell_audit.cjs').measureRegisteredCapture(a.page, `mail-blocked-${name}.png`);
      if (manualVisualReviewEnabled()) await a.page.screenshot({ path: path.join(out, `mail-blocked-${name}.png`), fullPage: true });
      await openThreadActions(b.page);
      await b.page.getByRole('button', { name: 'Снять мою блокировку', exact: true }).click();
      await b.page.waitForURL(base + conversation);
      await a.page.reload();
      assert.equal(await a.page.getByLabel('Ваше сообщение', { exact: true }).count(), 1);
      await require('./ui_shell_audit.cjs').measureRegisteredCapture(a.page, `mail-conversation-${name}.png`);
      if (manualVisualReviewEnabled()) await a.page.screenshot({ path: path.join(out, `mail-conversation-${name}.png`), fullPage: true });
      const sizes = await a.page.evaluate(() => [document.documentElement.scrollWidth, innerWidth]);
      assert(sizes[0] <= sizes[1] + 1, 'mail page has no horizontal overflow');
      checkpoint = reportMailPhase(name, 'friendship_blocking', checkpoint);
      console.log(`S015 ${name}: profile/mail request/cancel/reject/accept/block with PG and CSRF PASS`);
      await require('./s015_notification_privacy_browser_pg.cjs')(a, b, c, base, out, name, conversation);
      checkpoint = reportMailPhase(name, 'notification_privacy', checkpoint);
      // HTML remains usable with scripting disabled.
      const noJs = await browser.newContext({ javaScriptEnabled: false, storageState: await a.context.storageState(), viewport: { width, height: 900 } });
      try {
        const plain = await noJs.newPage();
        await plain.goto(base + conversation);
        const history=plain.getByRole('region',{name:'История личной переписки'});
        assert.equal(await history.getAttribute('tabindex'),'0');
        await plain.getByRole('link',{name:'К последним сообщениям',exact:true}).click();
        await plain.waitForFunction(()=> {
          const node=document.getElementById('mail-messages');
          return node.scrollHeight-node.scrollTop-node.clientHeight<=2;
        });
        await plain.getByLabel('Ваше сообщение', { exact: true }).fill('Без JavaScript ' + name);
        // Native keyboard submit retains no-script send behavior.
        await plain.getByRole('button', { name: 'Отправить сообщение', exact: true }).press('Enter');
        await plain.waitForURL(base + conversation);
        assert((await plain.locator('#mail-messages').innerText()).includes('Без JavaScript ' + name));
        const summary = plain.locator('.mail-secondary-actions > summary');
        const block = plain.locator('.mail-secondary-actions form[action$="/block"] button');
        assert.equal(await block.isVisible(), false, 'secondary actions start collapsed');
        await summary.press('Enter');
        assert.equal(await block.isVisible(), true, 'keyboard opens actions without JavaScript');
        await summary.press('Enter');
        assert.equal(await block.isVisible(), false, 'keyboard closes actions without JavaScript');
      } finally { await noJs.close(); }
      checkpoint = reportMailPhase(name, 'no_js_fallback', checkpoint);
      // Exercise the actual group-mail UI rather than only compiling routes
      // and testing HTTP forms. d remains a nonmember for negative checks.
      await a.page.goto(base + '/users/' + encodeURIComponent('Почта ' + name + ' c'));
      await a.page.getByRole('button', { name: 'Почта', exact: true }).click();
      await a.page.waitForURL('**/mail/*');
      await a.page.goto(base + '/mail/groups');
      await a.page.locator('#group-title').fill('Группа <встреча> ' + name);
      await a.page.locator('#peer_one').selectOption(String(b.id));
      await a.page.locator('#peer_two').selectOption(String(c.id));
      await a.page.getByRole('button', { name: 'Создать группу' }).click();
      await a.page.waitForURL('**/mail/groups/*');
      const groupPath = new URL(a.page.url()).pathname;
      assert.match(groupPath, /^\/mail\/groups\/[1-9][0-9]*$/);
      assert((await a.page.locator('h1').innerText()).includes('Группа <встреча> ' + name));
      assert.equal(await a.page.locator('встреча').count(), 0, 'group title is escaped');
      assert.equal((await d.context.request.get(base + groupPath)).status(), 404,
        'uninvited account cannot view group title or transcript');

      const groupSidebar = a.page.locator('.mail-workspace--thread > .mail-conversation-list');
      assert.equal(await groupSidebar.locator('[aria-current="page"]').getAttribute('href'), groupPath);
      assert.equal(await groupSidebar.isVisible(), width > 800);
      await a.page.getByRole('link', {name:'Все группы',exact:true}).click();
      await a.page.waitForURL(base + '/mail/groups');
      const groupLink = a.page.locator('.mail-conversation-list a[href="' + groupPath + '"]');
      assert.ok(await groupLink.isVisible(), 'group list must remain accessible on mobile');
      await groupLink.click();
      await a.page.waitForURL(base + groupPath);
      assert.ok(!(await (await d.context.request.get(base + '/mail/groups')).text()).includes('href="' + groupPath + '"'),
        'nonmember group does not appear in sidebar index');

      await b.page.goto(base + groupPath);
      assert.equal(await b.page.locator('#group-messages').getAttribute('data-last-id'), '0');
      const groupForm = a.page.locator('form[action="' + groupPath + '/messages"]');
      const groupKey = await groupForm.locator('[name="command_key"]').inputValue();
      const groupCsrf = await groupForm.locator('[name="csrf_token"]').inputValue();
      const groupBody = 'GROUP-MESSAGE-' + name + ' <img src=x onerror=alert(1)>';
      await groupForm.getByLabel('Сообщение').fill(groupBody);
      const sentGroup = a.page.waitForResponse(response =>
        response.url().endsWith(groupPath + '/messages') && response.request().method() === 'POST');
      await groupForm.getByRole('button', { name: 'Отправить сообщение' }).click();
      assert.equal((await sentGroup).status(), 303, 'group form submits through protected HTTP route');
      await a.page.locator('.mail-message-body').filter({ hasText: 'GROUP-MESSAGE-' + name })
        .waitFor({ timeout: 15000 });
      const groupReplay = await a.context.request.post(base + groupPath + '/messages', {
        form: { body: groupBody, command_key: groupKey, csrf_token: groupCsrf },
        headers: { Origin: base }, maxRedirects: 0,
      });
      assert.equal(groupReplay.status(), 303, 'group retry is idempotent');
      const crossOriginGroup = await a.context.request.post(base + groupPath + '/messages', {
        form: { body: groupBody, command_key: groupKey, csrf_token: groupCsrf },
        headers: { Origin: 'https://attacker.invalid' }, maxRedirects: 0,
      });
      assert.equal(crossOriginGroup.status(), 403, 'group send rejects foreign origin');
      await b.page.locator('.mail-message-body').filter({ hasText: 'GROUP-MESSAGE-' + name })
        .waitFor({ timeout: 15000 });
      await c.page.goto(base + groupPath);
      assert.equal(await b.page.locator('.mail-message-body').count(), 1,
        'recipient receives group mail without a page reload');
      assert.equal(await c.page.locator('.mail-message-body').count(), 1);
      await assertMessageLayout(a.page, width, true, groupPath);
      await assertMessageLayout(b.page, width, false, groupPath);
      await assertMessageLayout(c.page, width, false, groupPath);
      assert.equal(await b.page.locator('.mail-message-body img').count(), 0,
        'HTML in group message never becomes an element');
      assert((await b.page.locator('.mail-message-body').innerText()).includes('<img src=x onerror=alert(1)>'));
      await require('./ui_shell_audit.cjs').measureRegisteredCapture(a.page, 'mail-group-' + name + '.png');
      if (manualVisualReviewEnabled()) await a.page.screenshot({ path: path.join(out, 'mail-group-' + name + '.png'), fullPage: true });
      const groupSizes = await a.page.evaluate(() => [document.documentElement.scrollWidth, innerWidth]);
      assert(groupSizes[0] <= groupSizes[1] + 1, 'group page has no horizontal overflow');

      checkpoint = reportMailPhase(name, 'group_create_and_message', checkpoint);
      // C is a real member and must receive an on-site group notification,
      // whereas the fourth account never gets any private group notification.
      await c.page.goto(base + '/notifications');
      let receivedGroupNotice = false;
      for (let attempt = 0; attempt < 18; attempt++) {
        await c.page.reload();
        if (await c.page.locator('[data-notification-kind="mail"]')
          .filter({ hasText: 'Новое сообщение в группе' }).count() === 1) {
          receivedGroupNotice = true;
          break;
        }
        await c.page.waitForTimeout(650);
      }
      assert(receivedGroupNotice, 'group notification must reach an active recipient');
      const noGroupLeak = await d.context.request.get(base + groupPath);
      assert.equal(noGroupLeak.status(), 404);
      await b.page.goto(base + groupPath);
      await openThreadActions(b.page);
      await b.page.locator('form[action="' + groupPath + '/leave"]')
        .getByRole('button', { name: 'Выйти из группы' }).click();
      await b.page.waitForURL('**/mail/groups');
      assert.equal((await b.context.request.get(base + groupPath)).status(), 404,
        'departed recipient loses access to the group immediately');
      assert.equal((await c.context.request.get(base + groupPath)).status(), 200,
        'other members retain access when someone exits');

      checkpoint = reportMailPhase(name, 'group_notice_and_leave', checkpoint);
      // A creator's POST only proposes. Ownership stays put until the
      // addressed participant explicitly accepts from their own session.
      await a.page.goto(base + groupPath);
      await openThreadActions(a.page);
      await a.page.locator('#group-new-creator').selectOption(String(c.id));
      await a.page.getByRole('button', { name: 'Предложить управление' }).click();
      await a.page.waitForURL('**/mail/group-transfers');
      assert((await a.page.locator('body').innerText()).includes('Отозвать предложение'));
      await a.page.goto(base + groupPath);
      assert.equal(await a.page.locator('#group-new-creator').count(), 1,
        'creator retains ownership until an offer is accepted');
      await c.page.goto(base + groupPath);
      assert.equal(await c.page.locator('form[action="' + groupPath + '/leave"]').count(), 1,
        'proposed successor can still leave before accepting');
      // E-08: the actual recipient must discover and open the proposal through
      // the in-app notification, rather than knowing the transfer URL already.
      // The group title and private transcript must not enter the bell payload.
      await c.page.locator('.site-account-menu__trigger').click();
      await c.page.locator('#tor-account-menu a[href="/notifications"]').click();
      await c.page.waitForURL('**/notifications');
      const transferAlert = c.page.locator('[data-notification-kind="mail"]')
        .filter({ hasText: 'Предложение управлять группой' });
      let transferNoticeReady = false;
      for (let attempt = 0; attempt < 18; attempt++) {
        await c.page.reload();
        const count = await transferAlert.count();
        assert(count <= 1, 'one transfer proposal must not generate duplicate notifications');
        if (count === 1) {
          transferNoticeReady = true;
          break;
        }
        await c.page.waitForTimeout(650);
      }
      assert(transferNoticeReady, 'transfer offer notification must reach its recipient');
      const alertText = await transferAlert.innerText();
      assert(alertText.includes('Почта ' + name + ' a'), 'transfer notification identifies the proposer');
      assert(!alertText.includes('Группа <встреча> ' + name),
        'notification cannot expose the private group title');
      assert(!alertText.includes('GROUP-MESSAGE-' + name),
        'notification cannot expose the private transcript');
      const transferAlertId = await transferAlert.getAttribute('data-notification-id');
      assert.match(transferAlertId, /^[1-9][0-9]*$/, 'transfer notification has a stable ID');
      await require('./ui_shell_audit.cjs').measureRegisteredCapture(c.page, 'mail-transfer-notification-' + name + '.png');
      if (manualVisualReviewEnabled()) await c.page.screenshot({ path: path.join(out, 'mail-transfer-notification-' + name + '.png'),
        fullPage: true });
      await a.page.goto(base + '/notifications');
      assert.equal(await a.page.locator('[data-notification-kind="mail"]')
        .filter({ hasText: 'Предложение управлять группой' }).count(), 0,
        'creator must not receive the recipient-only transfer notification');
      await d.page.goto(base + '/notifications');
      assert.equal(await d.page.locator('[data-notification-kind="mail"]')
        .filter({ hasText: 'Предложение управлять группой' }).count(), 0,
        'unrelated account must not receive a transfer notification');
      await transferAlert.getByRole('button', { name: 'Открыть', exact: true }).click();
      await c.page.waitForURL('**/mail/group-transfers');
      assert((await c.page.locator('body').innerText()).includes('Группа <встреча> ' + name));
      await c.page.getByRole('button', { name: 'Принять управление' }).click();
      await c.page.waitForURL('**/mail/groups/*');
      assert.equal(new URL(c.page.url()).pathname, groupPath);
      assert.equal(await c.page.locator('#group-new-creator').count(), 1,
        'successor becomes creator only after accepting');
      assert.equal(await c.page.locator('form[action="' + groupPath + '/leave"]').count(), 0,
        'new creator cannot leave without another transfer');
      // Earlier ACL checks navigate the old creator to /notifications.
      // Return to the group before asserting the post-transfer member UI.
      await a.page.goto(base + groupPath);
      assert.equal(await a.page.locator('#group-new-creator').count(), 0,
        'previous creator relinquishes ownership after acceptance');
      await openThreadActions(a.page);
      await a.page.locator('form[action="' + groupPath + '/leave"]')
        .getByRole('button', { name: 'Выйти из группы' }).click();
      await a.page.waitForURL('**/mail/groups');
      assert.equal((await a.context.request.get(base + groupPath)).status(), 404);
      assert.equal((await c.context.request.get(base + groupPath)).status(), 200);
      // A completed transfer is no longer an actionable bell notification,
      // although its source event/receipt remains in PostgreSQL.
      await c.page.goto(base + '/notifications');
      assert.equal(await c.page.locator('[data-notification-kind="mail"]')
        .filter({ hasText: 'Предложение управлять группой' }).count(), 0,
        'accepted transfer must disappear from the recipient notification inbox');

      checkpoint = reportMailPhase(name, 'group_transfer', checkpoint);
      // A pending invitation is not membership: D cannot read until accepting.
      await c.page.goto(base + '/users/' + encodeURIComponent('Почта ' + name + ' d'));
      await c.page.getByRole('button', { name: 'Почта', exact: true }).click();
      await c.page.waitForURL('**/mail/*');
      await c.page.goto(base + groupPath + '/invite');
      await require('./enot_reader_audit.cjs')(c.context, base, out, name, width,
        width === 390 ? 844 : 900, [['/mail/groups/{id}/invite',groupPath+'/invite']], 'existing-reader');
      await c.page.locator('#group-invite-user').selectOption(String(d.id));
      await c.page.getByRole('button', { name: 'Отправить приглашение' }).click();
      await c.page.waitForURL('**/mail/groups/*/invite');
      assert.equal((await d.context.request.get(base + groupPath)).status(), 404);
      await d.page.goto(base + '/mail/group-invitations');
      assert((await d.page.locator('body').innerText()).includes('Группа <встреча> ' + name));
      await d.page.getByRole('button', { name: 'Принять' }).click();
      await d.page.waitForURL('**/mail/groups/*');
      assert.equal(new URL(d.page.url()).pathname, groupPath);
      await d.page.locator('.mail-message-body').filter({ hasText: 'GROUP-MESSAGE-' + name })
        .waitFor({ timeout: 15000 });
      await openThreadActions(d.page);
      await d.page.locator('form[action="' + groupPath + '/leave"]')
        .getByRole('button', { name: 'Выйти из группы' }).click();
      await d.page.waitForURL('**/mail/groups');
      assert.equal((await d.context.request.get(base + groupPath)).status(), 404);
      await c.page.goto(base + groupPath + '/invite');
      await c.page.locator('#group-invite-user').selectOption(String(d.id));
      await c.page.getByRole('button', { name: 'Отправить приглашение' }).click();
      await d.page.goto(base + '/mail/group-invitations');
      await d.page.getByRole('button', { name: 'Отклонить' }).click();
      await d.page.waitForURL('**/mail/group-invitations');
      assert.equal((await d.context.request.get(base + groupPath)).status(), 404);
      // The sole remaining owner explicitly confirms the destructive action.
      await c.page.goto(base + groupPath);
      await openThreadActions(c.page);
      await c.page.locator('#group-disband-confirm').fill('DELETE');
      await c.page.getByRole('button', { name: 'Удалить группу и историю' }).click();
      await c.page.waitForURL('**/mail/groups');
      assert.equal((await c.context.request.get(base + groupPath)).status(), 404,
        'explicit disband permanently removes the group');
      checkpoint = reportMailPhase(name, 'group_invite_disband', checkpoint);
      console.log('E-08/S057 group mail UI ' + name + ': create/read/send/replay/CSRF/third-user/notifications/leave/transfer/invite/accept/decline/disband PASS');
      console.log(`E-08/S057 mail profile-to-send transport ${name}: PG/HTML/polling/replay/third-user/block/no-JS PASS`);
    } finally {
      // Preserve original failure propagation and serial context cleanup.
      for (const client of clients) await client.context.close();
      reportMailPhase(name, 'context_cleanup', checkpoint);
    }
  }));
};

