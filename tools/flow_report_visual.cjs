'use strict';
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// UI-02/03/04. Reuse an authenticated disposable session. Resize the same
// private GET, so capturing the second width never repeats the report query.
const assert = require('node:assert/strict');
const path = require('node:path');
const {assertAdminTable} = require('./enot_admin_table.cjs');

async function inspectReport(context, base, out, book = null) {
  assert.match(base, /^http:\/\/127\.0\.0\.1:\d+$/);
  const author = book !== null;
  if (author) assert.match(String(book), /^[1-9]\d*$/);
  const route = author ? '/books/' + book + '/stats/reading' : '/odmen/audience/commerce';
  const label = author ? 'author-reading' : 'admin-commerce';
  const target = base + route + '?days=7';
  const page = await context.newPage();
  try {
    const response = await page.goto(target);
    assert.ok(response && response.status() === 200 && page.url() === target,
      label + ': expected a direct report response');
    const headers = await response.allHeaders();
    assert.equal(headers['cache-control'], 'no-store');
    assert.match(headers['x-robots-tag'], /noindex/);
    assert.match(headers['x-robots-tag'], /nofollow/);
    assert.equal(await page.locator('main h1').count(), 1);
    const sales = page.getByTestId('flow-book-sales');
    const columns = await sales.locator('thead th').allTextContents();
    assert.equal(columns.includes('Ваши нетто начисления'), author);
    assert.equal(columns.includes('Нетто авторский пул'), !author);
    assert.equal(columns.includes('Нетто комиссия'), !author);
    assert.equal(await page.getByTestId('flow-layer-sales').count(), author ? 0 : 1);
    assert.equal(await page.getByTestId('author-flow-reading').count(), author ? 1 : 0);
    const html = await page.content();
    for (const token of ['PRIVATE S058 browser content', 'AUDIENCE-PRIVATE-SENTINEL']) {
      assert.ok(!html.includes(token), label + ': private fixture content in report');
    }
    const ids = author
      ? ['author-flow-reading', 'flow-publication-trends', 'flow-book-sales']
      : ['flow-book-sales', 'flow-layer-sales'];
    for (const width of [1440, 390]) {
      await page.setViewportSize({width, height: width === 390 ? 844 : 900});
      for (const id of ids) {
        const table = page.getByTestId(id);
        await assertAdminTable(table);
        assert.equal(await table.locator('tbody th:not([scope="row"])').count(), 0);
        // The scroll container can fit while a single word wraps inside the
        // first column. Measure the rendered words of these short fixtures.
        const wordsFit = await table.locator('tbody th[scope="row"]').evaluateAll(cells => {
          const range = document.createRange();
          return cells.length > 0 && cells.every(cell => {
            const text = cell.firstChild;
            const words = [...text.data.matchAll(/\S+/gu)];
            return words.length > 0 && words.every(word => {
              range.setStart(text, word.index);
              range.setEnd(text, word.index + word[0].length);
              return range.getClientRects().length === 1;
            });
          });
        });
        assert.ok(wordsFit, id + ': split row label at ' + width);
      }
      await page.evaluate(() => {
        document.activeElement?.blur();
        window.scrollTo({top: 0, left: 0, behavior: 'instant'});
      });
      const filename = 'flow-' + label + '-' + width + '.png';
      await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, filename);
      if (manualVisualReviewEnabled()) await page.screenshot({path: path.join(out, filename), fullPage: true, animations: 'disabled'});
      console.log('TOR_UI_REPORT ' + label + ' width=' + width + ' tables=' + ids.length + ' PASS');
    }
  } finally {
    await page.close();
  }
}

module.exports = {inspectReport};
