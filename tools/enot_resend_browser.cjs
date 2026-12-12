'use strict';
// The session and both proof values are disposable and travel only on stdin.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const { chromium } = require('playwright');
const { linkFromMail } = require('./email_confirmation_browser.cjs');
const { enabled } = require('./enot_special_get_audit.cjs');

const origin = 'http://127.0.0.1:3098';
const resend = '/me/email-confirmation/resend';
const status = '#account-email-status';

async function requestReplacement(page, expired) {
  await linkFromMail(page, origin, expired, 422);
  const recovery = page.locator('#email-confirm-help a[href="/me#account-email-status"]');
  await recovery.focus();
  await recovery.press('Enter');
  await page.waitForURL(origin + '/me' + status);
  const button = page.getByRole('button', { name: 'Отправить письмо повторно' });
  const [submitted] = await Promise.all([
    page.waitForResponse(r => r.url() === origin + resend && r.request().method() === 'POST'),
    button.press('Enter'),
  ]);
  assert.equal(submitted.status(), 303);
  await page.getByText('Запрос принят. Отправка ещё не подтверждена.', { exact: false }).waitFor();
  assert.equal(await page.locator('form[action="' + resend + '"]').count(), 0);
  await page.reload();
  assert.match(await page.locator(status).innerText(), /Запрос принят/);
}

async function confirmOnAnotherDevice(browser, owner, proof) {
  const guest = await browser.newContext({ viewport: { width: 390, height: 844 }, serviceWorkers: 'block' });
  try {
    const page = await guest.newPage();
    page.setDefaultTimeout(10000);
    await linkFromMail(page, origin, proof, 401);
    const [reply] = await Promise.all([
      page.waitForResponse(r => r.url() === origin + '/confirm-email' && r.request().method() === 'POST'),
      page.getByRole('button', { name: 'Подтвердить почту' }).click(),
    ]);
    assert.equal(reply.status(), 200);
    assert.equal(new URLSearchParams(reply.request().postData()).get('mode'), 'manual');
    assert(!reply.headers()['set-cookie']);
    await page.getByText('Адрес электронной почты подтверждён.', { exact: true }).waitFor();
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
    assert.equal((await guest.request.get(origin + '/api/v1/me')).status(), 401);
    await owner.goto(origin + '/me');
    assert.equal(await owner.locator(status).innerText(), 'Электронная почта подтверждена.');
    assert.equal(await owner.locator('form[action="' + resend + '"]').count(), 0);
  } finally {
    await guest.close();
  }
}

async function main() {
  assert(enabled());
  const [phase, session, proof] = JSON.parse(fs.readFileSync(0, 'utf8'));
  assert(['request', 'confirm'].includes(phase));
  const browser = await chromium.launch({ headless: true });
  try {
    const owner = await browser.newContext({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' });
    await owner.addCookies([{ name: 'tor-dev-session', value: session, url: origin, httpOnly: true, sameSite: 'Strict' }]);
    const page = await owner.newPage();
    page.setDefaultTimeout(10000);
    if (phase === 'request') await requestReplacement(page, proof);
    else await confirmOnAnotherDevice(browser, page, proof);
  } finally {
    await browser.close();
  }
}

// Playwright errors can include the proof fragment or form fields.
main().catch(() => { process.exitCode = 1; });
