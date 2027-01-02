const { registerFixture } = require('./browser_auth_fixture.cjs');
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// H-web-11: actual Chromium owner journey. No HTML fixture, bypassCSP or fake S3.
const { randomBytes } = require('node:crypto');
const { setFixtureDisplayName } = require('./browser_profile_fixture.cjs');
const { openAccountNavigation } = require('./workspace_navigation.cjs');
// Runs only with the disposable PostgreSQL and private loopback MinIO in CI.
const { chromium } = require('playwright');
const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const { approvePendingBookForIsolatedCi } = require('./site_moderation_ci.cjs');
const { attachPageProbe } = require('./client_perf_metrics.cjs');
const { captureHome, reportHome } = require('./client_perf_home.cjs');

const base = 'http://127.0.0.1:3098';
const output = process.env.TOR_COVER_BROWSER_SHOTS || 'cover-browser-shots';
fs.mkdirSync(output, { recursive: true });

function assert(ok, message) {
  if (!ok) throw new Error(message);
}

async function shot(page, viewport, scheme, state) {
  assert(await page.locator('.account-sidebar').count() === 1,
    viewport + '/' + scheme + ': cover settings lost account sidebar');
  assert(await page.locator('.dashboard-nav a[href="/me/books"][aria-current="location"]').count() === 1,
    viewport + '/' + scheme + ': cover settings lost author parent navigation');
  assert(await page.locator('.dashboard-nav a[aria-current="page"]').count() === 0,
    viewport + '/' + scheme + ': cover settings activated unrelated sidebar destination');
  assert(await page.locator('.bp-index').count() === 0,
    'Properties must not retain a second sidebar');
  assert(await page.locator('.bp-tabs').count() === 1 &&
    await page.locator('.bp-tabs a').count() === 6,
    'Properties must use one horizontal tab bar');
  assert(await page.locator('.bp-sections > section:visible').count() === 1 &&
    await page.locator('#bp-main').isVisible() && await page.locator('#bp-cover').isVisible(),
    'Cover shortcut and legacy URL must open the combined main and cover tab');
  const sections = await page.locator('.bp-sections > section').evaluateAll(nodes =>
    nodes.map(node => node.id).join(','));
  assert(sections === 'bp-main,bp-origin,bp-access,bp-release,bp-team',
    'Unexpected order of book properties sections');
  assert(await page.locator('#bp-cover [data-cover-picker-input]').count() === 1,
    'Cover editor must be embedded in the properties page');
  assert(await page.locator('[data-cover-picker-input]').count() === 1,
    viewport + '/' + scheme + ': native file input missing');
  const workspace = await page.context().request.get(base + '/me/books/' +
    page.url().match(/\/me\/books\/(\d+)\/settings(?:\/covers)?(?:[?#].*)?$/)[1]);
  const workspaceHtml = await workspace.text();
  assert(workspace.status() === 200 && !workspaceHtml.includes('Управлять обложкой'),
    'Legacy standalone cover card returned');
  assert(await page.locator('.book-covers-form[method="post"][enctype="multipart/form-data"]').count() === 1,
    viewport + '/' + scheme + ': real cover upload form missing');
  const frame = page.locator('.book-cover-picker__frame');
  const box = await frame.boundingBox();
  assert(box && Math.abs(box.width / box.height - 2 / 3) < 0.035,
    viewport + '/' + scheme + '/' + state + ': NEwBOO 2:3 cover frame missing');
  const metrics = await page.evaluate(() => ({
    viewport: document.documentElement.clientWidth,
    html: document.documentElement.scrollWidth,
    body: document.body.scrollWidth,
    border: getComputedStyle(document.querySelector('.book-cover-picker__frame')).borderTopStyle,
    frameRight: document.querySelector('.book-cover-picker__frame').getBoundingClientRect().right,
    frameBottom: document.querySelector('.book-cover-picker__frame').getBoundingClientRect().bottom,
    names: document.querySelector('.bp-main-names').getBoundingClientRect().toJSON(),
    main: document.querySelector('#bp-main').getBoundingClientRect().toJSON(),
    controls: document.querySelector('.bp-cover-info').getBoundingClientRect().toJSON(),
    input: document.querySelector('[data-cover-picker-input]').getBoundingClientRect().toJSON(),
    inputOpacity: getComputedStyle(document.querySelector('[data-cover-picker-input]')).opacity,
  }));
  assert(metrics.html <= metrics.viewport + 1 && metrics.body <= metrics.viewport + 1,
    viewport + '/' + scheme + ': horizontal overflow ' + JSON.stringify(metrics));
  assert(metrics.border === 'solid', 'BOOK-PROPERTIES-V1 cover frame missing');
  if (metrics.viewport > 760) assert(metrics.names.left >= metrics.frameRight - 1 &&
    metrics.controls.top >= metrics.frameBottom - 1, 'Cover and live title editor must be side by side');
  else if (metrics.viewport > 360) assert(metrics.controls.left >= metrics.frameRight - 1,
    'Cover preview and controls must sit side by side on compact widths');
  assert(metrics.controls.width >= 120 && metrics.input.width <= 1 &&
    metrics.inputOpacity === '0',
    viewport + '/' + scheme + ': file control must be visually hidden ' + JSON.stringify(metrics));
  assert(await page.locator('.book-cover-picker').count() === 1,
    'TOR may show only its one functional slot, never three fake cover slots');
  const bookHeading = page.locator('.book-settings-header h1 > a.bp-book-title');
  assert(await bookHeading.count() === 1 && await bookHeading.isVisible() &&
    (await bookHeading.innerText()).trim().length > 0,
    'BOOK-PROPERTIES linked book heading missing');
  assert(await bookHeading.getAttribute('href') === new URL(page.url()).pathname.replace(/^\/me/, '').replace(/\/settings(?:\/covers)?$/, ''),
    'book heading must link to the canonical book page');
  await require('./enot_stackable_header.cjs').assertStackableHeader(
    page,'.bp-layout',viewport+'/cover/'+scheme+'/'+state);
  const {assertFormControl,assertFormPanel}=require('./enot_form_roles.cjs');
  await assertFormPanel(page,'#bp-main',viewport+'/cover/'+scheme+'/panel');
  await assertFormControl(page,'.book-covers-actions button[type="submit"]',null,viewport+'/cover/'+scheme+'/upload');
  await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, ['cover-owner', viewport, scheme, state].join('-') + '.png');
  if (manualVisualReviewEnabled()) await page.screenshot({
    path: path.join(output, ['cover-owner', viewport, scheme, state].join('-') + '.png'),
    fullPage: true,
  });
}

async function actualPng(page) {
  // Create a decodable 80x120 PNG, not a 1x1 browser-only placeholder.
  const data = await page.evaluate(() => {
    const canvas = document.createElement('canvas');
    canvas.width = 80;
    canvas.height = 120;
    const ctx = canvas.getContext('2d');
    ctx.fillStyle = '#3267a4';
    ctx.fillRect(0, 0, 80, 120);
    ctx.fillStyle = '#ffffff';
    ctx.fillRect(12, 20, 56, 14);
    return canvas.toDataURL('image/png');
  });
  assert(data.startsWith('data:image/png;base64,'), 'Browser did not create a valid PNG');
  return Buffer.from(data.split(',')[1], 'base64');
}


// Paste events use the actual browser FileList and production handler. Keep
// native file selection covered separately, and submit the pasted file through
// the real owner/CSRF/worker/moderation journey below.
async function assertCoverPaste(page, file) {
  const original = await page.locator('[data-cover-picker-image]').getAttribute('src');
  const currentUrl = page.url();
  const result = await page.evaluate(async bytes => {
    const input = document.querySelector('[data-cover-picker-input]');
    const error = document.querySelector('[data-cover-picker-error]');
    const image = document.querySelector('[data-cover-picker-image]');
    const png = new Uint8Array(bytes);
    function paste(target, files = [], text = '') {
      const data = new DataTransfer();
      for (const file of files) data.items.add(file);
      if (text) data.setData('text/plain', text);
      const event = new ClipboardEvent('paste', {
        clipboardData: data, bubbles: true, cancelable: true,
      });
      target.dispatchEvent(event);
      return event.defaultPrevented;
    }
    const start = input.files[0].name;
    const textIgnored = !paste(document.body, [], 'https://example.invalid/cover.png') &&
      input.files[0].name === start;
    const editor = document.createElement('textarea');
    document.body.append(editor);
    const editorIgnored = !paste(editor, [new File([png], 'editor.png', {type:'image/png'})]) &&
      input.files[0].name === start;
    editor.remove();
    const wrongType = paste(document.body, [new File([png], 'wrong.gif', {type:'image/gif'})]) &&
      error.textContent.includes('JPG') && input.files[0].name === start;
    const tooBig = paste(document.body, [
      new File([new Uint8Array(8 * 1024 * 1024 + 1)], 'big.png', {type:'image/png'}),
    ]) && error.textContent.includes('8 МиБ') && input.files[0].name === start;
    const multi = paste(document.body, [
      new File([png], 'one.png', {type:'image/png'}),
      new File([png], 'two.png', {type:'image/png'}),
    ]) && error.textContent.includes('одно') && input.files[0].name === start;
    const valid = paste(document.body, [new File([png], 'ci-pasted-cover.png', {type:'image/png'})]);
    const selected = input.files[0];
    const actual = new Uint8Array(await selected.arrayBuffer());
    const multipart = new FormData(input.form).get('cover');
    return {
      textIgnored, editorIgnored, wrongType, tooBig, multi, valid,
      oneFile: input.files.length === 1,
      bytesMatch: actual.length === png.length && actual.every((value, i) => value === png[i]),
      multipartMatch: multipart instanceof File && multipart.name === selected.name &&
        multipart.size === selected.size && multipart.type === selected.type,
      name: selected.name, error: error.textContent, src: image.getAttribute('src'),
    };
  }, Array.from(file));
  for (const key of ['textIgnored','editorIgnored','wrongType','tooBig','multi','valid',
    'oneFile','bytesMatch','multipartMatch']) assert(result[key], 'Clipboard cover contract: ' + key);
  assert(result.name === 'ci-pasted-cover.png' && result.error === '',
    'Valid clipboard image did not replace file or clear the previous error');
  assert(result.src.startsWith('blob:') && result.src !== original,
    'Clipboard image did not replace the local preview');
  await page.waitForFunction(() => {
    const image = document.querySelector('[data-cover-picker-image]');
    return !image.hidden && image.complete && image.naturalWidth === 80 && image.naturalHeight === 120;
  });
  assert(await page.locator('[data-cover-picker-filename]').textContent() === result.name,
    'Clipboard filename missing');
  assert(page.url() === currentUrl, 'Clipboard paste must not navigate or upload automatically');
}

const ciDb = process.env.APP_URL;
if (process.env.GITHUB_ACTIONS !== 'true' || !ciDb) {
  throw new Error('Moderator cover browser needs disposable GitHub CI');
}
const dbUrl = new URL(ciDb);
if (!['postgres:', 'postgresql:'].includes(dbUrl.protocol) ||
    dbUrl.hostname !== '127.0.0.1' || dbUrl.port !== '5432' ||
    dbUrl.pathname !== '/tor_ci' || dbUrl.username !== 'tor_app' ||
    dbUrl.search || dbUrl.hash) {
  throw new Error('Refusing non-disposable cover moderation SQL fixture');
}
function pg(sql) {
  return execFileSync('psql', [
    '-X', '-A', '-t', '-q', '-v', 'ON_ERROR_STOP=1',
    '--dbname', ciDb, '--command', sql,
  ], { encoding: 'utf8', timeout: 15000, stdio: ['ignore', 'pipe', 'pipe'] }).trim();
}
async function verifyModeratorWorkbench(reviewer, owner, viewport, scheme, width, height) {
  await reviewer.setViewportSize({ width, height });
  const tabs = [
    ['/moderation/books/registrations', /^Регистрация \(\d+\)$/],
    ['/moderation/covers', /^Обложки \(\d+\)$/],
    ['/moderation/books/deletions', /^Удаление \(\d+\)$/],
  ];
  for (const [url, label] of tabs) {
    const denied = await owner.context().request.get(base + url);
    assert(denied.status() === 403,
      viewport + '/' + scheme + ': ordinary Book owner opened a site queue');
    const response = await reviewer.goto(base + url);
    assert(response && response.status() === 200,
      viewport + '/' + scheme + ': independent site reviewer cannot open ' + url);
    const nav = reviewer.getByRole('navigation', { name: 'Очереди модератора' });
    assert(await nav.count() === 1, 'moderator workbench has no common three-tab nav');
    assert(await nav.getByRole('link', { name: label }).count() === 1,
      viewport + '/' + scheme + ': expected queue/counter missing on ' + url);
    assert(await nav.locator('a[aria-current="page"]').count() === 1,
      'site moderator must know which queue is selected');
    const metrics = await reviewer.evaluate(() => ({
      width: document.documentElement.clientWidth,
      doc: document.documentElement.scrollWidth,
      body: document.body.scrollWidth,
    }));
    assert(metrics.doc <= metrics.width + 1 && metrics.body <= metrics.width + 1,
      viewport + '/' + scheme + ': moderator queue overflows: ' + JSON.stringify(metrics));
    await require('./ui_shell_audit.cjs').measureRegisteredCapture(reviewer,
      ['moderator-workbench', viewport, scheme, url.split('/').pop()].join('-') + '.png');
    if (manualVisualReviewEnabled()) await reviewer.screenshot({
      path: path.join(output, ['moderator-workbench', viewport, scheme,
        url.split('/').pop()].join('-') + '.png'),
      fullPage: false,
    });

    // Native link keyboard access is an acceptance condition, not simply
    // presence of an aria-current attribute in the HTML. Traverse from the
    // start of the document so hidden/mobile nav elements cannot mask failure.
    const target = nav.getByRole('link', { name: label });
    let tabReached = false;
    for (let press = 0; press < 80; press++) {
      await reviewer.keyboard.press('Tab');
      if (await target.evaluate(link => link === document.activeElement)) {
        tabReached = true;
        break;
      }
    }
    assert(tabReached,
      viewport + '/' + scheme + ': site queue tab unreachable with Tab keyboard');
    // The HTTP response can arrive before the replacement document has loaded.
    // Synchronize on the real navigation, otherwise aria-current is a race.
    const [viaKeyboard] = await Promise.all([
      reviewer.waitForResponse(r =>
        r.url() === base + url && r.request().method() === 'GET'),
      reviewer.waitForEvent('load'),
      reviewer.keyboard.press('Enter'),
    ]);
    assert(viaKeyboard.status() === 200,
      viewport + '/' + scheme + ': Enter cannot activate the moderator queue link');
    const current = reviewer.getByRole('navigation', { name: 'Очереди модератора' })
      .locator('a[aria-current="page"]');
    await current.waitFor({ state: 'visible' });
    assert(await current.count() === 1 && await current.getAttribute('href') === url,
      'keyboard-activated queue lost current tab marker');
  }
}

async function approveReadyCover(reviewer, owner, bookId, viewport, scheme, published = true) {
  const prefix = '/covers/' + bookId + '/main.webp';
  assert((await owner.context().request.get(base + prefix)).status() === 404,
    'unapproved processed cover leaked through public URL');
  // Bind to the exact decision route and book identity, not a visual CSS role.
  const decisionSelector = 'form[action^="/moderation/covers/"][action$="/decision"]';
  const candidates = reviewer.locator('article').filter({
    has: reviewer.locator(decisionSelector),
    hasText: 'Книга #' + bookId + ' ·',
  });
  let form;
  for (let attempt = 0; attempt < 50; attempt++) {
    const queue = await reviewer.goto(base + '/moderation/covers');
    assert(queue && queue.status() === 200,
      viewport + '/' + scheme + ': independent site reviewer cannot view cover queue');
    const count = await candidates.count();
    assert(count <= 1, 'multiple pending cover decisions for one book');
    if (count === 1) {
      form = candidates.locator(decisionSelector);
      assert(await form.count() === 1, 'reviewer queue lacks exact candidate form');
      break;
    }
    await reviewer.waitForTimeout(1000);
  }
  assert(form, viewport + '/' + scheme + ': exact pending cover decision not visible in moderator queue');
  const preview = await reviewer.context().request.get(
    base + (await candidates.locator('img[src^="/moderation/covers/"]').getAttribute('src'))
  );
  assert(preview.status() === 200, 'site reviewer could not preview protected WebP');
  const previewBytes = await preview.body();
  assert(previewBytes.subarray(0, 4).toString() === 'RIFF' &&
    previewBytes.subarray(8, 12).toString() === 'WEBP',
    'moderator preview was not a decoded WebP');
  // Inspect the protected image before making one final decision.
  assert((await owner.context().request.get(base + prefix)).status() === 404,
    'viewing the candidate must not publish the staged cover');
  assert(await form.locator('input[name=confirmed][type=hidden]').inputValue() === 'yes',
    'one-step approval must carry explicit final intent');
  const approval = form.getByRole('button', { name: 'Одобрить обложку', exact: true });
  assert(await approval.isVisible(), 'one-step approval must be available in the queue');
  assert(await form.locator('details.moderation-review-confirm').evaluate(node => !node.open),
    'the rejection form must start collapsed');
  const [decided, redirected] = await Promise.all([
    reviewer.waitForResponse(r =>
      r.request().method() === 'POST' && /\/moderation\/covers\/\d+\/decision$/.test(r.url())),
    reviewer.waitForNavigation({ url: base + '/moderation/covers', waitUntil: 'load' }),
    approval.focus().then(() => reviewer.keyboard.press('Enter')),
  ]);
  assert(decided.status() === 303,
    viewport + '/' + scheme + ': site moderator cover approval refused');
  // The queue URL is unchanged by the redirect. Wait for a new navigation,
  // armed before submission, rather than matching the already-loaded URL.
  assert(redirected && redirected.status() === 200, 'cover queue redirect did not complete');
  assert((await owner.context().request.get(base + prefix)).status() === (published ? 200 : 404),
    'cover approval must respect book publication independently');

  // MOD-UI-01: historical decisions and reviewer identities are site-private.
  const bookHistory = '/moderation/books/' + bookId + '/history';
  assert((await owner.context().request.get(base + bookHistory)).status() === 403,
    'Book owner obtained private moderator decision history');
  assert((await owner.context().request.get(
    base + '/moderation/books/reviews')).status() === 403,
    'Book owner obtained the reviewed-decision index');
  const historyResponse = await reviewer.goto(base + bookHistory);
  assert(historyResponse && historyResponse.status() === 200,
    'Site moderator cannot read the approved cover history');
  const historyHtml = await reviewer.content();
  assert(historyHtml.includes('Системная история книги #' + bookId) &&
    historyHtml.includes('Обложка: Одобрено') &&
    historyHtml.includes('Независимый модератор обложек'),
    'Site moderator history lost reviewer attribution');
  const reviewed = await reviewer.goto(
    base + '/moderation/books/reviews?kind=cover&outcome=approved');
  assert(reviewed && reviewed.status() === 200,
    'Site moderator cannot filter approved cover decisions');
  assert(await reviewer.locator('a[href="' + bookHistory + '"]').count() >= 1,
    'Reviewed decisions index lost the approved Book');
  assert((await reviewer.context().request.get(
    base + '/moderation/books/reviews?kind=chapter')).status() === 400,
    'Unexpected moderation decision type was accepted');
  const url = base + '/books/' + bookId;
  const ownerBook = await owner.context().request.get(url);
  assert(ownerBook.status() === 200, 'Owner cannot see the canonical Book page');
  assert(!(await ownerBook.text()).includes('Независимый модератор обложек'),
    'Owner Book page exposed the private reviewer identity');
  const visitor = await owner.context().browser().newContext();
  try {
    const publicBook = await visitor.request.get(url);
    assert(publicBook.status() === (published ? 200 : 404),
      'Anonymous Book access does not match registration status');
    assert(!(await publicBook.text()).includes('Независимый модератор обложек'),
      'Public Book page exposed the private reviewer identity');
  } finally {
    await visitor.close();
  }
}

async function verifyCoverReset(page, file) {
  const form = page.locator('.book-covers-form');
  const state = () => form.evaluate(node => {
    const image = node.querySelector('[data-cover-picker-image]');
    return {
      src: image.getAttribute('src'), hidden: image.hidden,
      placeholder: node.querySelector('[data-cover-picker-placeholder]').hidden,
      label: node.querySelector('[data-cover-picker-filename]').textContent,
      error: node.querySelector('[data-cover-picker-error]').textContent,
      files: node.querySelector('[data-cover-picker-input]').files.length,
    };
  });
  const before = await state();
  const frame = form.locator('label.book-cover-picker__frame');
  assert(await frame.evaluate(node => node.control === node.parentElement.querySelector('[data-cover-picker-input]')),
    'Cover frame must label the existing native input');
  const [chooser] = await Promise.all([page.waitForEvent('filechooser'), frame.click()]);
  assert(!chooser.isMultiple(), 'Cover frame must use the single upload slot');
  await chooser.setFiles({name: 'reset.png', mimeType: 'image/png', buffer: file});
  const preview = await state();
  assert(preview.files === 1 && preview.src?.startsWith('blob:') && !preview.hidden,
    'Native selection must display a local preview before reset');
  await form.getByRole('button', { name: 'Отменить изменения', exact: true }).click();
  assert(JSON.stringify(await state()) === JSON.stringify(before),
    'Reset must restore the previous approved cover or empty state and clear the file');
}

// Exercise the exact clickable regions, not the nearby Settings link.
async function verifyOwnerCoverShortcuts(page, bookId, hasCover) {
  const target = '/me/books/' + bookId + '/settings#bp-cover';
  const action = hasCover ? 'Изменить обложку книги' : 'Добавить обложку книги';
  const sources = [
    ['/me/books?q=' + encodeURIComponent(bookId), 'card', false],
    ['/me/books/' + bookId, 'main', true],
  ];
  for (const [source, kind, keyboard] of sources) {
    const response = await page.goto(base + source);
    assert(response && response.status() === 200, 'Owner source page unavailable: ' + source);
    const link = page.locator('a.owner-cover-action[href="' + target + '"]');
    assert(await link.count() === 1 && await link.isVisible(), 'Missing owner cover target: ' + source);
    assert((await link.getAttribute('aria-label')).startsWith(action), 'Wrong cover action label');
    assert(await link.locator('.owner-cover-action__icon svg').count() === 1, 'No visible edit cue');
    assert(await link.locator('img[src="/me/books/' + bookId + '/cover/' + kind + '.webp"]').count() ===
      (hasCover ? 1 : 0), 'Cover slot no longer reflects public visibility');
    const box = await link.boundingBox();
    assert(box && box.width >= 43.9 && box.height >= 43.9, 'Cover action too small for touch');
    const [opened] = await Promise.all([
      page.waitForResponse(r => r.url() === base + target.split('#')[0] && r.request().isNavigationRequest()),
      keyboard ? link.press('Enter') : link.click(),
    ]);
    assert(opened.status() === 200, 'Cover action must open the authorized editor');
    await page.waitForURL(base + target);
    assert(await page.locator('[data-cover-picker-input]').count() === 1, 'Cover editor lost native input');
  }
}

async function readyCover(page, bookId, viewport, scheme) {
  for (let i = 0; i < 50; i++) {
    const response = await page.goto(base + '/me/books/' + bookId + '/settings/covers');
    assert(response && response.status() === 200,
      viewport + '/' + scheme + ': owner settings lost authorization while processing');
    if (await page.getByText('Обложка одобрена модератором.').isVisible()) {
      assert(await page.locator('img[data-cover-picker-image]').getAttribute('src')
        === '/me/books/' + bookId + '/cover/main.webp',
      'Ready cover must use the B-owned published WebP');
      return;
    }
    assert(!(await page.getByText(/Ошибка обработки обложки|Модератор отклонил обложку/).isVisible()),
      viewport + '/' + scheme + ': worker rejected image');
    await page.waitForTimeout(1000);
  }
  throw new Error(viewport + '/' + scheme + ': S3/PG worker never marked cover done');
}

(async () => {
  const browser = await chromium.launch({ headless: true });
  try {
    const moderatorContext = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const moderator = await moderatorContext.newPage();
    const moderatorMail = 'cover.site.reviewer.' + process.env.GITHUB_RUN_ID + '@example.invalid';
    await registerFixture(moderator, base, moderatorMail, randomBytes(24).toString('hex'));
    await setFixtureDisplayName(moderator, 'Независимый модератор обложек');
    const reviewerId = pg("SELECT id FROM users WHERE email_normalized='" + moderatorMail + "'");
    assert(/^[1-9]\d*$/.test(reviewerId), 'moderator fixture must be newly registered');
    pg('INSERT INTO account_roles(user_id,role,is_active) VALUES(' + reviewerId + ", 'moderator', TRUE)");
    for (const [viewport, width, height] of [['desktop', 1440, 900], ['mobile', 390, 844]]) {
      for (const scheme of ['light', 'dark']) {
        const context = await browser.newContext({
          viewport: { width, height }, colorScheme: scheme,
        });
        const page = await context.newPage();
        const title = 'Обложка из браузера ' + viewport + ' ' + scheme;
        await registerFixture(page, base, 'cover.browser.' + viewport + '.' + scheme + '@example.test', randomBytes(24).toString('hex'));
        await setFixtureDisplayName(page, 'Автор обложки ' + viewport + scheme);
        require('./book_creation_permission_ci.cjs').grantBookCreationForIsolatedCi('cover.browser.' + viewport + '.' + scheme + '@example.test');

        const accountNav = await openAccountNavigation(page);
        await accountNav.locator('summary').filter({ hasText: /^Книги и авторство$/ }).click();
        await accountNav.getByRole('link', { name: 'Мои книги', exact: true }).click();
        await page.waitForURL('**/me/books');
        // S019: exercise the header action at both viewport sizes.
        if (viewport === 'desktop') {
          const create = page.getByRole('navigation', { name: 'Основная навигация' })
            .getByRole('link', { name: 'Создать книгу' });
          assert(await create.isVisible(), 'Desktop header must offer book registration');
          await create.click();
        } else {
          await page.locator('.site-mobile-menu__trigger').click();
          const create = page.getByRole('navigation', { name: 'Мобильная навигация' })
            .getByRole('link', { name: 'Создать книгу' });
          assert(await create.isVisible(), 'Mobile menu must offer book registration');
          await create.click();
        }
        await page.getByLabel('Название книги').fill(title);
        await page.getByLabel('Язык', { exact: true }).fill('ru');
        const metadataFlag = process.env.TOR_BOOK_METADATA_IMPORT_ENABLED;
        const rulateEnabled = metadataFlag === undefined || metadataFlag === '1';
        // Synthetic source only. No successful request to the external site in CI.
        const rulateSource = 'https://tl.rulate.ru/book/' + (9000000000
          + (viewport === 'desktop' ? 100 : 200) + (scheme === 'light' ? 1 : 2));
        if (rulateEnabled) {
          await page.locator('[data-new-book-tab="origin"]').click();
          await page.locator('form[action="/me/books"] [name="extra_source_1"]').fill(rulateSource);
        }
        await page.getByRole('button', { name: 'Создать книгу' }).click();
        await page.waitForURL(url => /^\/books\/\d+$/.test(url.pathname));
        const bookId = page.url().split('/').pop();
        await verifyOwnerCoverShortcuts(page, bookId, false);

        // A second form with the same title must show a useful 409, not a blank error.
        await page.goto(base + '/me/books/new');
        await page.getByLabel('Название книги').fill(title);
        await page.getByLabel('Язык', { exact: true }).fill('ru');
        const [duplicateResponse] = await Promise.all([
          page.waitForResponse(r => r.url() === base + '/me/books' &&
            r.request().method() === 'POST'),
          page.getByRole('button', { name: 'Создать книгу' }).click(),
        ]);
        assert(duplicateResponse.status() === 409,
          'S019: duplicate title must return 409');
        assert(await page.getByRole('heading', { name: 'Книга не создана' }).isVisible(),
          'S019: duplicate title must explain the failure in Russian');
        assert(await page.getByRole('link', { name: 'Проверить каталог' }).isVisible(),
          'S019: duplicate response must offer a useful next action');
        // S020: edited Chinese and English aliases are claimed and protected.
        await page.goto(base + '/me/books/' + bookId + '/settings/titles');
        const chineseAlias = '修仙之路 ' + viewport + ' ' + scheme;
        const englishAlias = 'Immortal Path ' + viewport + ' ' + scheme;
        await page.getByLabel('Оригинальное название').fill(chineseAlias);
        await page.getByLabel('Альтернативное название 1 (например, английское)')
          .fill(englishAlias);
        await page.getByRole('button', { name: 'Сохранить названия' }).click();
        await page.waitForURL(base + '/me/books/' + bookId + '/settings');
        await page.goto(base + '/me/books/' + bookId + '/settings/titles');
        assert(await page.getByLabel('Оригинальное название').inputValue() === chineseAlias,
          'S020: edited Chinese original title must persist');
        assert(await page.getByLabel('Альтернативное название 1 (например, английское)')
          .inputValue() === englishAlias, 'S020: edited English alias must persist');
        await page.goto(base + '/me/books/new');
        await page.getByLabel('Название книги').fill('Другая книга ' + viewport + scheme);
        assert(await page.locator('#book-original-title').isVisible(), 'metadata must be visible in the unified form');
        await page.getByLabel('Оригинальное название').fill(chineseAlias);
        // A blur between pointerdown and click must not collapse the suggestions
        // above the submit button, especially in the narrow mobile layout.
        const suggestions = page.locator('#book-title-suggestions p');
        await suggestions.waitFor({ state: 'visible' });
        const [aliasConflict] = await Promise.all([
          page.waitForResponse(r => r.url() === base + '/me/books' &&
            r.request().method() === 'POST'),
          page.getByRole('button', { name: 'Создать книгу' }).click(),
        ]);
        assert(aliasConflict.status() === 409,
          'S020: edited Chinese title blocks new duplicate registration');
        // S020: a member-scoped origin editor persists data without changing publication.
        await page.goto(base + '/me/books/' + bookId + '/settings/origin');
        await page.getByLabel('Язык оригинала (например, zh, en)').fill('zh');
        await page.getByLabel('Год выпуска').fill('2024');
        await page.getByLabel('Раздел каталога').selectOption('novels/chinese');
        await page.getByRole('button', { name: 'Сохранить сведения' }).click();
        await page.waitForURL(base + '/me/books/' + bookId + '/settings#bp-origin');
        await page.goto(base + '/me/books/' + bookId + '/settings/origin');
        assert(await page.getByLabel('Язык оригинала (например, zh, en)').inputValue() === 'zh',
          'S020: original language persists');
        assert(await page.getByLabel('Год выпуска').inputValue() === '2024',
          'S020: release year persists');
        assert(await page.getByLabel('Раздел каталога').inputValue() === 'novels/chinese',
          'S020: catalog section persists');
        // S020: a real member-scoped settings index, annotation and status roundtrip.
        await page.goto(base + '/me/books/' + bookId + '/settings');
        const globalPicker = page.locator('[data-tor-appearance] summary');
        await globalPicker.waitFor({state:'visible'});
        await page.locator('[data-support-open]').waitFor({state:'visible'});
        assert(await page.locator('[data-support-open]').count() === 1,
          'GLOBAL-UI-01: owner properties must have exactly one support trigger');
        assert(!await page.locator('[data-support-panel]').isVisible(),
          'GLOBAL-UI-01: support must not open over owner forms');
        const mainForm = page.locator('#bp-main form[data-property-save-form]');
        const descriptionField = mainForm.getByLabel('Описание', { exact: true });
        assert(await descriptionField.isVisible(),
          'S020: main tab embeds the actual description editor');
        const titleBefore = await mainForm.getByLabel('Основное название', { exact: true }).inputValue();
        const annotation = 'Редакторское описание ' + viewport + ' ' + scheme;
        await descriptionField.fill(annotation);
        const [descriptionSaved] = await Promise.all([
          page.waitForResponse(r => r.url() === base + '/me/books/' + bookId +
            '/settings/titles' && r.request().method() === 'POST'),
          mainForm.locator('[data-property-save]').click(),
        ]);
        assert(descriptionSaved.status() === 303, 'S020: unified main form saves the description');
        await page.waitForURL(base + '/me/books/' + bookId + '/settings');
        assert(await descriptionField.inputValue() === annotation,
          'S020: description persists and scoped redirect works');
        assert(await mainForm.getByLabel('Основное название', { exact: true }).inputValue() === titleBefore,
          'S020: description-only save preserves the title');
        await page.goto(base + '/me/books/' + bookId + '/settings?tab=release');
        const projectForm = page.locator('#bp-release .bp-project-form');
        assert(await projectForm.isVisible(), 'S020: publication tab must embed the status editor');
        await projectForm.getByLabel('Статус перевода').selectOption('paused');
        const [statusSaved] = await Promise.all([
          page.waitForResponse(r => r.url() === base + '/me/books/' + bookId +
            '/settings/project-status' && r.request().method() === 'POST'),
          projectForm.getByRole('button', { name: 'Сохранить', exact: true }).click(),
        ]);
        assert(statusSaved.status() === 303, 'S020: publication form must save status');
        await page.waitForURL(base + '/me/books/' + bookId + '/settings#bp-release');
        await page.goto(base + '/me/books/' + bookId + '/settings?tab=release');
        assert(await projectForm.getByLabel('Статус перевода').inputValue() === 'paused',
          'S020: project status persists after member-scoped redirect');
        // S019: the same normalized URL from any site must not create a duplicate.
        // Keep query and path semantics; no external URL fetch.
        const providerId = (viewport === 'desktop' ? 910100 : 910200)
          + (scheme === 'light' ? 1 : 2);
        await page.goto(base + '/me/books/new');
        await page.getByLabel('Название книги').fill('Исходная книга ' + providerId);
        assert(await page.locator('#book-original-title').isVisible(), 'metadata must be visible in the unified form');
        await page.locator('[data-new-book-tab="origin"]').click();
        await page.getByLabel('Ссылка на первоисточник')
          .fill('http://www.example.org/work/' + providerId + '/');
        await page.getByRole('button', { name: 'Создать книгу' }).click();
        await page.waitForURL(url => /^\/books\/\d+$/.test(url.pathname));
        await page.goto(base + '/me/books/new');
        await page.getByLabel('Название книги').fill('Совсем другое название ' + providerId);
        assert(await page.locator('#book-original-title').isVisible(), 'metadata must be visible in the unified form');
        await page.locator('[data-new-book-tab="origin"]').click();
        await page.getByLabel('Ссылка на первоисточник')
          .fill('https://example.org/work/' + providerId);
        const [providerDuplicate] = await Promise.all([
          page.waitForResponse(r => r.url() === base + '/me/books' &&
            r.request().method() === 'POST'),
          page.getByRole('button', { name: 'Создать книгу' }).click(),
        ]);
        assert(providerDuplicate.status() === 409,
          'S019: identical normalized URL under changed title must be rejected');
        assert(await page.getByRole('heading', { name: 'Книга не создана' }).isVisible(),
          'S019: generic URL conflict must preserve actionable error page');
        // S019: an actual original and a mirror may be from arbitrary hosts.
        // Registration must claim both in one transaction without fetching them.
        const workNum = providerId + 500000;
        const chineseOriginal = 'https://fiction.example.cn/novel/' + workNum;
        const mirrorLink = 'https://mirror.example.org/work/' + workNum;
        await page.goto(base + '/me/books/new');
        await page.getByLabel('Название книги')
          .fill('Перевод китайского оригинала ' + workNum);
        assert(await page.locator('#book-original-title').isVisible(), 'metadata must be visible in the unified form');
        await page.locator('[data-new-book-tab="origin"]').click();
        await page.getByLabel('Ссылка на первоисточник').fill(chineseOriginal);
        await page.getByLabel('Дополнительная ссылка на это произведение').fill(mirrorLink);
        await page.getByRole('button', { name: 'Создать книгу' }).click();
        await page.waitForURL(url => /^\/books\/\d+$/.test(url.pathname));
        const sourceBookId = page.url().split('/').pop();
        await page.getByRole('link', { name: 'Свойства книги', exact: true }).click();
        await page.goto(base + '/me/books/' + sourceBookId + '/settings/sources');
        assert(await page.getByLabel('Ссылка на оригинал').inputValue() === chineseOriginal,
          'S019: source settings must show the existing original');
        assert(await page.getByLabel('Дополнительная ссылка на произведение')
          .inputValue() === mirrorLink, 'S019: existing mirror must be shown');
        const editedMirror = 'https://mirror.example.org/updated/' + workNum;
        await page.getByLabel('Дополнительная ссылка на произведение').fill(editedMirror);
        const [linksSaved] = await Promise.all([
          page.waitForResponse(r => r.url() === base + '/me/books/' + sourceBookId +
            '/settings/sources' && r.request().method() === 'POST'),
          page.getByRole('button', { name: 'Сохранить ссылки' }).click(),
        ]);
        assert(linksSaved.status() === 303, 'S019: member may save URLs');
        await page.waitForURL(base + '/me/books/' + sourceBookId + '/settings#bp-origin');
        await page.goto(base + '/me/books/' + sourceBookId + '/settings/sources');
        assert(await page.getByLabel('Дополнительная ссылка на произведение')
          .inputValue() === editedMirror, 'S019: saved mirror must survive reload');

        await page.goto(base + '/me/books/new');
        await page.getByLabel('Название книги').fill('Другое название зеркала ' + workNum);
        assert(await page.locator('#book-original-title').isVisible(), 'metadata must be visible in the unified form');
        await page.locator('[data-new-book-tab="origin"]').click();
        await page.getByLabel('Ссылка на первоисточник').fill(editedMirror);
        const [mirrorDuplicate] = await Promise.all([
          page.waitForResponse(r => r.url() === base + '/me/books' &&
            r.request().method() === 'POST'),
          page.getByRole('button', { name: 'Создать книгу' }).click(),
        ]);
        assert(mirrorDuplicate.status() === 409,
          'S019: a supplied mirror URL must prevent duplicate registration');
        assert(await page.getByRole('heading', { name: 'Книга не создана' }).isVisible(),
          'S019: conflict must not reveal private book details');
        await page.goto(base + '/me/books/' + bookId);

        await page.getByRole('link', { name: 'Добавить главу' }).click();
        assert(await page.getByLabel('Номер главы').inputValue() === '1',
          'S021: new book starts with automatic chapter number 1');
        await page.getByLabel('Название главы').fill('Проверочная глава');
        await page.getByLabel('Текст главы').fill('Опубликованный текст с обложкой.');
        await page.getByRole('button', { name: 'Сохранить главу' }).click();
        await page.waitForURL(base + '/books/' + bookId);
        assert(await page.getByRole('button', { name: 'Опубликовать книгу' }).count() === 0,
          'Manual book publication must be absent');
        const awaitingApproval = await page.goto(base + '/books/' + bookId);
        assert(awaitingApproval && awaitingApproval.status() === 200,
          'Owner must see the closed book on the canonical page');
        assert(await page.getByRole('heading', { name: 'Ожидает модерации', exact: true }).isVisible());
        const guestCheck = await browser.newContext();
        try {
          assert((await guestCheck.request.get(base + '/books/' + bookId)).status() === 404,
            'Guest must not see the pending book');
        } finally {
          await guestCheck.close();
        }
        approvePendingBookForIsolatedCi(bookId);
        const approved = await page.goto(base + '/books/' + bookId);
        assert(approved && approved.status() === 200,
          'Test-approved Book must become visible without changing author release');

        await require('./owner_navigation.cjs')(page, base, bookId, scheme);
        let response = await page.goto(base + '/me/books/' + bookId + '/settings/covers');
        assert(response && response.status() === 200,
          viewport + '/' + scheme + ': real owner cover page unavailable');
        const csp = response.headers()['content-security-policy'];
        assert(csp && csp.includes("script-src 'self'") && csp.includes("img-src 'self' blob:"),
          'Page-specific restrictive CSP lost');
        if (rulateEnabled) {
          const importer = page.locator('#cover-link-import');
          assert(await importer.isVisible(), 'Cover link input missing');
          assert(await importer.locator('datalist option').evaluateAll(options =>
            options.map(option => option.value)).then(values => values.includes(rulateSource)),
            'Saved Rulate source must remain a link suggestion');
          assert(await page.locator('#bp-cover form').count() === 1,
            'Link import and local upload must share one form');
          const csrf = await page.locator('.book-covers-form [name="csrf_token"]').inputValue();
          const upload = (token, source) => context.request.post(base + '/me/books/' + bookId + '/cover', {
            headers: { Origin: base },
            multipart: { csrf_token: token, rulate_book: source },
            maxRedirects: 0,
          });
          assert((await upload('invalid', rulateSource)).status() === 403,
            'Rulate cover import accepted invalid CSRF');
          assert((await upload(csrf, 'https://127.0.0.1/book/1')).status() === 400,
            'Rulate cover import accepted an external host');
          assert((await upload(csrf, 'https://tl.rulate.ru/book/9000000001')).status() === 400,
            'Rulate cover import accepted a source not saved on this book');
          const directRejected = await context.request.post(base + '/me/books/' + bookId + '/cover', {
            headers: { Origin: base },
            multipart: { csrf_token: csrf, cover_url: 'https://127.0.0.1/cover.png' },
            maxRedirects: 0,
          });
          assert(directRejected.status() === 303 &&
            directRejected.headers().location.includes('cover_error=invalid-link'),
            'Direct cover import must reject a local IP before network access');
          assert((await page.locator('.book-covers-status').textContent()).trim() === '',
            'Rejected imports must not register an image');
          await page.goto(base + '/me/books/' + bookId + '/settings?rulate_error=unavailable#bp-cover');
          assert(await page.locator('#cover-link-import .rulate-cover-feedback[role="alert"]').isVisible(),
            'Remote import failure must be explained on the owner editor');
          await page.goto(base + '/me/books/' + bookId + '/settings/covers');
          assert(await page.locator('.rulate-cover-feedback').count() === 0,
            'Normal cover editor must not display a stale import failure');
          console.log('TOR_RULATE_COVER_NEGATIVE_OK ' + viewport + '/' + scheme);
        } else {
          assert(await page.locator('#cover-link-import').count() === 0,
            'Disabled metadata import exposed an active cover form');
        }
        await shot(page, viewport, scheme, 'empty');

        const file = await actualPng(page);
        await verifyCoverReset(page, file);
        const [chooser] = await Promise.all([
          page.waitForEvent('filechooser'),
          page.locator('label.book-cover-picker__frame').click(),
        ]);
        await chooser.setFiles({
          name: 'ci-real-cover.png', mimeType: 'image/png', buffer: file,
        });
        await page.waitForFunction(() => {
          const image = document.querySelector('[data-cover-picker-image]');
          return image && !image.hidden && image.src.startsWith('blob:');
        });
        assert(await page.locator('[data-cover-picker-filename]').textContent()
          === 'ci-real-cover.png', 'NEwBOO local preview did not update');
        await assertCoverPaste(page, file);
        // Keep real clipboard submission covered; one matrix case sends the
        // generic browser MIME through the native form and production server.
        if (viewport === 'desktop' && scheme === 'light') {
          const webp = require('./cover_autorepair_fixture.cjs')();
          await page.locator('[data-cover-picker-input]').setInputFiles({
            name: 'generic-cover.webp', mimeType: 'application/octet-stream', buffer: webp,
          });
          assert(await page.locator('[data-cover-picker-filename]').textContent() === 'generic-cover.webp',
            'generic WebP with ICC must not be discarded by the picker');
          await page.waitForFunction(() => {
            const image = document.querySelector('[data-cover-picker-image]');
            return image?.complete && image.naturalWidth === 80 && image.naturalHeight === 120;
          });
        }
        await shot(page, viewport, scheme, 'selected');

        await page.locator('.book-covers-form').getByRole('button', { name: 'Сохранить', exact: true }).click();
        await page.waitForURL(base + '/me/books/' + bookId + '/settings#bp-cover');
        await verifyModeratorWorkbench(moderator, page, viewport, scheme, width, height);
        await approveReadyCover(moderator, page, bookId, viewport, scheme);
        await readyCover(page, bookId, viewport, scheme);
        await verifyOwnerCoverShortcuts(page, bookId, true);
        await verifyCoverReset(page, file);
        await shot(page, viewport, scheme, 'ready');
        if (viewport === 'desktop' && scheme === 'light') {
          await require('./team_artwork_browser.cjs')(page, moderator, browser, base, file);
        }
        if (scheme === 'light') {
          await require('./enot_reader_audit.cjs')(moderatorContext, base, output, viewport, width, height, [
            ['/moderation/books/alerts', '/moderation/books/alerts'],
            ['/moderation/books/control', '/moderation/books/control'],
            ['/moderation/books/reviews', '/moderation/books/reviews'],
            ['/moderation/layers/covers', '/moderation/layers/covers'],
            ['/moderation/teams/media', '/moderation/teams/media'],
            ['/moderation/books/{id}/cover-history', '/moderation/books/' + bookId + '/cover-history'],
            ['/moderation/books/{id}/history', '/moderation/books/' + bookId + '/history'],
            ['/moderation/books/{id}/registration-history', '/moderation/books/' + bookId + '/registration-history'],
          ], 'existing-moderator');
        }

        // S019: published book appears as a hint before a duplicate is submitted.
        await page.goto(base + '/me/books/new');
        await page.getByLabel('Название книги').fill(title);
        await page.waitForFunction(id =>
          document.querySelector('#book-title-suggestions a[href="/books/' + id + '"]') !== null,
          bookId, { timeout: 10000 });
        const hint = page.locator('#book-title-suggestions');
        assert(await hint.getByRole('link', { name: title }).isVisible(),
          'S019: published title hint must point to the real book');
        // The owner projection intentionally uses the private cover slot.
        // Reader mode must still render only the approved public variant.
        const publicBook = await page.goto(base + '/books/' + bookId + '?view=reader');
        assert(publicBook && publicBook.status() === 200, 'Published book lost');
        assert(await page.locator('img[src="/me/books/' + bookId + '/cover/main.webp"]').count() === 0,
          'Reader view exposed the owner cover slot');
        assert(await page.locator('img[src="/covers/' + bookId + '/main.webp"]').count() === 1,
          'Published book does not display its verified cover');
        const card = await context.request.get(base + '/covers/' + bookId + '/card.webp');
        const main = await context.request.get(base + '/covers/' + bookId + '/main.webp');
        for (const [kind, image] of [['card', card], ['main', main]]) {
          assert(image.status() === 200, kind + ': public WebP HTTP is not readable');
          const bytes = await image.body();
          assert(bytes.subarray(0, 4).toString() === 'RIFF' &&
            bytes.subarray(8, 12).toString() === 'WEBP',
          kind + ': invalid WebP bytes');
          if (process.env.TOR_COVER_EXPECT_LOSSY_WEBP === '1') {
            assert(bytes.subarray(12, 16).toString() === 'VP8 ',
              kind + ': opt-in WebP must be lossy VP8, not VP8L lossless');
          }
        }
        await page.goto(base + '/catalog?q=' + encodeURIComponent(title));
        assert(await page.locator('img[src="/covers/' + bookId + '/card.webp"]').count() >= 1,
          'Cover missing from real search results');
        const homeProbe = await attachPageProbe(page);
        homeProbe.resetNetwork();
        await page.goto(base + '/');
        const coverSelector = 'img[src="/covers/' + bookId + '/card.webp"]';
        assert(await page.locator(coverSelector).count() >= 1,
          'Cover missing from real home showcase');
        const initialHome = await captureHome(page, homeProbe, 'existing-context-home');
        await page.locator(coverSelector).first().scrollIntoViewIfNeeded();
        await page.waitForFunction(selector => {
          const image = document.querySelector(selector);
          return image?.complete && image.naturalWidth > 0;
        }, coverSelector, { timeout: 15000 });
        const decodedHome = await captureHome(page, homeProbe, 'real-cover-decoded');
        assert(decodedHome.home.loadedCovers > 0 && decodedHome.home.loadedCoverPixels > 0,
          'Missing decoded public WebP witness');
        reportHome(browser, output, 'client-perf-home-cover-' + viewport + '-' + scheme + '.json',
          'real-pg-minio-public-webp-authenticated-owner', [
            {device:viewport,scheme,phase:'initial',sample:initialHome},
            {device:viewport,scheme,phase:'decoded',sample:decodedHome},
          ]);

        const anon = await browser.newContext();
        const denied = await anon.request.get(base + '/me/books/' + bookId + '/settings/covers', {
          maxRedirects: 0,
        });
        assert(denied.status() === 303,
          'Anonymous browser must not open owner cover settings');
        if (viewport === 'desktop' && scheme === 'light') {
          await page.goto(base + '/me/books/new');
          const draftTitle = 'Приватная обложка регистрации ' + process.env.GITHUB_RUN_ID;
          await page.getByLabel('Название книги').fill(draftTitle);
          await page.getByRole('button', { name: 'Создать книгу', exact: true }).click();
          await page.waitForURL(url => /^\/books\/\d+$/.test(url.pathname));
          const draftId = page.url().split('/').pop();
          await page.goto(base + '/me/books/' + draftId + '/settings/covers');
          await page.locator('[data-cover-picker-input]').setInputFiles({
            name: 'draft.png', mimeType: 'image/png', buffer: await actualPng(page),
          });
          await page.locator('.book-covers-form').getByRole('button', { name: 'Сохранить', exact: true }).click();
          await page.waitForURL(base + '/me/books/' + draftId + '/settings#bp-cover');
          const privatePath = '/me/books/' + draftId + '/cover/card.webp';
          const reviewPath = '/moderation/books/' + draftId + '/cover/card.webp';
          for (let i = 0; i < 50; i++) {
            if ((await context.request.get(base + privatePath)).status() === 200) break;
            await page.waitForTimeout(1000);
          }
          assert((await context.request.get(base + privatePath)).status() === 200,
            'processed private draft cover missing');
          assert((await anon.request.get(base + privatePath)).status() === 401,
            'anonymous visitor can read private cover');
          assert((await moderatorContext.request.get(base + privatePath)).status() === 404,
            'nonowner can read private owner endpoint');
          assert((await context.request.get(base + reviewPath)).status() === 403,
            'ordinary owner can read moderator endpoint');
          assert((await anon.request.get(base + '/covers/' + draftId + '/card.webp')).status() === 404,
            'private draft cover became public');
          await page.goto(base + '/me/books');
          const privateCard = page.locator('img[src="' + privatePath + '"]');
          assert(await privateCard.count() === 1, 'draft cover missing from owner list');
          await privateCard.scrollIntoViewIfNeeded();
          await page.waitForFunction(path => {
            const img = document.querySelector('img[src="' + path + '"]');
            return img?.complete && img.naturalWidth > 0;
          }, privatePath);
          await page.goto(base + '/me/books/' + draftId + '/settings/covers');
          assert(await page.locator('img[data-cover-picker-image]').getAttribute('src') ===
            '/me/books/' + draftId + '/cover/main.webp', 'draft properties lost cover');
          await page.goto(base + '/me/books/' + draftId);
          await page.getByRole('link', { name: 'Добавить главу' }).click();
          await page.getByLabel('Название главы').fill('Глава');
          await page.getByLabel('Текст главы').fill('Текст для проверки регистрации.');
          await page.getByRole('button', { name: 'Сохранить главу' }).click();
          await page.waitForURL(base + '/books/' + draftId);
          assert(await page.getByRole('button', { name: 'Опубликовать книгу' }).count() === 0);
          assert((await page.goto(base + '/books/' + draftId)).status() === 200);
          assert(await page.getByRole('heading', { name: 'Ожидает модерации', exact: true }).isVisible());
          await moderator.goto(base + '/moderation/books/registrations?q=' + draftId);
          const registrationArt = moderator.locator('img[src="' + reviewPath + '"]');
          assert(await registrationArt.count() === 1, 'registration queue missing private cover');
          await registrationArt.scrollIntoViewIfNeeded();
          await moderator.waitForFunction(path => {
            const img = document.querySelector('img[src="' + path + '"]');
            return img?.complete && img.naturalWidth > 0;
          }, reviewPath);
          await approveReadyCover(moderator, page, draftId, viewport, scheme, false);
          assert((await context.request.get(base + privatePath)).status() === 200,
            'approved cover of still-private book disappeared');
          await moderator.goto(base + '/moderation/books/registrations?q=' + draftId);
          assert(await moderator.locator('img[src="' + reviewPath + '"]').count() === 1,
            'approved cover disappeared from registration queue');
          assert((await moderatorContext.request.get(base + reviewPath)).status() === 200,
            'registration reviewer cannot read approved private cover');
          assert((await anon.request.get(base + '/covers/' + draftId + '/card.webp')).status() === 404,
            'cover approval accidentally exposed a book pending registration');
          console.log('S025_PRIVATE_COVER_PREVIEW_OK');
        }
        await anon.close();
        // Existing real PG/S3 route, with the cover selected before the book exists.
        if (scheme === 'light') {
          await page.goto(base + '/me/books/new');
          const initialTitle = 'Обложка при создании ' + viewport + ' ' + scheme;
          await page.getByLabel('Название книги').fill(initialTitle);
          const picker = page.locator('#new-book-cover-picker');
          assert(await picker.isVisible(), 'registration cover missing with storage enabled');
          const initialFile = await actualPng(page);
          await page.locator('#new-book-cover-file').setInputFiles({
            name: 'initial-cover.png', mimeType: 'image/png', buffer: initialFile,
          });
          await page.waitForFunction(() => {
            const image = document.getElementById('new-book-cover-image');
            return image?.src.startsWith('blob:') && image.complete && image.naturalWidth > 0;
          });
          assert(pg("SELECT count(*) FROM books WHERE title='" + initialTitle + "'") === '0',
            'picking a cover must not create a book');
          await page.locator('[data-new-book-tab="origin"]').click();
          assert(await picker.isVisible() && await picker.getAttribute('data-cover-selected') === 'manual',
            'cover selection lost when switching panes');
          const [creation, upload] = await Promise.all([
            page.waitForResponse(r => r.url() === base + '/me/books' && r.request().method() === 'POST'),
            page.waitForResponse(r => /\/me\/books\/\d+\/cover$/.test(r.url()) && r.request().method() === 'POST'),
            page.getByRole('button', { name: 'Создать книгу', exact: true }).click(),
          ]);
          assert(creation.status() === 303 && upload.status() === 303,
            'creation and native moderated cover upload must both succeed');
          assert(!upload.headers().location.includes('cover_error='));
          await page.waitForURL(url => /^\/books\/\d+$/.test(url.pathname));
          const initialId = page.url().split('/').pop();
          assert(pg("SELECT count(*) FROM books WHERE title='" + initialTitle + "'") === '1',
            'cover registration created duplicate book');
          assert((await page.goto(base + '/books/' + initialId)).status() === 200,
            'new owner canonical page must be available');
          assert(await page.locator('#book-state').getByText('Ожидает модерации', { exact: false }).isVisible(),
            'new book must remain pending registration');
          const initialGuest = await browser.newContext();
          try {
            assert((await initialGuest.request.get(base + '/books/' + initialId)).status() === 404,
              'cover selection must not expose the unapproved book');
            assert((await initialGuest.request.get(base + '/covers/' + initialId + '/main.webp')).status() === 404,
              'cover selection must not expose its private image');
          } finally {
            await initialGuest.close();
          }
          console.log('S019_CREATE_COVER_OK ' + viewport);
        }
        await context.close();
        console.log('H-web-11 PASS: ' + viewport + ' ' + scheme +
          ' real session -> published book -> S3 -> PostgreSQL worker -> public WebP');
      }
    }
  } finally {
    await browser.close();
  }
})().catch(error => {
  console.error(error.stack || error);
  process.exitCode = 1;
});
