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
        await page.evaluate(() => {
          window.scrollTo({top: 0, left: 0, behavior: 'instant'});
          return new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        });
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
          const actionNode = bar.querySelector('.reader-topbar__actions');
          const actions = actionNode.getBoundingClientRect();
          const back = bar.querySelector('.reader-topbar__back');
          const heading = document.querySelector('#reader-title');
          const headingRect = heading.getBoundingClientRect();
          const controls = [...actionNode.querySelectorAll(':scope > button, :scope > a, :scope > .reader-topbar__toc > summary')];
          const inside = (b, parent) => b.width >= 44 && b.height >= 44 &&
            b.left >= parent.left - 1 && b.right <= parent.right + 1 &&
            b.top >= parent.top - 1 && b.bottom <= parent.bottom + 1;
          const desktop = matchMedia('(min-width: 1024px)').matches;
          const rail = matchMedia('(min-width: 1280px) and (min-height: 360px)').matches;
          const badControls = !inside(back.getBoundingClientRect(), rect) || controls.length !== 3 ||
            controls.some(el => !inside(el.getBoundingClientRect(), actions));
          const badBar = badControls || (desktop ? (
            getComputedStyle(bar).position !== 'relative' ||
            Math.abs(rect.left - frame.left) > 1 || Math.abs(rect.width - frame.width) > 1 ||
            Math.abs(title.left - frame.left) > 1 || Math.abs(headingRect.left - frame.left) > 1 ||
            !['start', 'left'].includes(getComputedStyle(heading).textAlign) ||
            headingRect.top < rect.bottom - 1 || getComputedStyle(bar).borderBottomWidth !== '0px' ||
            (rail ? (
              getComputedStyle(actionNode).position !== 'fixed' ||
              getComputedStyle(actionNode).flexDirection !== 'column' ||
              actions.left < frame.right + 16 || actions.right > body.right + 1 ||
              actions.top < 0 || actions.bottom > innerHeight + 1 || actions.width > 64
            ) : (
              getComputedStyle(actionNode).position === 'fixed' || title.right > actions.left + 1 ||
              actions.right > rect.right + 1
            ))
          ) : (
            getComputedStyle(bar).position !== 'sticky' ||
            Math.abs(body.width - rect.width) > 1 || Math.abs(body.left - rect.left) > 1 ||
            rect.height < 48 || rect.height > 56 || title.right > actions.left + 1 ||
            actions.right > rect.right + 1
          ));
          const row = document.querySelector('.reader-end-actions');
          const completion = document.querySelector('.reader-complete');
          const finish = completion?.querySelector('.reader-finish');
          const thanks = row?.querySelector('.reader-page__thanks :is(a, button)');
          const report = row?.querySelector('.reader-issues > summary');
          const visible = el => el && el.getClientRects().length > 0;
          const sameRow = (a, b) => Math.abs(a.getBoundingClientRect().top - b.getBoundingClientRect().top) <= 1;
          // With a next chapter the completion form is hidden. "Thanks"
          // must take the vacant left edge, including when no form exists.
          const badEndActions = desktop && !!row && (
            (completion && completion.parentElement !== row) ||
            !visible(thanks) || !visible(report) ||
            (!visible(completion) && Math.abs(thanks.getBoundingClientRect().left - frame.left) > 1) ||
            (visible(finish) && (!sameRow(finish, thanks) ||
              finish.getBoundingClientRect().right > thanks.getBoundingClientRect().left)) ||
            (!report.parentElement.open && (!sameRow(thanks, report) ||
              thanks.getBoundingClientRect().right > report.getBoundingClientRect().left))
          );
          const groups = [
            '[data-reader-nav="top"]', '.chapter-content', '.reader-page__thanks', '.reader-issues',
            '[data-reader-nav="bottom"]', '[data-chapter-comments], #paid-chapter-comments',
          ].map(all);
          const ordered = groups.flat();
          const sequence = groups.every(items => items.length <= 1) &&
            ordered.every((el, i) => !i ||
              !!(ordered[i - 1].compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING));
          return {
            sequence, endRows: all('.reader-end-actions').length,
            overflow: Math.max(0, root.scrollWidth - root.clientWidth),
            toolbar: all('.reader-topbar').length,
            settings: all('[aria-label="Настройки чтения"][aria-expanded]').length,
            brokenNav, badBar, badEndActions, desktop, rail,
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
        if (mode === 'account') assert.equal(result.endRows, 1, label);
        assert(result.sequence && result.overflow === 0 && result.toolbar === 1 && result.settings === 1 &&
          !result.brokenNav && !result.badBar && !result.badEndActions && !result.nativeControls && !result.duplicated &&
          !result.badComposer && !result.empty && !result.framed, label);
        assert(result.manual === (["paid", "account", "layer"].includes(mode) ? 1 : 0), label);
        assert.equal(result.insideText, 0, label);
        assert((width >= 1024 ? Math.abs(result.font - 22) < 0.01 :
          result.font >= 18 && result.font <= 20) && Math.abs(result.line - 1.85) < 0.01, label);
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
    // The widest supported text preference must still leave the fixed
    // desktop rail outside the chapter. Check the actual control at the
    // breakpoint, not just the default 860px width.
    await page.setViewportSize({width: 1280, height: size.height});
    await open.click();
    await page.locator('[data-reader-width]').fill('980');
    await page.keyboard.press('Escape');
    const wide = await page.evaluate(() => {
      const article = document.querySelector('.chapter-content').getBoundingClientRect();
      const rail = document.querySelector('.reader-topbar__actions');
      const box = rail.getBoundingClientRect();
      return {width:article.width, gap:box.left - article.right,
        position:getComputedStyle(rail).position, right:box.right,
        viewport:document.body.getBoundingClientRect().right};
    });
    if (size.height >= 360) assert(wide.width === 980 && wide.position === 'fixed' &&
      wide.gap >= 16 && wide.right <= wide.viewport + 1, JSON.stringify(wide));
    await open.click();
    await page.locator('[data-reader-settings-reset]').click();
    await page.keyboard.press('Escape');
    await page.setViewportSize(size);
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
