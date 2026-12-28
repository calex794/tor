'use strict';
const assert = require('node:assert/strict');
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');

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
          const positions = nav.map(item => item.dataset.readerNav);
          const destinations = node => [...node.children].map(el =>
            [el.rel, el.getAttribute('href'), el.getAttribute('aria-disabled')]);
          const brokenNav = nav.length !== 0 && (
            positions.join() !== 'top,bottom' ||
            JSON.stringify(destinations(nav[0])) !== JSON.stringify(destinations(nav[1])) ||
            nav.some(row => {
              const box = row.getBoundingClientRect();
              const items = [...row.children];
              const prev = row.querySelector('[rel="prev"], [data-paid-nav-prev]');
              const next = row.querySelector('[rel="next"], [data-paid-nav-next]');
              const col = (box.width - parseFloat(getComputedStyle(row).columnGap)) / 2;
              return !items.length || items.length !== Number(!!prev) + Number(!!next) ||
                Math.abs(box.width - frame.width) > 1 || items.some(item => {
                  const r = item.getBoundingClientRect();
                  const side = item === prev ? 'left' : 'right';
                  return Math.abs(r[side] - frame[side]) > 1 || Math.abs(r.width - col) > 1 ||
                    r.height < 44 || Math.abs(r.top - box.top) > 1 ||
                    Math.abs(r.height - box.height) > 1 || item.scrollWidth > item.clientWidth + 1 ||
                    (item.hasAttribute('aria-disabled') && item.hasAttribute('href'));
                });
            }));
          const bar = document.querySelector('.reader-topbar');
          const rect = bar.getBoundingClientRect();
          const title = bar.querySelector('.reader-topbar__title').getBoundingClientRect();
          const actions = bar.querySelector('.reader-topbar__actions').getBoundingClientRect();
          const controls = [...bar.querySelectorAll('.reader-topbar__back, .reader-topbar__actions > button, .reader-topbar__actions > a, .reader-topbar__toc > summary')];
          const badBar = getComputedStyle(bar).position !== 'sticky' ||
            Math.abs(body.width - rect.width) > 1 || Math.abs(body.left - rect.left) > 1 ||
            rect.height < 48 || rect.height > 56 || title.right > actions.left + 1 ||
            controls.some(el => {
              const b = el.getBoundingClientRect();
              return b.width < 44 || b.height < 44 || b.right > rect.right + 1 || b.left < rect.left - 1;
            });
          const groups = [
            '[data-reader-nav="top"]', '.chapter-content', '.reader-page__thanks', '.reader-issues',
            '[data-reader-nav="bottom"]', '[data-chapter-comments], #paid-chapter-comments',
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
            brokenNav, badBar,
            nativeControls: all('.reader-page button').some(button => {
              if (!button.getClientRects().length) return false;
              const css = getComputedStyle(button);
              return css.borderStyle === 'outset' || css.borderStyle === 'inset';
            }),
            duplicated: all('.reader-topbar__chapter, .reader-resume__link, [data-paid-resume] a').length,
            badComposer: all('.reader-comment-compose').some(composer => {
              const field = composer.querySelector('textarea');
              return !field || !field.getClientRects().length ||
                field.getBoundingClientRect().height < 44 ||
                field.getBoundingClientRect().right > composer.getBoundingClientRect().right + 1 ||
                !!composer.querySelector('summary');
            }),
            manual: all(".reader-save-button").length,
            insideText: article.querySelectorAll("form, button, .reader-save-button, [data-reader-bookmark], nav").length,
            empty: nav.some(item => !item.textContent.trim()),
            framed: [article, ...article.querySelectorAll('.reader-piece'),
              ...all('.reader-chapter-comments, .reader-chapter-comments .comments-block__empty')].some(item => {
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
          !result.brokenNav && !result.badBar && !result.nativeControls && !result.duplicated &&
          !result.badComposer && !result.empty && !result.framed, label);
        assert(result.manual === (["paid", "account", "layer"].includes(mode) ? 1 : 0), label);
        assert.equal(result.insideText, 0, label);
        assert(result.font >= 18 && result.font <= 20 && Math.abs(result.line - 1.85) < 0.01, label);
        assert(result.width <= 860 && result.gap >= 15.9 &&
          (width < 1024 || result.width === 860), label);
        colors.set(theme, result.color);
        if (theme === 'light' && [390, 1440].includes(width) &&
            manualVisualReviewEnabled()) {
          const dir = process.env.TOR_READER_SHOTS || process.env.TOR_PAID_READER_SHOTS;
          if (dir) {
            require('node:fs').mkdirSync(dir, {recursive: true});
            if (manualVisualReviewEnabled()) await page.screenshot({
              path: require('node:path').join(dir, 'reader-v2-' + mode + '-' + width + '.png'),
              fullPage: true,
              mask: [page.locator('[data-paid-content], [data-layer-content], [data-layer-free-content]')],
            });
          }
        }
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
