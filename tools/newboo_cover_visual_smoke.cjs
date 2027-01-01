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
  const panel = template
    .replaceAll('<!--BOOK_ID-->', '42')
    .replaceAll('<!--CSRF_TOKEN-->', 'ci-visual-only')
    .replaceAll('<!--COVER_STATUS-->', '')
    .replaceAll('<!--COVER_IMAGE-->',
      '<img class="book-cover-picker__image" data-cover-picker-image alt="" hidden>')
    .replaceAll('<!--PLACEHOLDER_HIDDEN-->', '')
    .replaceAll('<!--FILE_LABEL-->', '');
  return '<section class="me-page author-workspace author-editor bp author-covers-page">' +
    '<div class="container account-layout"><div class="account-main">' +
    '<header class="ui-page-header ui-page-header--stackable"><div class="ui-page-header__content">' +
    '<h1 class="ui-page-header__title">Свойства книги</h1></div></header>' +
    '<div class="bp-layout" data-bp-default="main"><div class="bp-sections">' +
    '<section id="bp-main" class="book-section-card"><div class="bp-main-grid">' +
    '<div class="bp-main-names" aria-hidden="true"></div>' +
    '<div id="bp-cover" class="bp-cover-slot">' +
    panel + '</div></div></section></div></div></div></div></section>';
}
async function checkLayout(page, label) {
  const measured = await page.evaluate(() => {
    const frame = document.querySelector('.book-cover-picker__frame');
    const css = getComputedStyle(frame);
    const info = document.querySelector('.bp-cover-info');
    const input = document.querySelector('[data-cover-picker-input]');
    const form = input.form;
    const sections = document.querySelector('.bp-sections');
    return {
      frame: frame.getBoundingClientRect().toJSON(),
      border: css.borderTopStyle,
      doc: document.documentElement.scrollWidth,
      viewport: document.documentElement.clientWidth,
      cards: document.querySelectorAll('.book-cover-picker').length,
      title: document.querySelector('h1').textContent,
      controls: info.getBoundingClientRect().toJSON(),
      slot: document.querySelector('#bp-cover').getBoundingClientRect().toJSON(),
      names: document.querySelector('.bp-main-names').getBoundingClientRect().toJSON(),
      input: input.getBoundingClientRect().toJSON(),
      inputOpacity: getComputedStyle(input).opacity,
      navigation: document.querySelectorAll('.bp-index').length,
      embedded: sections.querySelectorAll('#bp-cover [data-cover-picker]').length,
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
  assert(measured.title === 'Свойства книги' && measured.navigation === 0 &&
    measured.embedded === 1, label + ': cover must be inside the Main pane');
  // V8 puts the 2:3 cover in the left column beside the title fields.
  // Its own controls stack below it on desktop and sit beside it on mobile.
  if (measured.viewport > 760) {
    assert(measured.names.left >= measured.frame.right - 1 &&
      measured.controls.top >= measured.frame.bottom - 1 &&
      measured.controls.right <= measured.slot.right + 1,
      label + ': V8 desktop cover column ' + JSON.stringify(measured));
  } else if (measured.viewport > 360) {
    assert(measured.controls.left >= measured.frame.right - 1,
      label + ': V8 mobile cover controls ' + JSON.stringify(measured));
  } else {
    assert(measured.controls.top >= measured.frame.bottom - 1,
      label + ': V8 narrow cover controls ' + JSON.stringify(measured));
  }
  assert(measured.controls.width >= 120 && measured.input.width <= 1 &&
    measured.inputOpacity === '0',
    label + ': preview and hidden native chooser geometry ' + JSON.stringify(measured));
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
        await require('./ui_file_controls.cjs').assertFileControls(page,key);
        assert(await page.locator('[data-cover-picker-filename]').isHidden(),key + ': redundant filename is visible');
        const caption = await page.locator('[data-cover-picker-filename]').textContent();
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
        assert(await page.locator('[data-cover-picker-filename]').textContent() === 'ci-replacement.png',
          key + ': selected image must open the same native chooser');
        await page.locator('.book-covers-form button[type="reset"]').click();
        assert(await page.locator('[data-cover-picker-image]').isHidden() &&
          await page.locator('[data-cover-picker-placeholder]').isVisible() &&
          await page.locator('[data-cover-picker-filename]').textContent() === '' &&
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
