const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// Visual contract only: renders the exact production cover settings template
// inside the real TOR page shell, with no authentication/S3 test backdoors.
// The PostgreSQL owner/CSRF/worker integration is checked separately by
// author_cover_pg_visual_smoke.cjs; this fixture checks BOOK-PROPERTIES-V1
// geometry and the native file chooser without requiring a database.
const { chromium } = require('playwright');
const fs = require('node:fs');
const path = require('node:path');

const base = 'http://127.0.0.1:3099';
const out = process.env.TOR_SCREENSHOT_DIR || 'tor-shots';
const template = fs.readFileSync(
  path.join(__dirname, '../crates/web/templates/author_cover_settings.html'), 'utf8'
);
fs.mkdirSync(out, { recursive: true });

function assert(condition, message) {
  if (!condition) throw new Error(message);
}
function fixtureHtml() {
  return template
    .replaceAll('<!--BOOK_ID-->', '42')
    .replaceAll('<!--BOOK_TITLE-->', 'Проверка оформления обложки')
    .replaceAll('<!--CSRF_TOKEN-->', 'ci-visual-only')
    .replaceAll('<!--COVER_STATUS-->', 'Обложка ещё не загружена.')
    .replaceAll('<!--COVER_IMAGE-->',
      '<img class="book-cover-picker__image" data-cover-picker-image alt="" hidden>')
    .replaceAll('<!--PLACEHOLDER_HIDDEN-->', '')
    .replaceAll('<!--CURRENT_COVER_STATE-->', 'Нет доступной читателям обложки.')
    .replaceAll('<!--PROPERTIES_NAVIGATION-->',
      '<nav class="bp-index" aria-label="Свойства книги">' +
      ['Основное', 'Оригинал и связи', 'Обложка', 'Доступ и цены', 'Публикация',
        'Команда и права', 'Статус и удаление'].map((name, i) =>
        '<a href="' + (i === 2 ? '/me/books/42/settings/covers' :
          '/me/books/42/settings#bp-' + ['main','origin','cover','access','release','team','status'][i]) +
        '"' + (i === 2 ? ' aria-current="page"' : '') + '>' + name + '</a>'
      ).join('') + '</nav>')
    .replaceAll('<!--FILE_LABEL-->', 'Файл не выбран');
}
async function checkLayout(page, label) {
  const measured = await page.evaluate(() => {
    const frame = document.querySelector('.book-cover-picker__frame');
    const css = getComputedStyle(frame);
    const info = document.querySelector('.bp-cover-info');
    const input = document.querySelector('[data-cover-picker-input]');
    const form = input.form;
    const nav = document.querySelector('.bp-index');
    return {
      frame: frame.getBoundingClientRect().toJSON(),
      border: css.borderTopStyle,
      doc: document.documentElement.scrollWidth,
      viewport: document.documentElement.clientWidth,
      cards: document.querySelectorAll('.book-cover-picker').length,
      title: document.querySelector('h1').textContent,
      controls: info.getBoundingClientRect().toJSON(),
      input: input.getBoundingClientRect().toJSON(),
      inputOpacity: getComputedStyle(input).opacity,
      navigation: nav.querySelectorAll('a').length,
      active: nav.querySelector('a[aria-current="page"]')?.textContent,
      formAction: form.getAttribute('action'),
      formMethod: form.method,
      formEncoding: form.enctype,
      fileCount: form.querySelectorAll('input[type="file"]').length,
      csrfCount: form.querySelectorAll('input[type="hidden"][name="csrf_token"]').length,
      resetCount: form.querySelectorAll('button[type="reset"]').length,
      nativeFrame: frame instanceof HTMLLabelElement && frame.control === input,
      frameCursor: css.cursor,
    };
  });
  assert(measured.doc <= measured.viewport + 1,
    label + ': page overflows viewport ' + JSON.stringify(measured));
  assert(Math.abs(measured.frame.width / measured.frame.height - 2 / 3) < 0.035,
    label + ': BOOK-PROPERTIES-V1 2:3 frame was lost: ' + JSON.stringify(measured));
  assert(measured.border === 'solid', label + ': BOOK-PROPERTIES-V1 cover frame missing');
  assert(measured.nativeFrame && measured.frameCursor === 'pointer',
    label + ': cover frame must activate the native file chooser');
  assert(measured.cards === 1 && measured.fileCount === 1,
    label + ': TOR must not expose fake cover slots');
  assert(measured.title === 'Свойства книги' && measured.navigation === 7 &&
    measured.active === 'Обложка', label + ': wrong property navigation');
  assert(measured.controls.width >= 120 && measured.input.width >= 120 &&
    measured.controls.left >= measured.frame.right - 1 &&
    measured.input.left >= measured.controls.left - 1 &&
    measured.input.right <= measured.controls.right + 1 &&
    measured.input.height >= 43.9 && measured.inputOpacity === '1',
    label + ': preview and native chooser geometry ' + JSON.stringify(measured));
  assert(measured.formAction === '/me/books/42/cover' && measured.formMethod === 'post' &&
    measured.formEncoding === 'multipart/form-data' && measured.csrfCount === 1 &&
    measured.resetCount === 1, label + ': upload/reset form contract changed');
}
(async () => {
  const browser = await chromium.launch({ headless: true });
  try {
    for (const [mode, width, height] of [
      ['desktop', 1440, 900], ['mobile', 390, 844],
    ]) {
      for (const scheme of ['light', 'dark']) {
        const ctx = await browser.newContext({
          viewport: { width, height }, colorScheme: scheme, bypassCSP: true,
        });
        const page = await ctx.newPage();
        await page.goto(base + '/catalog');
        await page.locator('main#main').evaluate(
          (node, markup) => { node.innerHTML = markup; },
          fixtureHtml()
        );
        await page.addScriptTag({ url: base + '/assets/cover-picker.js' });
        const key = mode + '-' + scheme;
        await checkLayout(page, key);
        await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'newboo-cover-fixture-' + key + '-empty.png');
        if (manualVisualReviewEnabled()) await page.screenshot({
          path: path.join(out, 'newboo-cover-fixture-' + key + '-empty.png'),
          fullPage: true,
        });
        const [chooser] = await Promise.all([
          page.waitForEvent('filechooser'),
          page.locator('label.book-cover-picker__frame').click(),
        ]);
        assert(!chooser.isMultiple(), key + ': expected one native cover input');
        await chooser.setFiles({
          name: 'ci-cover.png',
          mimeType: 'image/png',
          buffer: Buffer.from(
            'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9SGOHUgAAAAASUVORK5CYII=',
            'base64'
          ),
        });
        await page.waitForFunction(() =>
          !document.querySelector('[data-cover-picker-image]').hidden
        );
        const caption = await page.locator('[data-cover-picker-filename]').innerText();
        assert(caption === 'ci-cover.png', key + ': original picker preview is inactive');
        await checkLayout(page, key + '/selected');
        await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'newboo-cover-fixture-' + key + '-selected.png');
        if (manualVisualReviewEnabled()) await page.screenshot({
          path: path.join(out, 'newboo-cover-fixture-' + key + '-selected.png'),
          fullPage: true,
        });
        const [replacement] = await Promise.all([
          page.waitForEvent('filechooser'),
          page.locator('label.book-cover-picker__frame img').click(),
        ]);
        await replacement.setFiles({
          name: 'ci-replacement.png', mimeType: 'image/png',
          buffer: Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9SGOHUgAAAAASUVORK5CYII=', 'base64'),
        });
        assert(await page.locator('[data-cover-picker-filename]').innerText() === 'ci-replacement.png',
          key + ': selected image must open the same native chooser');
        await page.locator('.book-covers-form button[type="reset"]').click();
        assert(await page.locator('[data-cover-picker-image]').isHidden() &&
          await page.locator('[data-cover-picker-placeholder]').isVisible() &&
          await page.locator('[data-cover-picker-filename]').innerText() === 'Файл не выбран' &&
          await page.locator('[data-cover-picker-input]').evaluate(input => input.files.length) === 0,
          key + ': reset did not restore the empty cover state');
        await checkLayout(page, key + '/reset');
        await ctx.close();
      }
    }
    console.log('BOOK-PROPERTIES-V1 cover visual fixture PASS: 390/1440, light/dark, empty/selected/reset');
  } finally {
    await browser.close();
  }
})().catch((error) => { console.error(error); process.exitCode = 1; });
