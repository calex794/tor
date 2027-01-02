const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// Real Chromium + PostgreSQL, using the ordinary account routes.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const path = require('node:path');
const { assertPinnedPublicCsp } = require('./flow_csp_fixture.cjs');
const base = 'http://127.0.0.1:3098';
const password = 'DgTest26';
const nonce = Date.now();
const email = 'auth-dialog.' + nonce + '@example.test';
const handle = 'dialog_' + nonce;
const shots = process.env.TOR_READER_SHOTS;

// ENOT-UI-MOBILE-01: actual public header, with guest and real session markup.
async function assertMobileHeader(page, member, label) {
  const initial = page.viewportSize();
  for (const width of [320, 390, 640]) {
    await page.setViewportSize({width, height: 844});
    const header = page.locator('.site-header__inner');
    const metrics = await header.evaluate(node => {
      const rect = el => {
        const r = el.getBoundingClientRect();
        return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:r.width,height:r.height};
      };
      return {
        container: rect(node), logo: rect(node.querySelector('.site-logo')),
        menu: rect(node.querySelector('.site-mobile-menu__trigger')),
        auth: [...node.querySelector('.site-header__auth').children].map(rect)
          .filter(r => r.width > 0 && r.height > 0),
        viewport: innerWidth, overflow: node.scrollWidth - node.clientWidth,
      };
    });
    const m = label + '/' + width + ': ' + JSON.stringify(metrics);
    assert.ok(metrics.overflow <= 1, m + ' header overflows');
    assert.ok(metrics.logo.width >= 72 && metrics.menu.height >= 43.9, m + ' unusable logo/menu');
    assert.ok(metrics.logo.left - metrics.menu.right >= 11, m + ' menu and logo touch');
    assert.ok(metrics.auth.every(r =>
      (r.left - metrics.logo.right >= 11 || r.top - metrics.logo.bottom >= 11) &&
      r.left >= metrics.container.left - 1 && r.right <= metrics.container.right + 1),
      m + ' logo and controls touch or overflow');
    assert.ok(metrics.container.right <= metrics.viewport + 1, m + ' header outside viewport');
    // The shared header keeps a compact profile slot; full member actions
    // remain accessible in the native mobile disclosure.
    assert.equal(await page.locator('.site-header__auth .site-account-menu__trigger').isVisible(), member);
    assert.equal(await page.locator('.site-header__auth > a[href="/me/books"]').isVisible(), false);
    assert.equal(await page.locator('.site-header__auth > form[action="/logout"]').isVisible(), false);
    const trigger = page.locator('.site-mobile-menu__trigger');
    await trigger.click();
    assert.equal(await page.locator('.site-mobile-nav a[href="/me/books"]').isVisible(), member);
    assert.equal(await page.locator('.site-mobile-nav a[href="/me/books/new"]').count(), 0);
    assert.equal(await page.locator('.site-mobile-nav form[action="/logout"] button').isVisible(), member);
    assert.equal(await page.locator('.site-mobile-nav a[href="/login"]').isVisible(), !member);
    await trigger.click();
    assert.equal(await page.locator('.site-mobile-menu__panel').isVisible(), false);
    if (member) await assertAccountDropdown(page, label + '/' + width);
    console.log('TOR_UI_MOBILE_HEADER ' + m);
    if (manualVisualReviewEnabled() && (shots)) await page.screenshot({path: path.join(shots, 'mobile-header-' + label + '-' + width + '.png')});
  }
  await page.setViewportSize(initial);
}

async function assertAccountDropdown(page, label) {
  const trigger = page.locator('.site-account-menu__trigger');
  const menu = page.locator('#tor-account-menu');
  assert.equal(await trigger.count(), 1, label + ': single trigger');
  assert.equal(await menu.count(), 1, label + ': single menu');
  assert.ok(await menu.isHidden(), label + ': closed by default');
  await trigger.click();
  await menu.waitFor({state:'visible'});
  assert.equal(await menu.locator('a[href="/me/books/new"]').count(), 0);
  for (const href of ['/me', '/me/library', '/me/books', '/me/settings']) {
    assert.ok(await menu.locator('a[href="' + href + '"]').isVisible(), label + ': missing ' + href);
  }
  assert.ok(await menu.locator('form[method="post"][action="/logout"] button').isVisible());
  assert.equal(await menu.locator('input[name="csrf_token"]').count(), 1);
  const bounds = await menu.boundingBox();
  const button = await trigger.boundingBox();
  const viewport = page.viewportSize();
  assert.ok(bounds && button && bounds.x >= -1 && bounds.x + bounds.width <= viewport.width + 1 &&
    bounds.y >= -1 && bounds.y + bounds.height <= viewport.height + 1,
    label + ': popover outside viewport ' + JSON.stringify(bounds));
  assert.ok(Math.abs(bounds.x + bounds.width - (button.x + button.width)) <= 2,
    label + ': popover not aligned to trigger');
  const spacing = await menu.evaluate(node => {
    const panel = node.getBoundingClientRect();
    const textRects = Array.from(node.querySelectorAll('.site-account-menu__item'), item => {
      const range = document.createRange();
      range.selectNodeContents(item);
      return range.getBoundingClientRect();
    });
    return {
      rightGap: panel.right - Math.max(...textRects.map(rect => rect.right)),
      overflow: node.scrollWidth - node.clientWidth,
    };
  });
  // Allow the existing row/panel padding and a native vertical scrollbar,
  // but no large unused column beyond the longest menu label.
  assert.ok(spacing.rightGap >= 8 && spacing.rightGap <= 36 && spacing.overflow <= 1,
    label + ': account menu is not fitted to its labels ' + JSON.stringify(spacing));
  await page.keyboard.press('Escape');
  await menu.waitFor({state:'hidden'});
  await trigger.click();
  await menu.waitFor({state:'visible'});
  // A real click on the document's outside gutter, without following a link.
  await page.mouse.click(1, Math.max(1, Math.floor(bounds.y - 2)));
  await menu.waitFor({state:'hidden'});
  await trigger.focus();
  await page.keyboard.press('Enter');
  await menu.waitFor({state:'visible'});
  await page.keyboard.press('Escape');
  await menu.waitFor({state:'hidden'});
}

async function openDialog(page, mobile = false) {
  if (mobile) {
    await page.locator('.site-mobile-menu > summary').click();
    await page.locator('.site-mobile-nav a[href="/login"]').click();
  } else {
    await page.locator('.site-header__auth a[href="/login"]').click();
  }
  const dialog = page.locator('#tor-auth-dialog');
  await dialog.locator('form[action="/login"]').waitFor();
  assert.equal(await dialog.isVisible(), true);
  assert.equal(await dialog.locator('.auth-form--floating > .auth-float-field').count(), 2);
  const emptyPassword = await dialog.getByLabel('Пароль', {exact:true}).evaluate(input => {
    const label = input.nextElementSibling;
    const field = input.getBoundingClientRect();
    const text = label.getBoundingClientRect();
    return { position: getComputedStyle(label).position,
      offset: Math.abs((text.top + text.bottom - field.top - field.bottom) / 2) };
  });
  assert.equal(emptyPassword.position, 'absolute');
  assert.ok(emptyPassword.offset <= 2, 'modal label must stay inside the empty field');
  await require('./enot_typography_roles.cjs').assertHeadingRole(
    dialog.locator('.tor-auth-dialog__header h2'),['card'],mobile?'mobile/auth-dialog':'desktop/auth-dialog');
  assert.equal(await page.locator('.site-header a[href="/register"]').count(), 0);
  return dialog;
}

(async () => {
  const browser = await chromium.launch({ headless: true });
  try {
    const desktopContext = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const desktop = await desktopContext.newPage();
    // Chromium without the newer timeout helper must still use the modal.
    await desktop.addInitScript(() => {
      Object.defineProperty(AbortSignal, 'timeout', { value: undefined, configurable: true });
    });
    const destination = base + '/books/1?dialog-test=1#main';
    const bookResponse = await desktop.goto(destination);
    const integrity = await desktop.locator('script[src^="/assets/auth-dialog.js"]').getAttribute('integrity');
    assert.match(integrity, /^sha256-[A-Za-z0-9+/]{43}=$/);
    await assertPinnedPublicCsp(bookResponse, [integrity], 'guest book');
    assert.ok(bookResponse.headers()['content-security-policy'].includes("connect-src 'self';"));
    // A standalone form in another tab must remain usable after opening
    // and switching modal forms in this tab.
    const native = await desktopContext.newPage();
    await native.goto(base + '/login');
    const csrf = await native.locator('input[name="csrf_token"]').inputValue();
    const dialog = await openDialog(desktop);
    assert.ok(await dialog.locator('input[name="csrf_token"]').inputValue() === csrf,
      'opening modal invalidated an existing standalone CSRF token');
    await desktop.keyboard.press('Escape');
    await dialog.waitFor({ state: 'hidden' });
    assert.equal(desktop.url(), destination);

    // Hold the first GET until after dismissal/reopening. A stale canceled
    // request must not navigate away, replace the new form or show an error.
    let held = false;
    let release;
    let completed;
    const gate = new Promise(resolve => { release = resolve; });
    const released = new Promise(resolve => { completed = resolve; });
    const holdFirst = async route => {
      const request = route.request();
      if (!held && request.method() === 'GET' && request.headers()['x-tor-auth-dialog'] === '1') {
        held = true;
        await gate;
        try { await route.abort(); } catch (_) { /* already canceled by the client */ }
        finally { completed(); }
      } else {
        await route.continue();
      }
    };
    await desktop.route(base + '/login', holdFirst);
    try {
      const loading = desktop.waitForRequest(r =>
        r.url() === base + '/login' && r.method() === 'GET' &&
        r.headers()['x-tor-auth-dialog'] === '1');
      await desktop.locator('.site-header__auth a[href="/login"]').click();
      await loading;
      await dialog.getByRole('button', { name: 'Закрыть' }).click();
      await dialog.waitFor({ state: 'hidden' });
      await openDialog(desktop);
      assert.equal(desktop.url(), destination);
    } finally {
      release();
      if (held) await released;
      await desktop.unroute(base + '/login', holdFirst);
    }
    assert.equal(await dialog.locator('[data-auth-error]').isVisible(), false);
    assert.ok(await dialog.locator('input[name="csrf_token"]').inputValue() === csrf,
      'reopening modal invalidated an existing CSRF token');
    if (manualVisualReviewEnabled() && (shots)) await desktop.screenshot({ path: path.join(shots, 'auth-dialog-desktop.png') });
    await dialog.getByRole('button', { name: 'Регистрация', exact: true }).click();
    await dialog.locator('form[action="/register"]').waitFor();
    assert.ok(await dialog.locator('input[name="csrf_token"]').inputValue() === csrf,
      'switching modal forms invalidated an existing CSRF token');
    assert.ok((await desktop.context().cookies(base)).some(c =>
      c.name === 'tor-dev-csrf' && c.value === csrf), 'CSRF cookie changed across tabs');
    await native.close();
    assert.equal(await dialog.locator('[name="display_name"]').count(), 0);
    assert.equal(await dialog.locator('input[required]').count(), 3);
    await dialog.getByLabel('Электронная почта').fill(email);
    await dialog.getByLabel('Пароль (8–128 символов)').fill('short');
    await dialog.getByLabel('Повторите пароль', { exact: true }).fill(await dialog.getByLabel('Пароль (8–128 символов)', { exact: true }).inputValue());
    const weak = desktop.waitForResponse(r => r.url() === base + '/register' && r.request().method() === 'POST');
    await dialog.getByRole('button', { name: 'Создать учётную запись' }).click();
    assert.equal((await weak).status(), 400);
    await dialog.locator('[data-auth-error]').waitFor({ state: 'visible' });
    assert.equal(desktop.url(), destination);
    assert.equal(await dialog.getByLabel('Электронная почта').inputValue(), email);
    assert.equal(await dialog.getByLabel('Пароль (8–128 символов)').inputValue(), '');
    assert.equal(await dialog.getByLabel('Повторите пароль', { exact: true }).inputValue(), '');
    await dialog.getByLabel('Пароль (8–128 символов)').fill(password);
    await dialog.getByLabel('Повторите пароль', { exact: true }).fill('DgTest27');
    const mismatch = desktop.waitForResponse(r => r.url() === base + '/register' && r.request().method() === 'POST');
    await dialog.getByRole('button', { name: 'Создать учётную запись' }).click();
    assert.equal((await mismatch).status(), 400);
    await dialog.locator('[data-auth-error]').waitFor({ state: 'visible' });
    assert.equal(await dialog.locator('[data-auth-error]').innerText(), 'Пароли не совпадают');
    assert.equal(await dialog.getByLabel('Пароль (8–128 символов)').inputValue(), '');
    assert.equal(await dialog.getByLabel('Повторите пароль', { exact: true }).inputValue(), '');
    await dialog.getByLabel('Пароль (8–128 символов)').fill(password);
    await dialog.getByLabel('Повторите пароль', { exact: true }).fill(await dialog.getByLabel('Пароль (8–128 символов)', { exact: true }).inputValue());
    const registration = desktop.waitForResponse(r => r.url() === base + '/register' && r.request().method() === 'POST');
    await dialog.getByRole('button', { name: 'Создать учётную запись' }).click();
    assert.equal((await registration).status(), 204);
    // BOOK-V14 uses the same script-free native account dropdown.
    await desktop.locator('.book-v14-account .site-account-menu__trigger').waitFor({state:'visible'});
    await assertAccountDropdown(desktop, 'signed book desktop');
    assert.equal(desktop.url(), destination);
    assert.equal(await desktop.locator('#tor-auth-dialog').count(), 0);
    const signedBook = await desktop.reload();
    await assertPinnedPublicCsp(signedBook, [], 'signed-in book');
    const profile = await (await desktop.request.get(base + '/api/v1/me')).json();
    assert.equal(profile.handle, null);
    const claimed = await desktop.request.patch(base + '/api/v1/me', {
      headers: { Origin: base },
      data: { handle, expected_revision: profile.revision, csrf_token: profile.csrf_token },
    });
    assert.equal(claimed.status(), 200);
    await desktopContext.close();

    const paywall = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    const locked = base + '/reader/103#main';
    const lockedResponse = await paywall.goto(locked);
    assert.ok(lockedResponse.headers()['content-security-policy'].includes("script-src '" + integrity + "';"));
    await paywall.locator('.reader-access-page a[href="/login"]').click();
    const paywallDialog = paywall.locator('#tor-auth-dialog');
    await paywallDialog.locator('form[action="/login"]').waitFor();
    assert.equal(paywall.url(), locked);
    assert.ok(!(await paywall.content()).includes('PRIVATE-PAID-MARKER'));
    await paywallDialog.getByLabel('Логин или электронная почта', { exact: true }).fill(handle.toUpperCase());
    await paywallDialog.getByLabel('Пароль', { exact: true }).fill(password);
    const lockedLogin = paywall.waitForResponse(r => r.url() === base + '/login' && r.request().method() === 'POST');
    await paywallDialog.getByRole('button', { name: 'Войти', exact: true }).click();
    assert.equal((await lockedLogin).status(), 204);
    await paywall.locator('.site-account-menu__trigger').waitFor();
    await assertAccountDropdown(paywall, 'signed paywall');
    assert.equal(paywall.url(), locked);
    assert.ok(!(await paywall.content()).includes('PRIVATE-PAID-MARKER'));
    const signedLocked = await paywall.reload();
    assert.ok(signedLocked.headers()['content-security-policy'].includes("script-src 'none'"));
    assert.equal(await paywall.locator('#tor-auth-dialog').count(), 0);
    await paywall.close();

    const mobile = await browser.newPage({ viewport: { width: 390, height: 844 } });
    await mobile.goto(base + '/');
    await assertMobileHeader(mobile, false, 'guest');
    const reader = base + '/reader/101?dialog-test=1#main';
    await mobile.goto(reader);
    assert.equal(await mobile.locator('.site-mobile-menu').count(), 0,
      'standalone reader must not restore global navigation');
    await mobile.locator('.reader-chapter-comments__login a').click();
    const login = mobile.locator('#tor-auth-dialog');
    await login.locator('form[action="/login"]').waitFor({state:'visible'});
    const dimensions = await login.evaluate(node => {
      const bounds = node.getBoundingClientRect();
      return { width: bounds.width, height: bounds.height, viewport: innerWidth, screen: innerHeight };
    });
    assert.ok(dimensions.width <= dimensions.viewport && dimensions.height <= dimensions.screen);
    if (manualVisualReviewEnabled() && (shots)) await mobile.screenshot({ path: path.join(shots, 'auth-dialog-mobile.png') });
    await login.getByLabel('Логин или электронная почта', { exact: true }).fill(email);
    await login.getByLabel('Пароль', { exact: true }).fill('wrong-password');
    const bad = mobile.waitForResponse(r => r.url() === base + '/login' && r.request().method() === 'POST');
    await login.getByRole('button', { name: 'Войти', exact: true }).click();
    assert.equal((await bad).status(), 401);
    await login.locator('[data-auth-error]').waitFor({ state: 'visible' });
    assert.equal(mobile.url(), reader);
    await login.getByLabel('Пароль', { exact: true }).fill(password);
    const signedIn = mobile.waitForResponse(r => r.url() === base + '/login' && r.request().method() === 'POST');
    await login.getByRole('button', { name: 'Войти', exact: true }).click();
    assert.equal((await signedIn).status(), 204);
    const compose = mobile.locator('.reader-comment-compose');
    const comment = compose.locator('[data-chapter-comment-form]').filter({
      has: mobile.getByText('Комментарий к главе', { exact: true })
    });
    await comment.waitFor({state:'attached'});
    const field = comment.locator('textarea');
    const submit = comment.locator('button[type=submit]');
    assert(await field.isVisible() && await submit.isHidden(),
      'reader must offer one direct compact comment field after login');
    await field.click();
    assert(await submit.isVisible(), 'focusing the comment field must reveal send');
    assert.equal(mobile.url(), reader);
    assert.equal(await mobile.locator('#tor-auth-dialog').count(), 0);
    await mobile.goto(base + '/');
    await assertMobileHeader(mobile, true, 'member');
    await mobile.close();

    const noJs = await browser.newPage({ javaScriptEnabled: false, viewport: { width: 1440, height: 900 } });
    await noJs.goto(base + '/');
    await noJs.locator('.site-header__auth a[href="/login"]').click();
    await noJs.waitForURL('**/login');
    await noJs.locator('form[action="/login"]').waitFor();
    await noJs.getByRole('link', { name: 'Зарегистрироваться', exact: true }).click();
    await noJs.waitForURL('**/register');
    await noJs.locator('form[action="/register"]').waitFor();

    // Native navigation must remain usable without the dialog script.
    // A real claimed handle resolves the same account and the server alone
    // enforces the allowlisted return destination.
    await noJs.goto(base + '/me/library');
    await noJs.waitForURL(base + '/login?next=/me/library');
    const nativeForm = noJs.locator('form[action="/login"]');
    assert.equal(await nativeForm.locator('[name="next"]').inputValue(), '/me/library');
    await nativeForm.getByLabel('Логин или электронная почта', { exact: true }).fill(handle.toUpperCase());
    await nativeForm.getByLabel('Пароль', { exact: true }).fill(password);
    await Promise.all([
      noJs.waitForURL(base + '/me/library'),
      nativeForm.getByRole('button', { name: 'Войти', exact: true }).click(),
    ]);
    await noJs.locator('.site-account-menu__trigger').waitFor();
    await assertAccountDropdown(noJs, 'private library without JS');
    const nativeProfile = await noJs.request.get(base + '/api/v1/me');
    assert.equal(nativeProfile.status(), 200);
    assert.equal((await nativeProfile.json()).handle, handle);
    await require('./native_account_forms.cjs')(noJs, base, password, nonce, email);
    await noJs.close();
    console.log('TOR_AUTH_DIALOG_BROWSER_OK');
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
