'use strict';
// Actual computed styles, not class names alone. Never inspect file contents or names.
const assert = require('node:assert/strict');

async function assertFileControls(page, label) {
  const errors = await page.evaluate(() => {
    const rendered = node => {
      const box = node.getBoundingClientRect();
      return node.getClientRects().length > 0 && box.width > 0 && box.height > 0 &&
        getComputedStyle(node).visibility === 'visible';
    };
    return [...document.querySelectorAll('input[type="file"]')].flatMap((node, index) => {
      const labels = [...(node.labels || [])].filter(rendered);
      const box = node.getBoundingClientRect();
      const style = getComputedStyle(node);
      // A wholly inactive section may be display:none. It is still covered by
      // the source contract; inspect it on the journey that activates it.
      if (!node.getClientRects().length && !labels.length) return [];
      const problems = [];
      if (!node.classList.contains('ui-file-input')) problems.push('missing-shared-class');
      if (!rendered(node) || box.width > 1.1 || box.height > 1.1 ||
          style.opacity !== '0' || style.pointerEvents !== 'none' ||
          style.clipPath === 'none') problems.push('native-control-not-clipped');
      if (labels.length !== 1) problems.push('missing-or-duplicate-visible-trigger');
      if (!node.disabled && node.tabIndex < 0) problems.push('not-keyboard-focusable');
      return problems.map(problem => ({index,problem}));
    });
  });
  assert.deepEqual(errors, [], label + ': file control contract ' + JSON.stringify(errors));
}
module.exports = {assertFileControls};
