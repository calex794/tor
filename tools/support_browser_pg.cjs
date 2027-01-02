const { registerFixture } = require('./browser_auth_fixture.cjs');
const { captureManualReview } = require('./manual_visual_review.cjs');
// S050/S051: a guest asks, logs in, keeps the chat and gets an admin answer.
const { randomBytes } = require('node:crypto');
const { setFixtureDisplayName } = require('./browser_profile_fixture.cjs');
const assert = require('node:assert/strict');
const {execFileSync} = require('node:child_process');

function administrator(email) {
  const db = process.env.TEST_DATABASE_URL || process.env.APP_URL || '';
  assert(db.endsWith('/tor_ci'));
  execFileSync('psql', ['-X','-q','-v','ON_ERROR_STOP=1','-v','email=' + email,'--dbname',db,'--file','-'], {
    input: "INSERT INTO account_roles(user_id,role,is_active) SELECT id,'administrator',true FROM users WHERE email_normalized=:'email' ON CONFLICT(user_id,role) DO UPDATE SET is_active=true;",
    encoding: 'utf8',
  });
}

async function register(page, base, email, name) {
  await registerFixture(page, base, email, randomBytes(24).toString('hex'));
  await setFixtureDisplayName(page, name);
}

async function messageDirection(page, marker, own) {
  const item = page.locator('#support-messages [data-message-id]').filter({hasText:marker});
  assert.equal(await item.count(),1);
  assert.equal(await item.evaluate(node=>node.classList.contains('mail-message--outgoing')),own);
  assert.equal(await item.evaluate(node=>node.classList.contains('mail-message--incoming')),!own);
  assert.equal(await item.getAttribute('data-message-id'),await item.getAttribute('data-support-message'));
  assert.ok(await item.evaluate((node,own)=>{
    const rect=node.getBoundingClientRect(), parent=node.parentElement.getBoundingClientRect();
    return own ? Math.abs(parent.right-rect.right)<=2 : Math.abs(rect.left-parent.left)<=2;
  },own),'support message direction is not aligned');
}

async function checkTraffic(admin, other, base, out, name, width) {
  const route = '/odmen/security/traffic';
  const page = await admin.newPage();
  try {
    assert.equal((await other.request.get(base + route)).status(), 403);
    await page.goto(base + '/odmen/support');
    const link = page.locator('.admin-shell__nav a[href="' + route + '"]');
    const nav = page.locator('.admin-shell__nav');
    if (!await nav.isVisible()) await page.locator('#admin-workspace-nav-toggle').press('Space');
    const group = nav.locator('details.admin-shell__nav-group').filter({has:page.locator('a[href="' + route + '"]')});
    assert.equal(await group.count(),1);
    if (!await group.evaluate(node=>node.open)) await group.locator('summary').press('Enter');
    await link.waitFor({state:'visible'});
    const [response] = await Promise.all([
      page.waitForResponse(r => r.url() === base + route && r.request().isNavigationRequest()),
      link.press('Enter'),
    ]);
    assert.equal(response.status(), 200);
    assert.match(response.headers()['cache-control'], /no-store/);
    assert.equal(response.headers()['x-robots-tag'], 'noindex, nofollow');
    await page.waitForURL(base + route);
    assert.equal(await page.locator('.admin-shell__nav [aria-current]').getAttribute('href'), route);
    const panel = page.locator('.admin-shell__content');
    assert.equal(await panel.locator('h1').innerText(), 'Безопасность: активность запросов');
    assert.match(await panel.innerText(), /с момента запуска сервера/);
    const metrics = await panel.locator('[data-traffic-metric]').allTextContents();
    assert.equal(metrics.length, 4);
    const signals = await panel.locator('.admin-traffic__signals table tbody td').allTextContents();
    assert.equal(signals.length, 5);
    const cells = [...metrics, ...signals];
    for (const value of cells) assert.match(value, /^\d+$/);
    for (const colorScheme of ['light','dark']) {
      await page.emulateMedia({colorScheme});
      const size = await page.evaluate(() => [innerWidth, document.documentElement.scrollWidth]);
      assert.equal(size[0], width);
      assert.ok(size[1] <= width + 1, 'traffic page overflows: ' + size);
      await captureManualReview(page, out, `admin-traffic-${name}-${colorScheme}.png`, { fullPage: true });
    }
    console.log('ENOT00_TRAFFIC_OK', name, width, 'light dark', cells.length);
  } finally { await page.close(); }
}

module.exports = async (browser, base, out) => {
  for (const [name,width] of [['desktop',1440],['mobile',390]]) {
    const guest = await browser.newContext({viewport:{width,height:900}});
    const admin = await browser.newContext({viewport:{width,height:900}});
    const other = await browser.newContext({viewport:{width,height:900}});
    try {
      const page = await guest.newPage();
      assert.equal((await guest.request.get(base + '/odmen/security/traffic')).status(), 401);
      // Both standalone auth forms keep their native submissions and now
      // expose the same presentation controls as the rest of the site.
      for (const route of ['/login','/register']) {
        assert.equal((await page.goto(base + route)).status(), 200);
        const picker = page.locator('[data-tor-appearance]');
        await picker.locator('summary').waitFor({state:'visible'});
        const supportButton = page.locator('[data-support-open]');
        await supportButton.waitFor({state:'visible'});
        assert.equal(await supportButton.count(), 1);
        assert.equal(await page.locator('[data-support-panel]').isVisible(), false);
        await picker.locator('summary').click();
        const value = route === '/login' ? 'dark' : 'light';
        await picker.locator('button[data-tor-setting="theme"][data-tor-value="' + value + '"]').click();
        assert.equal(await page.locator('html').getAttribute('data-tor-theme'), value);
        await page.keyboard.press('Escape');
        assert.equal(new URL(page.url()).pathname, route);
        assert.equal(await page.locator('main form[method="post"][action="' + route + '"]').count(), 1);
      }
      await page.goto(base + '/');
      const trigger = page.getByRole('button',{name:'Поддержка',exact:true});
      await trigger.waitFor({state:'visible'});
      const button = await trigger.evaluate(el => {
        const rect = el.getBoundingClientRect();
        const icon = el.querySelector('.support-widget__brand');
        const iconRect = icon.getBoundingClientRect();
        return {
          width: rect.width, height: rect.height,
          radius: getComputedStyle(el).borderRadius,
          text: el.textContent.trim(),
          generatedText: getComputedStyle(el, '::after').content,
          iconWidth: iconRect.width, iconHeight: iconRect.height,
          iconImage: getComputedStyle(icon).backgroundImage,
          decorative: icon.getAttribute('aria-hidden'),
        };
      });
      assert.equal(button.width, 56);
      assert.equal(button.height, 56);
      assert.equal(button.radius, '50%');
      assert.equal(button.text, '');
      assert(['none','normal'].includes(button.generatedText), 'no mobile text replacement');
      assert.equal(button.iconWidth, 45);
      assert.equal(button.iconHeight, 36);
      assert(button.iconImage.includes('/assets/brand/pandaolate-header.png'));
      assert.equal(button.decorative, 'true');
      assert.equal((await guest.request.get(base + '/assets/brand/pandaolate-header.png')).status(), 200);
      await trigger.click();
      await page.locator('[data-support-input]').fill('Коротко');
      assert.equal(await page.locator('[data-support-submit]').isDisabled(),true);
      await page.locator('[data-support-input]').fill('а' + ' '.repeat(100) + 'б');
      assert.equal(await page.locator('[data-support-submit]').isDisabled(),true);
      const widgetBody = 'Виджет ' + name + ' — подробное описание проблемы для проверки службы поддержки.';
      await page.locator('[data-support-input]').fill(widgetBody);
      await page.locator('[data-support-submit]').click();
      await page.locator('[data-support-messages]').getByText(widgetBody,{exact:true}).waitFor();
      await page.getByRole('button',{name:'Закрыть',exact:true}).click();

      await page.getByRole('link',{name:'Поддержка',exact:true}).click();
      await page.waitForURL('**/support');
      assert((await page.locator('main').innerText()).includes('30 дней'));
      const marker = 'SUPPORT-PRIVATE-' + name;
      await page.getByLabel('Ваше сообщение',{exact:true}).fill(marker + ' — подробное описание проблемы для проверки службы поддержки.\n<script>window.supportXss=1</script>');
      await page.getByRole('button',{name:'Отправить сообщение',exact:true}).click();
      await page.waitForURL('**/support');
      assert((await page.locator('#support-messages').innerText()).includes(marker));
      assert.equal(await page.locator('#support-messages script').count(),0);
      const guestCookie = (await guest.cookies()).find(c => c.name === 'tor-dev-support');
      assert(guestCookie && guestCookie.httpOnly && guestCookie.sameSite === 'Strict');
      await register(page,base,`support.${name}.reader@example.test`,'Поддержка читатель ' + name);
      // The same authenticated thread must be reachable and writable from the
      // private library, not just from the public homepage.
      assert.equal((await page.goto(base + '/me/library')).status(), 200);
      const libraryTrigger = page.locator('[data-support-open]');
      await libraryTrigger.click();
      await page.locator('[data-support-messages]').getByText(widgetBody,{exact:true}).waitFor();
      const libraryBody = 'Библиотека ' + name + ' — дополнительное подробное сообщение из личного кабинета.';
      await page.locator('[data-support-input]').fill(libraryBody);
      await page.locator('[data-support-submit]').click();
      await page.locator('[data-support-messages]').getByText(libraryBody,{exact:true}).waitFor();
      await page.locator('[data-support-close]').click();
      assert.equal(new URL(page.url()).pathname, '/me/library');
      await page.goto(base + '/support');
      assert((await page.locator('#support-messages').innerText()).includes(libraryBody));
      assert((await page.locator('#support-messages').innerText()).includes(marker),'guest transcript survives login');
      assert(!(await page.locator('main').innerText()).includes('30 дней'));
      assert(!(await guest.cookies()).some(c => c.name === 'tor-dev-support'),'consumed capability cleared');
      const stranger = await other.newPage();
      await register(stranger,base,`support.${name}.other@example.test`,'Другой читатель ' + name);
      await stranger.goto(base + '/support');
      assert.equal(await stranger.locator('.admin-shell__nav').count(),0);
      assert(!(await stranger.locator('main').innerText()).includes(marker));
      assert.equal((await other.request.get(base + '/odmen/support')).status(),403);
      const operator = await admin.newPage();
      const email = `support.${name}.admin@example.test`;
      await register(operator,base,email,'Поддержка оператор ' + name);
      administrator(email);
      await operator.goto(base + '/odmen/support');
      assert.equal(await operator.locator('.admin-shell__nav [aria-current]').getAttribute('href'),'/odmen/users');
      await captureManualReview(operator, out, `support-admin-index-${name}.png`, { fullPage: true });
      await checkTraffic(admin, other, base, out, name, width);
      await operator.getByRole('link',{name:'Поддержка читатель ' + name,exact:true}).click();
      assert((await operator.locator('#support-messages').innerText()).includes(marker));
      assert.equal(await operator.locator('.admin-shell__nav [aria-current]').getAttribute('href'),'/odmen/users');
      const supportPath = new URL(operator.url()).pathname;
      const sidebar = operator.locator('.support-workspace > .mail-conversation-list');
      assert.equal(await sidebar.locator('[aria-current="page"]').getAttribute('href'),supportPath);
      assert.equal(await sidebar.isVisible(),width>1100);
      await messageDirection(operator,marker,false);
      await operator.getByRole('link',{name:'Все обращения',exact:true}).click();
      await operator.waitForURL(base+'/odmen/support');
      await operator.getByRole('link',{name:'Поддержка читатель ' + name,exact:true}).click();
      await operator.waitForURL(base+supportPath);
      assert(await operator.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
      await captureManualReview(operator, out, `support-admin-thread-${name}.png`, { fullPage: true });
      await operator.getByRole('button',{name:'Закрыть обращение',exact:true}).click();
      await operator.waitForURL(/\/odmen\/support\/\d+$/);
      assert((await operator.locator('[data-support-status]').innerText()).includes('закрыто'));
      assert.equal(await operator.locator('[data-admin-support-form]').count(),0);
      await operator.getByRole('button',{name:'Повторно открыть обращение',exact:true}).click();
      await operator.waitForURL(/\/odmen\/support\/\d+$/);
      assert((await operator.locator('[data-support-status]').innerText()).includes('открыто'));
      const attentionBefore = await (await operator.request.get(base + '/odmen/support?attention=true')).json();
      assert(attentionBefore.awaiting_reply >= 1);
      await operator.getByLabel('Ваше сообщение',{exact:true}).fill('Ответ поддержки ' + name);
      await operator.getByRole('button',{name:'Отправить сообщение',exact:true}).click();
      await operator.locator('#support-messages').getByText('Ответ поддержки ' + name,{exact:true}).waitFor();
      await operator.waitForURL(/\/odmen\/support\/\d+$/);
      await messageDirection(operator,'Ответ поддержки ' + name,true);
      const attentionAfter = await (await operator.request.get(base + '/odmen/support?attention=true')).json();
      assert.equal(attentionAfter.awaiting_reply,attentionBefore.awaiting_reply-1);
      await operator.waitForFunction(count => {
        const badges = [...document.querySelectorAll('[data-support-count]')];
        return badges.length === 2 && badges.every(b => count === 0
          ? b.hidden && b.textContent === ''
          : !b.hidden && b.textContent === String(count));
      }, attentionAfter.awaiting_reply);
      const noJs = await browser.newContext({javaScriptEnabled:false,storageState:await admin.storageState(),viewport:{width,height:900}});
      try {
        const plain = await noJs.newPage();
        await plain.goto(base+supportPath);
        assert.equal(await plain.locator('.support-workspace .mail-conversation-list [aria-current="page"]').getAttribute('href'),supportPath);
        await plain.getByLabel('Ваше сообщение',{exact:true}).fill('Ответ без JavaScript ' + name);
        await plain.getByRole('button',{name:'Отправить сообщение',exact:true}).press('Enter');
        await plain.locator('#support-messages').getByText('Ответ без JavaScript ' + name,{exact:true}).waitFor();
        await messageDirection(plain,'Ответ без JavaScript ' + name,true);
      } finally {await noJs.close();}
      await page.getByRole('link',{name:'Обновить переписку',exact:true}).click();
      assert((await page.locator('#support-messages').innerText()).includes('Ответ поддержки ' + name));
      await messageDirection(page,marker,true);
      await messageDirection(page,'Ответ поддержки ' + name,false);
      await messageDirection(page,'Ответ без JavaScript ' + name,false);
      assert.equal(await page.evaluate(() => window.supportXss),undefined);
      const sizes = await page.evaluate(() => [document.documentElement.scrollWidth,innerWidth]);
      assert(sizes[0] <= sizes[1] + 1);
      await captureManualReview(page, out, `support-${name}.png`, { fullPage: true });
      await require('./enot_reader_audit.cjs')(admin, base, out, name, width,
        width === 390 ? 844 : 900, [['/odmen/support/{id}',new URL(operator.url()).pathname]], 'existing-admin');
      console.log(`E-11/S050/S051 ${name}: guest -> login -> claim -> admin reply -> private history PASS`);
    } finally {await guest.close();await admin.close();await other.close();}
  }
};
