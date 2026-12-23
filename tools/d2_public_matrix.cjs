'use strict';
// D2-03: real disposable PostgreSQL/browser evidence, not mock HTML.
// Reuse the site-approved solo-owned BASIC book and existing sessions.
// No SQL fixture manipulation, payment, purchased right or production URL.
const assert = require('node:assert/strict');
const { reviewPrivateMatrix } = require('./ui_private_matrix.cjs');

async function get(page, url) {
  const response = await page.goto(url);
  assert.equal(response.status(), 200, 'public review GET failed');
}

async function submit(page, button, base, pathname, status = 303) {
  assert.equal(await button.count(), 1, 'unique native action required');
  const [response] = await Promise.all([
    page.waitForResponse(r => r.url() === base + pathname &&
      r.request().method() === 'POST'),
    button.click(),
  ]);
  assert.equal(response.status(), status, 'native action status: ' + pathname);
}

module.exports = async function publicReview({
  owner, reader, guest, base, out, viewport, width, bookId, teamId,
}) {
  if (process.env.GITHUB_ACTIONS !== 'true') return;
  assert.equal(base, 'http://127.0.0.1:3098');
  assert.match(String(bookId), /^[1-9][0-9]*$/);
  assert.match(String(teamId), /^[1-9][0-9]*$/);
  assert.ok(['desktop', 'mobile'].includes(viewport));
  const profile = '/users/' + encodeURIComponent('Автор ' + viewport);
  const teamBooks = '/me/teams/' + teamId + '/books';
  const publication = '/me/teams/' + teamId + '/publication';
  const teamCard = '[data-public-team="' + teamId + '"]';
  const project = '[data-public-team-project="' + bookId + '"]';
  const packageTitle = 'Пакет визуальной приёмки ' + viewport;
  const comment = 'Отзыв для визуальной проверки: <b>текст</b>.';
  let purchasePosts = 0;
  const track = request => {
    if (request.method() === 'POST' &&
        /^(?:\/api\/v1)?\/layers\/[1-9][0-9]*\/purchase$/.test(new URL(request.url()).pathname)) {
      purchasePosts++;
    }
  };
  for (const page of [owner, reader, guest]) page.on('request', track);
  try {
    await get(guest, base + profile);
    assert.equal(await guest.locator(teamCard).count(), 0, 'private Team published by default');
    await get(owner, base + teamBooks);
    await submit(owner, owner.getByRole('button', { name: 'Опубликовать название команды', exact: true }),
      base, publication);
    await get(guest, base + profile);
    assert.equal(await guest.locator(teamCard).count(), 1);
    assert.equal(await guest.locator(teamCard).locator(project).count(), 0,
      'publishing Team name must not publish book credit');
    await get(owner, base + teamBooks);
    const creditForm = owner.locator('form[action="' + publication + '"]').filter({
      has: owner.locator('input[name="book_id"][value="' + bookId + '"]'),
    });
    await submit(owner, creditForm.getByRole('button', { name: 'Разрешить публичную связь книги', exact: true }),
      base, publication);
    await get(guest, base + profile);
    assert.equal(await guest.locator(teamCard).locator(project).count(), 1);

    // Publish a real offer for a new disposable Layer using the native
    // composition review and explicit 30-day price confirmation.
    await get(owner, base + '/me/layers/new');
    const create = owner.locator('form[action="/me/layers/new"]');
    await create.locator('[name="title"]').fill(packageTitle);
    await submit(owner, create.locator('button[type="submit"]'), base, '/me/layers/new');
    await owner.waitForURL(/\/me\/layers\/[1-9][0-9]*\/books$/);
    const match = new URL(owner.url()).pathname.match(/^\/me\/layers\/([1-9][0-9]*)\/books$/);
    assert.ok(match);
    const layer = match[1];
    const books = '/me/layers/' + layer + '/books';
    const offerPath = '/me/layers/' + layer + '/offer';
    const publicPath = '/layers/' + layer;
    const feedbackPath = publicPath + '/feedback';
    const grid = owner.locator('form.package-grid-form');
    await grid.locator('input[name="chosen_' + bookId + '"]').check();
    await submit(owner, grid.locator('button[name="nav"][value="review"]'), base, books, 200);
    const review = owner.locator('dialog.package-review form');
    await review.locator('input[name="confirm_composition"]').check();
    await submit(owner, review.getByRole('button', { name: 'Подтвердить и сохранить' }), base, books);
    await get(owner, base + books);
    const offer = owner.locator('form[action="' + offerPath + '"]');
    await offer.locator('input[name="price_pc"]').fill('1,25');
    await offer.locator('select[name="term_kind"]').selectOption('prepaid_30d');
    await offer.locator('input[name="confirm_pricing"]').check();
    await submit(owner, offer.getByRole('button', { name: 'Опубликовать условия' }), base, offerPath);
    await get(owner, base + books);
    const tariff = owner.locator('.package-hero__copy > strong');
    assert.equal(await tariff.textContent(), '1,25 PC · 30 дней без автопродления');
    await get(guest, base + publicPath);
    assert.equal(await guest.locator('#layer-feedback').count(), 1);
    assert.equal(await guest.locator('#layer-feedback form').count(), 0);
    assert.ok(await guest.getByText('Оценок пока нет', { exact: true }).isVisible());

    await get(reader, base + publicPath);
    const rate = reader.getByRole('form', { name: 'Оценить пакет' });
    await rate.getByRole('radio', { name: '4 из 5', exact: true }).check();
    await submit(reader, rate.getByRole('button', { name: 'Сохранить оценку' }), base, feedbackPath);
    await get(reader, base + publicPath);
    assert.ok(await rate.getByRole('radio', { name: '4 из 5', exact: true }).isChecked());
    const commentForm = reader.getByRole('form', { name: 'Оставить комментарий' });
    await commentForm.getByLabel('Комментарий', { exact: true }).fill(comment);
    await submit(reader, commentForm.getByRole('button', { name: 'Отправить комментарий' }), base, feedbackPath);

    // Actual persisted rating/comment and filled creator profile from two
    // distinct authorization states, on the four critical widths and themes.
    for (const [page, role] of [[guest, 'guest'], [reader, 'reader']]) {
      await get(page, base + publicPath);
      await reviewPrivateMatrix(page, {
        surface: 'd2-package', variant: role, width, out, fullPage: true,
        check: async label => {
          const feedback = page.locator('#layer-feedback');
          assert.equal(await feedback.locator('[aria-label="Оценка пакета 4.00 из 5"]').count(), 1, label);
          const row = feedback.locator('.layer-feedback__comment');
          assert.equal(await row.count(), 1, label);
          assert.equal(await row.locator('p').textContent(), comment, label);
          assert.equal(await row.locator('p b, p script').count(), 0, label);
          assert.equal(await feedback.locator('form').count(), role === 'guest' ? 0 : 3, label);
          assert.equal(await feedback.getByRole('button', { name: 'Удалить комментарий' }).count(),
            role === 'guest' ? 0 : 1, label);
        },
      });
      await get(page, base + profile);
      await reviewPrivateMatrix(page, {
        surface: 'd2-profile', variant: role, width, out, fullPage: true,
        check: async label => {
          const card = page.locator('[data-profile-package="' + layer + '"]');
          assert.equal(await card.count(), 1, label);
          assert.equal(await card.locator('[aria-label="Оценка пакета 4.00 из 5"]').count(), 1, label);
          assert.ok(await card.getByText('1,25 PC', { exact: true }).isVisible(), label);
          assert.equal(await page.locator(teamCard).locator(project).count(), 1, label);
          assert.equal(await page.locator(teamCard + ' a[href^="/me/teams/"]').count(), 0, label);
        },
      });
    }
    await get(owner, base + publicPath);
    await submit(owner, owner.locator('#layer-feedback').getByRole('button', { name: 'Удалить комментарий' }),
      base, feedbackPath);
    await get(guest, base + publicPath);
    assert.equal(await guest.locator('.layer-feedback__comment').count(), 0, 'owner moderation not durable');

    // Hide only the disposable offer and Team before later shared CI
    // fixtures run. Existing financial rights are never created or removed.
    await get(owner, base + books);
    const metadata = owner.locator('form[action="/me/layers/' + layer + '/metadata"]');
    await owner.locator('details.package-section__edit > summary').click();
    await metadata.locator('select[name="status"]').selectOption('hidden');
    await submit(owner, metadata.getByRole('button', { name: 'Сохранить оформление' }),
      base, '/me/layers/' + layer + '/metadata');
    await get(owner, base + teamBooks);
    await submit(owner, owner.getByRole('button', { name: 'Скрыть название команды', exact: true }),
      base, publication);
    await get(guest, base + profile);
    assert.equal(await guest.locator(teamCard).count(), 0);
    assert.equal(await guest.locator('[data-profile-package="' + layer + '"]').count(), 0);
    assert.equal(purchasePosts, 0, 'visual acceptance must not submit a purchase');
    console.log('TOR_D2_PUBLIC_MATRIX ' + viewport + ' PASS');
  } finally {
    for (const page of [owner, reader, guest]) page.off('request', track);
  }
};
