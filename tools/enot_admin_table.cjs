// ENOT-UI-TABLE-01: actual native scroll regions, not mock tables.
async function assertAdminTable(table, {numericLast = false} = {}) {
  const assert = require('node:assert/strict');
  const metrics = await table.evaluate((node, numericLast) => {
    const region = node.closest('.admin-table-scroll,.audience-hours-scroll');
    const box = region.getBoundingClientRect();
    const headers = [...node.querySelectorAll('thead th')];
    const last = node.querySelector('tbody tr td:last-child');
    return {
      viewport: innerWidth, doc: document.documentElement.scrollWidth,
      left: box.left, right: box.right, width: region.clientWidth,
      scroll: region.scrollWidth, overflowX: getComputedStyle(region).overflowX,
      tabIndex: region.tabIndex, role: region.getAttribute('role'),
      label: region.getAttribute('aria-label'),
      scoped: headers.length > 0 && headers.every(h => h.hasAttribute('scope')),
      cellSize: parseFloat(getComputedStyle(headers[0]).fontSize),
      lastAlign: numericLast && last ? getComputedStyle(last).textAlign : null,
    };
  }, numericLast);
  assert.ok(metrics.doc <= metrics.viewport + 1 &&
    metrics.left >= -1 && metrics.right <= metrics.viewport + 1,
    'admin table leaked overflow to page '+JSON.stringify(metrics));
  assert.equal(metrics.overflowX, 'auto');
  assert.equal(metrics.tabIndex, 0);
  assert.equal(metrics.role, 'region');
  assert.ok(metrics.label && metrics.scoped && metrics.cellSize >= 13.9);
  if (numericLast && metrics.lastAlign) assert.ok(['end','right'].includes(metrics.lastAlign));
  const region = table.locator('xpath=ancestor::div[contains(@class,"admin-table-scroll") or contains(@class,"audience-hours-scroll")][1]');
  await region.focus();
  assert.ok(await region.evaluate(node => document.activeElement === node), 'scroll region not keyboard focusable');
  if (metrics.scroll > metrics.width+1) {
    await region.evaluate(node => { node.scrollLeft = node.scrollWidth; });
    assert.ok(await region.evaluate(node => node.scrollLeft > 0), 'local table cannot scroll');
    await region.evaluate(node => { node.scrollLeft = 0; });
  }
  console.log('TOR_UI_ADMIN_TABLE '+JSON.stringify(metrics));
}
module.exports = {assertAdminTable};
