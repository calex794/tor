'use strict';
const assert = require('node:assert/strict');

// A real native submit, including the browser's choice of method and encoding.
// Never print submitted values, tokens or credential-bearing URLs on failure.
async function submit(page, action, fields, status, scope = page) {
  const url = new URL(action, page.url()).href;
  const form = scope.locator('form[action="' + action + '"]');
  assert.equal(await form.getAttribute('method'), 'post');
  assert.equal(await form.locator('[formmethod],[formaction]').count(), 0);
  const csrf = await form.locator('input[type=hidden][name=csrf_token]').inputValue();
  assert.ok(csrf.length > 0);
  for (const [name, value] of Object.entries(fields)) {
    await form.locator('[name="' + name + '"]').fill(value);
  }
  const [response] = await Promise.all([
    page.waitForResponse(r => r.request().isNavigationRequest() && r.url() === url),
    form.locator('button[type=submit]').click(),
  ]);
  assert.equal(response.status(), status, action);
  const request = response.request();
  assert.equal(request.method(), 'POST');
  const body = new URLSearchParams(request.postData());
  assert.ok(body.get('csrf_token') === csrf);
  for (const [name, value] of Object.entries(fields)) assert.ok(body.get(name) === value);
  await page.waitForLoadState('domcontentloaded');
  const destination = new URL(page.url());
  const expectedTab = {'/me/notification-settings':'notifications','/me/security/sessions':'security'}[action];
  if (expectedTab) {
    assert.equal(destination.pathname, '/me/settings');
    assert.equal(destination.search, '?tab='+expectedTab);
  } else {
    assert.ok(!destination.search, 'unexpected query on ' + action);
  }
}

module.exports = async function checkNativeAccount(page, base, password, nonce, originalEmail) {
  const open = async path => assert.equal((await page.goto(base + path)).status(), 200);
  const me = async () => (await page.request.get(base + '/api/v1/me')).status();
  await open('/me/settings');
  const name = 'Читатель ' + nonce;
  await submit(page, '/me/settings', { display_name: name }, 303,
    page.locator('section.book-section-card').filter({ has: page.locator('#profile-name') }));
  assert.equal(await page.locator('#profile-name').inputValue(), name);

  await open('/me/notification-settings');
  const daily = page.locator('[name=delivery_mode][value=daily_digest]');
  await daily.check();
  await submit(page, '/me/notification-settings', {}, 303);
  assert.ok(await daily.isChecked());

  // The dialog, paywall and mobile logins left other real sessions alive.
  await open('/me/security/sessions');
  const sessions = page.locator('.security-sessions__item');
  assert.ok(await sessions.count() > 1);
  await submit(page, '/me/security/sessions', { current_password: password }, 303,
    page.locator('section[aria-label="Завершение остальных сеансов"]'));
  assert.equal(await sessions.count(), 1);
  assert.equal(await me(), 200);

  await open('/me/settings/password');
  const next = password + 'Changed';
  await submit(page, '/me/settings/password', {
    current_password: password, new_password: next, confirm_password: next,
  }, 303);
  assert.equal(await me(), 200);
  await page.locator('.site-account-menu__trigger').click();
  await submit(page, '/logout', {}, 303, page.locator('#tor-account-menu'));
  assert.equal(await me(), 401);

  await submit(page, '/login', { email: originalEmail, password: next }, 303);
  assert.equal(await me(), 200);
  await page.locator('.site-account-menu__trigger').click();
  await submit(page, '/logout', {}, 303, page.locator('#tor-account-menu'));
  assert.equal(await me(), 401);

  const token = 'A'.repeat(43);
  await open('/confirm-email');
  assert.equal(await page.locator('[name=mode]').inputValue(), 'manual');
  await submit(page, '/confirm-email', { token }, 422);
  await open('/forgot-password');
  const disabled = await page.locator('form[action="/forgot-password"] button').isDisabled();
  await open('/reset-password');
  await submit(page, '/reset-password', {
    token, new_password: next, confirm_password: next,
  }, disabled ? 503 : 422);
  assert.equal(await me(), 401);

  await open('/register');
  const email = 'native.' + nonce + '@example.test';
  await submit(page, '/register', { email, password, confirm_password: next }, 400);
  assert.ok(!(await page.locator('[name=password]').inputValue()));
  assert.ok(!(await page.locator('[name=confirm_password]').inputValue()));
  await submit(page, '/register', { email, password, confirm_password: password }, 303);
  assert.equal(await me(), 200);
};

// Runs in the separate cover/account job with its isolated sendmail mailbox.
module.exports.checkRecovery = async function checkRecovery(browser, base, email, resetCode, proof) {
  assert.equal(base, 'http://127.0.0.1:3098');
  assert.ok(process.env.TOR_RESET_TEST_MAIL_DIR && email.endsWith('@example.invalid'));
  const { randomBytes } = require('node:crypto');
  const password = randomBytes(24).toString('hex');
  const next = randomBytes(24).toString('hex');
  const page = await browser.newPage({ javaScriptEnabled: false });
  const secrets = [password, next];
  let leaked = false;
  page.on('request', request => {
    const referer = request.headers().referer || '';
    if (secrets.some(value => request.url().includes(value) || referer.includes(value))) leaked = true;
  });
  try {
    await page.goto(base + '/register');
    await submit(page, '/register', { email, password, confirm_password: password }, 303);
    const token = proof.seed(email);
    secrets.push(token);
    await page.goto(base + '/confirm-email');
    assert.equal(await page.locator('[name=mode]').inputValue(), 'manual');
    await submit(page, '/confirm-email', { token }, 200);
    assert.equal(proof.ownership(email), 'verified');
    await page.goto(base + '/forgot-password');
    await submit(page, '/forgot-password', { email }, 200);
    const code = await resetCode(email);
    secrets.push(code);
    const fields = { token: code, new_password: next, confirm_password: next };
    await page.goto(base + '/reset-password');
    await submit(page, '/reset-password', fields, 303);
    assert.equal((await page.request.get(base + '/api/v1/me')).status(), 401);
    await page.goto(base + '/reset-password');
    await submit(page, '/reset-password', fields, 422);
    await page.goto(base + '/login');
    await submit(page, '/login', { email, password: next }, 303);
    assert.equal((await page.request.get(base + '/api/v1/me')).status(), 200);
    assert.ok(!leaked, 'a password or proof appeared in a URL or Referer');
  } finally {
    await page.close();
  }
};
