// Real compact owner-list geometry and frozen selection payloads.
const assert = require('node:assert/strict');

async function cardGeometry(row) {
  return row.evaluate(card => {
    const origin = card.getBoundingClientRect();
    const rect = node => {
      const r = node.getBoundingClientRect();
      return { x:r.left-origin.left, y:r.top-origin.top, w:r.width, h:r.height,
        right:r.right-origin.left, bottom:r.bottom-origin.top };
    };
    const q = s => card.querySelector(s);
    return {
      card: rect(card), cover: rect(q('.book-mini-card__cover')),
      heading: rect(q('.owner-book-heading')), meta: rect(q('.owner-book-meta')),
      bottom: rect(q('.owner-book-bottom')),
      primary: [...card.querySelectorAll('.owner-book-quick-actions > a, .owner-book-statistics')].map(rect),
    };
  });
}

async function assertOwnerBookCards(page, width) {
  const list = page.locator('[data-owner-list]');
  if (await list.count()) {
    const token = await list.getAttribute('data-snapshot');
    const number = await list.getAttribute('data-page');
    await page.waitForURL(url => url.searchParams.get('snapshot') === token
      && url.searchParams.get('page') === number);
    assert.equal(await list.locator('input[name="q"]').count(), 1);
    assert.deepEqual(await list.locator('select[name="role"] option').evaluateAll(nodes=>nodes.map(n=>n.value)),
      ['all','owner','translator','moderator']);
    assert.equal(await page.locator('.ui-page-header .owner-book-total').count(), 1);
    assert.equal(await page.locator('#my-layers-heading').count(), 0);
  }
  const selection=page.locator('[data-owner-selection]');
  if (await selection.count()) {
    const boxes=selection.locator('[data-owner-select-id]');
    const bar=selection.locator('[data-owner-selection-bar]');
    const clear=selection.locator('[data-owner-clear]');
    if (await bar.isVisible()) await clear.click();
    const forms=[bar.locator('[data-owner-bulk]'),bar.locator('[data-owner-team]'),bar.locator('[data-owner-opening]')];
    if (await boxes.count()) {
      assert(await boxes.first().isVisible(), 'owner selection asset blocked or not initialized');
      await boxes.first().check();
      assert(await bar.isVisible(), 'selected book must reveal bulk controls');
      for (const form of forms) {
        assert.equal(await form.locator('input[name="mode"]').inputValue(),'explicit');
        assert.equal(await form.locator('input[name="ids"]').inputValue(),
          await boxes.first().getAttribute('data-owner-select-id'));
      }
    } else {
      assert(await selection.locator('[data-owner-select-page]').isDisabled());
      await selection.locator('[data-owner-select-all]').click();
      assert(await bar.isVisible(), 'all eligible owners can be selected from a participant-only page');
    }
    const operation=bar.locator('select[name="enabled"]');
    const cadence=bar.locator('[data-owner-cadence]');
    assert(await cadence.isHidden(), 'toggle must not submit cadence fields');
    await operation.selectOption('cadence');
    assert(await cadence.isVisible(), 'cadence action must reveal fields');
    assert(await cadence.locator('[name="interval_days"]').isEnabled());
    await operation.selectOption('0');
    assert(await cadence.isHidden());
    assert(await cadence.locator('[name="interval_days"]').isDisabled());
    await operation.selectOption('1');
    // Even a single eligible owner selected explicitly must exercise all_except.
    await clear.click();
    await selection.locator('[data-owner-select-all]').click();
    for (const form of forms) {
      assert.equal(await form.locator('input[name="mode"]').inputValue(),'all_except');
      assert.equal(await form.locator('input[name="ids"]').inputValue(),'');
    }
    await clear.click();
    assert(await bar.isHidden(), 'clear must hide bulk actions');
  }
  for (const row of await page.locator('.author-workspace__book').all()) {
    const id = await row.getAttribute('data-book-id');
    const role = await row.getAttribute('data-book-role');
    assert(['owner','translator','moderator'].includes(role), 'unverified card role');
    const actions = await row.locator('.owner-book-quick-actions > a, .owner-book-statistics').evaluateAll(nodes =>
      nodes.map(a => a.getAttribute('href')));
    const full = ['/me/books/'+id+'/chapters/new', '/me/books/'+id+'/chapters/import',
      '/me/books/'+id+'/settings', '/books/'+id+'/stats/reading?days=7'];
    if (role === 'owner') {
      assert(actions.length===4 || actions.length===2, 'unexpected owner action count');
      assert.deepEqual(actions, actions.length===4 ? full : full.slice(2));
      assert.equal(await row.locator('.owner-book-queue').getAttribute('href'), '/me/books/'+id+'/settings/delayed-publication');
    } else {
      assert.deepEqual(actions, ['/books/'+id+'/stats']);
      assert.equal(await row.locator('[data-owner-select-id],.owner-cover-action').count(),0);
      assert.equal(await row.locator('.owner-book-queue').getAttribute('href'),null);
    }
    assert.equal(await row.locator('.author-workspace__more').count(),0);
    const cover = row.locator('.book-mini-card__cover');
    assert.equal(await cover.count(), 1, 'one cover per card');
    if (await cover.locator('img').count() === 0) {
      assert.equal(await cover.getAttribute('aria-label'), role==='owner' ? 'Нет обложки' : 'Обложка недоступна');
      if (role==='owner') assert.equal(await cover.locator('svg').count(), 1);
      assert.equal((await cover.textContent()).trim(), 'Обложка');
    }
    const metricOrder = await row.locator('.owner-book-meta').evaluate(node =>
      [...node.children].map(child => [...child.classList].find(name =>
        name === 'owner-book-queue' || name.startsWith('owner-metric-'))));
    assert.deepEqual(metricOrder, [
      'owner-metric-chapters', 'owner-metric-paid', 'owner-book-queue',
      'owner-metric-rating', 'owner-metric-thanks', 'owner-metric-quality'
    ]);
    assert.equal(await row.locator('.owner-book-bottom .owner-book-daily-views').count(),1);
    const incomeCount = await row.locator('.owner-book-bottom .owner-book-income').count();
    if (role==='owner') assert.equal(incomeCount,1);
    else assert(incomeCount<=1);
    const geometry = await cardGeometry(row);
    const target = width <= 620 ? 44 : 24;
    const coverWidth = width <= 620 ? 64 : 94;
    assert(Math.abs(geometry.cover.w-coverWidth)<=1, 'cover width: '+geometry.cover.w);
    assert(Math.abs(geometry.cover.h/geometry.cover.w-1.5)<.05, 'cover ratio');
    assert(geometry.primary.every(r=>r.h>=target-1), 'action target too small');
    assert(geometry.primary.every(r=>r.right<=geometry.card.right+1 && r.x>=0), 'action outside card');
    assert(geometry.bottom.bottom<=geometry.card.bottom+1, 'bottom outside card');
    if (width>620 && geometry.card.w>=560 && geometry.heading.h<=48) {
      assert(geometry.card.h<=190, 'compact desktop card unexpectedly tall: '+geometry.card.h);
    }
  }
  assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),
    'owner list overflow at '+width+'px');
}
module.exports = { assertOwnerBookCards };
