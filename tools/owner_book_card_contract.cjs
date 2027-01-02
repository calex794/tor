// Real owner-list geometry, including the native disclosure's open state.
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
      bottom: rect(q('.owner-book-bottom')), summary: rect(q('details > summary')),
      primary: [...card.querySelectorAll('.owner-book-quick-actions > a')].map(rect),
      extra: [...card.querySelectorAll('.owner-book-secondary-actions > a')].map(rect),
    };
  });
}

async function assertOwnerBookCards(page, width) {
  const selection=page.locator('[data-owner-selection]');
  if (await selection.count()) {
    const boxes=selection.locator('[data-owner-select-id]');
    const bar=selection.locator('[data-owner-selection-bar]');
    const clear=selection.locator('[data-owner-clear]');
    if (await bar.isVisible()) await clear.click();
    assert(await boxes.first().isVisible(), 'owner selection asset blocked or not initialized');
    await boxes.first().check();
    assert(await bar.isVisible(), 'selected book must reveal bulk controls');
    const forms=[bar.locator('[data-owner-bulk]'),bar.locator('[data-owner-team]'),bar.locator('[data-owner-opening]')];
    for (const form of forms) {
      assert.equal(await form.locator('input[name="mode"]').inputValue(),'explicit');
      assert.equal(await form.locator('input[name="ids"]').inputValue(),
        await boxes.first().getAttribute('data-owner-select-id'));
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
    await selection.locator('[data-owner-select-all]').click();
    for (const form of forms) {
      assert.equal(await form.locator('input[name="mode"]').inputValue(),'all_except');
      assert.equal(await form.locator('input[name="ids"]').inputValue(),'');
    }
    await clear.click();
    assert(await bar.isHidden(), 'clear must hide bulk actions');
  }
  for (const row of await page.locator('.author-workspace__book').all()) {
    const id = (await row.locator('.author-book-link').getAttribute('href')).split('/').pop();
    const primary = ['/me/books/'+id+'/chapters/new', '/me/books/'+id+'/chapters/import',
      '/me/books/'+id+'/settings', '/books/'+id+'/stats/reading?days=7'];
    const extra = ['/me/books/'+id+'/settings/delayed-publication', '/me/books/'+id+'/recommendations',
      '/me/stats/continuations', '/me/books/'+id+'/settings/delete'];
    const more = row.locator('.author-workspace__more');
    const summary = more.locator('summary');
    assert.equal(await more.count(), 1);
    assert.deepEqual(await row.locator('.owner-book-bottom a').evaluateAll(nodes =>
      nodes.map(a => a.getAttribute('href'))), [...primary, ...extra], 'owner actions missing or duplicated');
    assert.equal(await more.getAttribute('open'), null, 'disclosure must start closed');
    const links = await more.locator('a').all();
    for (const link of links) assert(await link.isHidden(), 'secondary action visible in closed card');
    const cover = row.locator('.book-mini-card__cover');
    assert.equal(await cover.count(), 1, 'one cover per card');
    if (await cover.locator('img').count() === 0) {
      assert.equal(await cover.getAttribute('aria-label'), 'Нет обложки');
      assert.equal(await cover.locator('svg').count(), 1, 'use a compact icon, not clipped cover text');
      assert.equal((await cover.textContent()).trim(), '');
    }
    const closed = await cardGeometry(row);
    const target = width <= 620 ? 44 : 32;
    assert(Math.abs(closed.summary.right-closed.bottom.right)<=1, 'More must stay at the right edge');
    assert(Math.abs(closed.summary.y-closed.primary[0].y)<=1, 'More moved to a separate row');
    assert(closed.summary.h>=target-1 && closed.primary.every(r=>r.h>=target-1), 'action target too small');
    assert(closed.primary.every(r=>r.right<=closed.summary.x+1), 'primary actions overlap More');
    assert(closed.cover.w>=43 && closed.cover.w<=53 && Math.abs(closed.cover.h/closed.cover.w-1.5)<.05,
      'cover geometry changed');
    if (closed.card.w>=560) {
      assert(closed.primary.every(r=>Math.abs(r.y-closed.primary[0].y)<=1), 'desktop primary actions wrapped');
      if (closed.heading.h<=28 && closed.meta.h<=25)
        assert(closed.card.h<=112, 'short desktop card exceeded 112px: '+closed.card.h);
    }
    await summary.press('Enter');
    assert(await more.evaluate(node=>node.open), 'keyboard did not open More');
    for (const link of links) assert(await link.isVisible(), 'secondary action missing when expanded');
    const open = await cardGeometry(row);
    assert.deepEqual(open.summary, closed.summary, 'More shifted during expansion');
    assert.deepEqual(open.primary, closed.primary, 'primary actions shifted during expansion');
    assert(open.extra.every(r=>r.y>=Math.max(...open.primary.map(p=>p.bottom))-1 &&
      r.right<=open.card.right+1), 'secondary actions overlap primary actions or leave the card');
    const extraGap = Math.min(...open.extra.map(r=>r.y))-Math.max(...open.primary.map(r=>r.bottom));
    assert(extraGap>=-1 && extraGap<=10, 'expansion introduced an empty extra row: '+extraGap);
    await summary.press('Enter');
    assert(!await more.evaluate(node=>node.open), 'keyboard did not close More');
    assert.equal((await cardGeometry(row)).card.h, closed.card.h, 'closed card retained extra space');
  }
  assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),
    'owner list overflow at '+width+'px');
}
module.exports = { assertOwnerBookCards };
