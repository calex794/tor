'use strict';
const assert = require('node:assert/strict');

// Exercise the actual settings buttons. Do not copy any chapter text into logs.
module.exports = async function inspectReader(page, mode) {
  const size = page.viewportSize();
  const open = page.locator('[data-reader-settings-open]');
  const choices = page.locator('[data-reader-theme]');
  const themes = await choices.evaluateAll(items =>
    items.map(item => item.getAttribute('data-reader-theme')));
  assert.deepEqual([...themes].sort(), ['dark', 'light', 'sepia', 'system']);
  const colors = new Map();
  try {
    for (const theme of themes) {
      await open.click();
      await page.locator('[data-reader-theme="' + theme + '"]').click();
      await page.keyboard.press('Escape');
      for (const width of [320, 390, 768, 1024, 1440, 1920]) {
        await page.setViewportSize({ width, height: size.height });
        const result = await page.evaluate(() => {
          const root = document.documentElement;
          const all = selector => [...document.querySelectorAll(selector)];
          const article = document.querySelector('.chapter-content');
          const style = getComputedStyle(article);
          const frame = article.getBoundingClientRect();
          const body = document.body.getBoundingClientRect();
          const gap = Math.min(frame.left - body.left, body.right - frame.right);
          const nav = all('.chapter-navigation, [data-paid-chapter-nav]');
          const groups = [
            '.chapter-content', '.reader-page__thanks', '.reader-issues',
            '.chapter-navigation, [data-paid-chapter-nav]',
            '[data-chapter-comments], #paid-chapter-comments',
          ].map(all);
          const ordered = groups.flat();
          const sequence = groups.every(items => items.length <= 1) &&
            ordered.every((el, i) => !i ||
              !!(ordered[i - 1].compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING));
          return {
            sequence,
            overflow: Math.max(0, root.scrollWidth - root.clientWidth),
            toolbar: all('.reader-topbar').length,
            settings: all('[aria-label="Настройки чтения"][aria-expanded]').length,
            duplicateNav: nav.length > 1,
            manual: all(".reader-save-button").length,
            insideText: article.querySelectorAll("form, .reader-save-button").length,
            empty: nav.some(item => !item.textContent.trim()),
            framed: [article, ...article.querySelectorAll('.reader-piece')].some(item => {
              const css = getComputedStyle(item);
              return css.boxShadow !== 'none' || css.backgroundColor !== 'rgba(0, 0, 0, 0)' ||
                ['Top', 'Right', 'Bottom', 'Left'].some(side => parseFloat(css['border' + side + 'Width']));
            }),
            font: parseFloat(style.fontSize),
            line: parseFloat(style.lineHeight) / parseFloat(style.fontSize),
            width: frame.width, gap, color: style.color,
          };
        });
        const label = [mode, theme, width, JSON.stringify(result)].join(' ');
        assert(result.sequence && result.overflow === 0 && result.toolbar === 1 && result.settings === 1 &&
          !result.duplicateNav && !result.empty && !result.framed, label);
        assert(result.manual === (["paid", "account", "layer"].includes(mode) ? 1 : 0), label);
        assert.equal(result.insideText, 0, label);
        assert(result.font >= 18 && result.font <= 20 && Math.abs(result.line - 1.85) < 0.01, label);
        assert(result.width <= 860 && result.gap >= 15.9 &&
          (width < 1024 || result.width === 860), label);
        colors.set(theme, result.color);
      }
    }
    assert.notEqual(colors.get('light'), colors.get('dark'));
    const paragraph = page.locator('.chapter-content p').first();
    const measureSpacing = () => paragraph.evaluate(p => {
      const css = getComputedStyle(p);
      return {margin: parseFloat(css.marginBlockEnd), font: parseFloat(css.fontSize)};
    });
    const before = await measureSpacing();
    assert(before.font > 0 && Math.abs(before.margin - before.font) < 0.1,
      mode + ': default paragraph spacing ' + JSON.stringify(before));
    for (const percent of [0, 150, 200]) {
      await open.click();
      await page.locator('[data-reader-gap]').fill(String(percent));
      await page.keyboard.press('Escape');
      const after = await measureSpacing();
      assert(Math.abs(after.margin - before.margin * percent / 100) < 0.1 &&
        after.font === before.font, mode + ': paragraph spacing ' + percent + '% ' +
        JSON.stringify({before, after}));
    }
  } finally {
    await page.setViewportSize(size);
    await open.click();
    await page.locator('[data-reader-settings-reset]').click();
    await page.keyboard.press('Escape');
  }
  console.log(mode + ' reader: 6 widths × 4 themes passed');
};
