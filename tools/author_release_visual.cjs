const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// Visual checks run on the live, owner-only chapter release confirmation.
const path = require('node:path');
function assert(ok, reason) { if (!ok) throw new Error(reason); }

async function inspectChapterRelease(page, viewport, width, height, out) {
  const kind = 'release';
  const root = page.locator('.author-' + kind);
  assert(await root.count() === 1, kind + ': shared workspace missing');
  assert(await root.locator('.account-sidebar').count() === 1, kind + ': account navigation missing');
  assert(await root.locator('.dashboard-nav a[href="/me/books"][aria-current="location"]').count() === 1,
    kind + ': wrong parent navigation');
  const tokens = await page.locator('input[name="csrf_token"]')
    .evaluateAll(nodes => nodes.map(node => node.value));
  const release = root.locator('form[action$="/release"]');
  assert(await release.count() === 1, kind + ': missing single release form');
  assert(tokens.length >= 1 && tokens[0]
    && tokens.every(token => token === tokens[0]), kind + ': page actions disagree on CSRF');
  assert(await release.locator('input[name="csrf_token"]').inputValue() === tokens[0],
    kind + ': release form lacks its CSRF token');
  const state = () => root.locator('input, select, textarea').evaluateAll(nodes =>
    JSON.stringify(nodes.map(node => [node.id || node.name, node.value, node.disabled, node.hidden])));
  const before = await state();
  for (const size of viewport === 'desktop' ? [1440, 1024, 768, 390] : [390]) {
    await page.setViewportSize({ width: size, height: 844 });
    for (const colorScheme of ['light', 'dark']) {
      await page.emulateMedia({ colorScheme });
      await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      const layout = await root.evaluate(node => {
        const panel = node.querySelector('.author-editor__panel');
        const title = node.querySelector('h1').getBoundingClientRect();
        const control = node.querySelector('form[action$="/release"] button[type="submit"]');
        return {
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
          titleBottom: title.bottom,
          panelColor: getComputedStyle(panel).backgroundColor,
          controlHeight: control.getBoundingClientRect().height,
          controlWidth: control.getBoundingClientRect().width,
        };
      });
      assert(!layout.overflow, kind + '/' + size + '/' + colorScheme + ': horizontal overflow');
      assert(layout.controlHeight >= 44 && layout.controlWidth > 100, kind + ': unusable control size');
      // Browser normalizes computed colors, so resolve the actual design token in the same engine.
      const surface = await root.evaluate(node => {
        const probe = document.createElement('span');
        probe.style.background = 'var(--bg-surface)'; node.append(probe);
        const color = getComputedStyle(probe).backgroundColor; probe.remove(); return color;
      });
      assert(layout.panelColor === surface, kind + ': legacy CSS replaced shared surface');
      if (size === 390) {
        assert(layout.titleBottom <= 844, kind + ': mobile title pushed below first screen');
      }
      await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'author-' + viewport + '-' + size + '-' + colorScheme + '-' + kind + '.png');
      if (manualVisualReviewEnabled()) await page.screenshot({
        path: path.join(out, 'author-' + viewport + '-' + size + '-' + colorScheme + '-' + kind + '.png'),
        fullPage: true,
      });
    }
  }
  assert(await state() === before, kind + ': viewport/theme change modified form state');
  await page.setViewportSize({ width, height });
  await page.emulateMedia({ colorScheme: 'light' });
  const scrollable = page.locator('.author-release-preview');
  await scrollable.focus();
  assert(await scrollable.evaluate(node => document.activeElement === node), kind + ': preview cannot receive keyboard focus');
  assert(await scrollable.evaluate(node => getComputedStyle(node).outlineStyle !== 'none'),
    kind + ': preview has no visible focus indicator');
  assert(await scrollable.evaluate(node => node.scrollHeight > node.clientHeight),
    'long release preview is not bounded');
  await page.keyboard.press('End');
  await scrollable.evaluate(node => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  assert(await scrollable.evaluate(node => node.scrollTop > 0), 'release preview cannot scroll by keyboard');
  assert(await root.locator('form[action$="/schedule"], input[name="scheduled_utc"]').count() === 0,
    'individual schedule form must not return to the release page');
  assert(/^[1-9]\d*$/.test(await release.locator('input[name="version_id"]').inputValue()),
    'release must pin the selected edition');
  assert(/^[1-9]\d*$/.test(await release.locator('input[name="expected_revision"]').inputValue()),
    'release must pin the selected revision');
  assert(await root.getByRole('link', { name: 'Настроить расписание и перенос сроков', exact: true }).isVisible(),
    'shared schedule link missing');
  await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
}
module.exports = { inspectChapterRelease };
