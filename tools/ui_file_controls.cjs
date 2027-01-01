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
    const visible = node => {
      if (!rendered(node)) return false;
      for (let ancestor = node; ancestor; ancestor = ancestor.parentElement) {
        if (getComputedStyle(ancestor).opacity === '0') return false;
      }
      return true;
    };
    return [...document.querySelectorAll('input[type="file"]')].flatMap((node, index) => {
      const labels = [...(node.labels || [])];
      const box = node.getBoundingClientRect();
      const style = getComputedStyle(node);
      const problems = [];
      if (!node.classList.contains('ui-file-input')) problems.push('missing-shared-class');
      const picker = node.closest('.ui-file-picker');
      if (!picker || labels.length !== 1 || !picker.contains(labels[0]) ||
          !labels[0].matches('.ui-file-trigger.ui-button,.ui-file-art-trigger')) {
        problems.push('missing-or-duplicate-canonical-trigger');
      }
      // A wholly inactive section may be display:none. Its markup is still
      // checked above, and the real journey checks its computed style when open.
      if (node.getClientRects().length || labels.some(label => label.getClientRects().length)) {
        if (!rendered(node) || box.width > 1.1 || box.height > 1.1 ||
            style.opacity !== '0' || style.pointerEvents !== 'none' ||
            style.clipPath !== 'inset(50%)') problems.push('native-control-not-clipped');
        if (labels.filter(visible).length !== 1) problems.push('missing-or-duplicate-visible-trigger');
        if (!node.disabled && node.tabIndex < 0) problems.push('not-keyboard-focusable');
      }
      return problems.map(problem => ({index,problem}));
    });
  });
  assert.deepEqual(errors, [], label + ': file control contract ' + JSON.stringify(errors));
}
module.exports = {assertFileControls};
