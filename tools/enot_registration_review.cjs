'use strict';
const assert = require('node:assert/strict');
const { registerStaff, rejectAndResubmitRegistration } = require('./br060_archive_browser_pg.cjs');

const base = 'http://127.0.0.1:3098';

function supportTranscript(book) {
  const question = 'Книга ' + book + '. Где уточнить состояние работы после отказа в регистрации и как отправить книгу на повторную проверку?';
  assert(Array.from(question.replace(/\s/gu, '')).length >= 50, 'support fixture must meet requester minimum');
  const answer = 'Откройте настройки книги ' + book + ' и укажите состояние работы.';
  return { question, answer };
}

async function askSupport(owner, reviewer, admin, book, viewport) {
  const { question, answer } = supportTranscript(book);
  const supportLink = owner.getByRole('link', { name: 'напишите в поддержку', exact: true });
  assert((await supportLink.locator('..').innerText()).includes('номер книги ' + book));
  await supportLink.press('Enter');
  await owner.waitForURL(base + '/support');
  await owner.getByLabel('Ваше сообщение', { exact: true }).fill(question);
  await owner.getByRole('button', { name: 'Отправить сообщение', exact: true }).click();
  await owner.locator('#support-messages').getByText(question, { exact: true }).waitFor();

  assert.equal((await admin.goto(base + '/odmen/support')).status(), 200);
  await admin.getByRole('link', { name: 'Автор ' + viewport, exact: true }).click();
  await admin.waitForURL(/\/odmen\/support\/\d+$/);
  assert.equal(await admin.locator('#support-messages').getByText(question, { exact: true }).count(), 1);
  assert.equal((await reviewer.request.get(admin.url())).status(), 403);
  assert.equal((await owner.request.get(admin.url())).status(), 403);
  await admin.getByLabel('Ваше сообщение', { exact: true }).fill(answer);
  await admin.getByRole('button', { name: 'Отправить сообщение', exact: true }).press('Enter');
  await admin.locator('#support-messages').getByText(answer, { exact: true }).waitFor();
  await owner.getByRole('link', { name: 'Обновить переписку', exact: true }).click();
  await owner.locator('#support-messages').getByText(answer, { exact: true }).waitFor();
  assert.equal((await owner.request.get(base + '/books/' + book)).status(), 404,
    'a support reply must not publish the book');
}

async function reviewWithSupport(browser, owner, book, viewport) {
  assert.match(book, /^[1-9]\d{0,18}$/);
  assert.equal(new URL(owner.url()).origin, base);
  const options = { viewport: owner.viewportSize(), serviceWorkers: 'block' };
  const moderatorContext = await browser.newContext(options);
  const adminContext = await browser.newContext(options);
  try {
    const reviewer = await moderatorContext.newPage();
    const admin = await adminContext.newPage();
    await registerStaff(reviewer, 'moderator');
    await registerStaff(admin, 'administrator');
    await rejectAndResubmitRegistration(owner, reviewer, book, () =>
      askSupport(owner, reviewer, admin, book, viewport));
    // Keep only the ephemeral staff sessions in memory until the restart check.
    return {
      moderator: await moderatorContext.cookies(base),
      admin: await adminContext.cookies(base),
      thread: new URL(admin.url()).pathname,
    };
  } finally {
    await adminContext.close();
    await moderatorContext.close();
  }
}

module.exports = { reviewWithSupport, supportTranscript };
