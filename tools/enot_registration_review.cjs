'use strict';
const assert = require('node:assert/strict');
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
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
  assert.equal((await reviewer.request.get(base + '/books/' + book)).status(), 404,
    'a support reply must not publish the book');
  assert.equal((await owner.request.get(base + '/books/' + book)).status(), 200);
}

async function verifyCreationPermission(owner, admin, book, viewport) {
  const name = 'Автор ' + viewport;
  const lookup = base + '/odmen/users?q=' + encodeURIComponent(name);
  assert.equal((await admin.goto(lookup)).status(), 200);
  const grant = admin.getByLabel('Разрешить создание книг', { exact: true });
  assert.equal(await grant.count(), 1);
  assert.ok(await grant.evaluate(input => {
    const row = input.closest('label.ui-check-row');
    const caption = row?.querySelector('span');
    if (!caption) return false;
    const rect = input.getBoundingClientRect(), label = caption.getBoundingClientRect();
    const box = row.getBoundingClientRect();
    return box.height >= 44 && rect.width >= 16 && rect.width <= 22 &&
      rect.height >= 16 && rect.height <= 22 && rect.right + 4 <= label.left &&
      label.right <= box.right + 1 &&
      Math.abs((rect.top + rect.bottom) - (label.top + label.bottom)) <= 4;
  }), 'permission checkbox must sit beside its caption');
  assert.equal(await grant.isChecked(), true);
  assert.equal((await owner.request.get(lookup)).status(), 403);
  const filename = 'book-creation-permission-' + viewport + '.png';
  await require('./ui_shell_audit.cjs').measureRegisteredCapture(admin, filename);
  if (manualVisualReviewEnabled()) await admin.screenshot({
    path: require('node:path').join(process.env.TOR_AUTHOR_SHOTS || 'author-chapter-shots', filename),
    fullPage: false, animations: 'disabled',
  });
  await grant.uncheck();
  await admin.getByRole('button', { name: 'Сохранить', exact: true }).click();
  await admin.waitForURL(/\/odmen\/users\?q=\d+$/);
  assert.equal(await grant.isChecked(), false);
  assert.equal((await owner.request.get(base + '/me/books/new')).status(), 403);
  assert.equal((await owner.request.get(base + '/me/books/' + book)).status(), 200);
  await grant.check();
  await Promise.all([
    admin.waitForNavigation(),
    admin.getByRole('button', { name: 'Сохранить', exact: true }).click(),
  ]);
  assert.equal(await grant.isChecked(), true);
  assert.equal((await owner.request.get(base + '/me/books/new')).status(), 200);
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
    await verifyCreationPermission(owner, admin, book, viewport);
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
