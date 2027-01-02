const { registerFixture } = require('./browser_auth_fixture.cjs');
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// Real desktop/mobile acceptance: draft-book release and immediate public free Save.
const { randomBytes } = require('node:crypto');
const { setFixtureDisplayName } = require('./browser_profile_fixture.cjs');
const { chromium } = require('playwright');
const fs = require('node:fs');
const path = require('node:path');
const { performance } = require('node:perf_hooks');
const { reviewWithSupport } = require('./enot_registration_review.cjs');

const { inspectChapterRelease } = require('./author_release_visual.cjs');
const openingSettings = require('./author_opening_settings_visual.cjs');
const { assertPinnedPublicCsp } = require('./flow_csp_fixture.cjs');
const { reviewPrivateMatrix } = require('./ui_private_matrix.cjs');

const base = 'http://127.0.0.1:3098';
const out = process.env.TOR_AUTHOR_SHOTS || 'author-chapter-shots';
fs.mkdirSync(out, { recursive: true });

function assert(ok, reason) {
  if (!ok) throw new Error(reason);
}

// Report checkpoints without changing browser assertions, waits, or fixtures.
const timingScenario = 'tools/author_chapter_visual_smoke.cjs';
function reportPhase(phase, viewport, started) {
  const finished = performance.now();
  console.log(`CI_BROWSER_PHASE_SECONDS scenario=${timingScenario} phase=${phase} viewport=${viewport} seconds=${((finished - started) / 1000).toFixed(3)}`);
  return finished;
}

async function inspect(page, viewport, name) {
  const sizes = await page.evaluate(() => ({
    doc: document.documentElement.scrollWidth,
    window: document.documentElement.clientWidth,
    body: document.body.scrollWidth,
  }));
  if (sizes.doc > sizes.window + 1 || sizes.body > sizes.window + 1) {
    // Geometry only: never emit book text, account names, cookies or HTML.
    const overflow = await page.evaluate(() => Array.from(document.querySelectorAll('body *'))
      .map(node => ({tag: node.tagName, cls: typeof node.className === 'string' ? node.className : '',
        rect: node.getBoundingClientRect()}))
      .filter(({rect}) => rect.width > 0 && rect.height > 0 &&
        (rect.right > document.documentElement.clientWidth + 1 || rect.left < -1))
      .slice(0, 12).map(({tag, cls, rect}) => ({tag, cls, left: rect.left, right: rect.right})));
    console.log('BOOK_UI_OVERFLOW_GEOMETRY ' + JSON.stringify(overflow));
  }
  assert(
    sizes.doc <= sizes.window + 1 && sizes.body <= sizes.window + 1,
    viewport + '/' + name + ': horizontal overflow ' + JSON.stringify(sizes)
  );
  if (name === 'creator-followed') {
    const section = page.getByRole('region', {name: 'Подписки на авторов', exact: true});
    assert(await section.isVisible() && await section.locator('h1').count() === 0,
      viewport + '/' + name + ': missing named workspace or duplicate heading');
  } else {
    assert(await page.locator('h1').isVisible(), viewport + '/' + name + ': missing heading');
  }
  const role=name.startsWith('book-index-')||name.startsWith('author-form-')?'page':
    name.startsWith('book-workspace-')?'book':null;
  if(role) await require('./enot_typography_roles.cjs').assertHeadingRole(
    page.locator('h1'),role === 'book' ? ['book','compact'] : [role],viewport+'/'+name);
  await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'author-' + viewport + '-' + name + '.png');
  if (manualVisualReviewEnabled()) await page.screenshot({
    path: path.join(out, 'author-' + viewport + '-' + name + '.png'),
    fullPage: true,
  });
}

// UI-MOB-01: keep the full navigable account menu, but not duplicate
// global logout/header chrome on author pages in narrow viewports.
async function inspectCompactAuthorNav(page, label) {
  const nav = page.locator('.author-workspace .account-sidebar');
  const box = await nav.boundingBox();
  assert(box && box.height <= 160,
    label + ': author navigation uses too much of the first screen (' +
    (box ? box.height : 'missing') + 'px)');
  assert(await nav.locator('.account-sidebar__header').isHidden(),
    label + ': decorative author nav heading still consumes space');
  assert(await nav.locator('form[action="/logout"], .account-sidebar__logout').count() === 0,
    label + ': logout must not exist in author navigation');
  const accountTrigger = page.locator('.site-account-menu__trigger');
  if (await accountTrigger.isVisible()) {
    await accountTrigger.click();
    const logout = page.locator('#tor-account-menu form[action="/logout"] button');
    assert(await logout.isVisible(), label + ': account menu lost accessible logout');
    assert(await logout.textContent() === 'Выйти', label + ': logout label missing');
    await page.keyboard.press('Escape');
    assert(await page.locator('#tor-account-menu').isHidden());
  } else {
    const menu = page.locator('.site-mobile-menu > summary');
    assert(await menu.isVisible(), label + ': no accessible global navigation');
    await menu.click();
    assert(await page.locator('.site-mobile-nav form[action="/logout"] button').isVisible(),
      label + ': compact author navigation lost accessible logout');
    await menu.click();
  }
  const toggle = nav.locator('#account-workspace-nav-toggle');
  assert(await nav.locator('.dashboard-nav').isHidden(), label + ': menu is not collapsed');
  assert((await nav.locator('.workspace-nav-toggle__label').boundingBox()).height >= 44);
  await toggle.focus();
  await page.keyboard.press('Space');
  const groups = nav.locator('.account-nav-group summary');
  assert(await groups.count() === 2, label + ': native account menu groups missing');
  for (let i = 0; i < 2; i++) {
    const summary = await groups.nth(i).boundingBox();
    assert(summary && summary.height >= 44,
      label + ': collapsed menu group has an unusable touch target');
  }
  assert(await nav.locator('.account-nav-primary a').count() >= 4,
    label + ': primary account links were removed');
  await toggle.focus();
  await page.keyboard.press('Space');
  assert(await nav.locator('.dashboard-nav').isHidden(), label + ': menu failed to close');
}

// UI-10A: the demo /books/1 card has no chapters. Verify all three
// appearances against the actual PG-published, two-chapter public book.
// This test does not simulate paid chapters: their MinIO-backed journey is a
// separate UI-10B acceptance. Never claim paid coverage from this free fixture.
async function inspectRealBookAppearances(page, viewport, bookId, secondChapterHref) {
  const where = viewport + '/real-book-' + bookId;
  const hero = page.locator('.book-detail-page .book-hero-card');
  assert(await hero.count() === 1, where + ': missing public book hero');
  assert(await page.locator('.chapter-toc__item').count() === 2,
    where + ': published PG book must expose both real free chapters');
  assert(await page.locator('.chapter-toc__item--paid').count() === 0,
    where + ': free fixture unexpectedly contains paid chapters');
  assert(await page.locator('.chapter-toc__item a[href="' + secondChapterHref + '"]').count() === 1,
    where + ': real second chapter reader link lost');
  const primary = page.locator('.book-hero-actions a[href^="/reader/"]').first();
  assert(await primary.count() === 1,
    where + ': real published book is missing its primary read action');
  // Contextual REC/editorial cards can legitimately rotate on each request.
  // Compare all stable book actions and chapter links, not rotating shelves.
  const stableBookLinks = page.locator('.book-detail-page a[href]');
  const readStableLinks = () => stableBookLinks.evaluateAll(nodes => nodes
    .filter(node => !node.closest('.book-detail-v14__right, .book-detail-v14__collection-list, .book-detail-random-shelf, .book-detail-top'))
    .map(node => node.getAttribute('href')));
  const expectedLinks = await readStableLinks();
  const bookResponse = await page.context().request.get(base + '/books/' + bookId);
  assert(bookResponse.status() === 200, where + ': book GET probe failed');
  await assertPinnedPublicCsp(bookResponse, [], where, true);
  const picker = page.locator('[data-tor-appearance]');
  await picker.locator('summary').waitFor({state:'visible'});
  assert(await picker.count() === 1, where + ': global picker duplicated');
  await page.locator('[data-support-open]').waitFor({state:'visible'});
  // UI-12: native details must reveal all three distinct public actions,
  // work from keyboard without a UI script, and return to closed state.
  const more = page.locator('.book-hero-more');
  assert(await more.count() === 1, where + ': missing compact secondary actions');
  const moreSummary = more.locator('summary');
  assert(await moreSummary.isVisible(), where + ': more control invisible');
  assert(!(await more.evaluate(el => el.open)), where + ': more menu opened by default');
  for (const href of [
    '/me/referrals?book=' + bookId,
    '/books/' + bookId + '/share',
    '/books/' + bookId + '/report',
  ]) {
    assert(await more.locator('a[href="' + href + '"]').count() === 1,
      where + ': secondary action route missing: ' + href);
  }
  await moreSummary.focus();
  await page.keyboard.press('Enter');
  assert(await more.evaluate(el => el.open), where + ': Enter did not expand details');
  assert(await more.locator('a[href="/books/' + bookId + '/report"]').isVisible(),
    where + ': expanded secondary actions are hidden');
  await page.keyboard.press('Enter');
  assert(!(await more.evaluate(el => el.open)), where + ': Enter did not close details');
  const setAppearance = async (setting, value) => {
    // Exercise the common preference UI and its persistence rather than
    // injecting a style cookie that conflicts with browser-local preferences.
    if (!await picker.evaluate(node => node.open)) await picker.locator('summary').click();
    await picker.locator('button[data-tor-setting="' + setting + '"][data-tor-value="' + value + '"]').click();
    assert(await page.locator('html').getAttribute('data-tor-' + setting) === value,
      where + ': common picker did not apply ' + setting + '=' + value);
    await page.keyboard.press('Escape');
    assert(!await picker.evaluate(node => node.open), where + ': picker did not close');
    const response = await page.reload({waitUntil: 'load'});
    assert(response && response.status() === 200,
      where + ': preference made protected book unavailable');
    const root = (await response.text()).match(/<html\b[^>]*>/i)?.[0] || '';
    const rendered = root.match(new RegExp('data-tor-' + setting + '="([^"]*)"'))?.[1];
    const fallback = setting === 'theme' ? 'system' : 'showcase';
    assert((rendered || fallback) === value,
      where + ': real SSR did not honor ' + setting + '=' + value);
    assert(await page.locator('html').getAttribute('data-tor-' + setting) === value,
      where + ': preference lost across reload');
    await picker.locator('summary').waitFor({state:'visible'});
    assert(await page.locator('.book-v14-theme').isHidden(),
      where + ': duplicate theme menu appeared');
    await page.locator('[data-support-open]').waitFor({state:'visible'});
    assert(await page.locator('[data-support-open]').count() === 1,
      where + ': support duplicated');
    assert(await page.locator('[data-support-panel]').isHidden(),
      where + ': unsolicited support panel');
  };
  const theme = page.locator('.book-v14-theme');
  assert(await theme.isHidden(), where + ': duplicate native theme control');
  assert(await page.locator('.book-v14-footer__grid > *').count() === 3,
    where + ': approved three-column footer missing');
  const checkNativeHeader = async (target, role) => {
    assert(await target.locator('.site-header-search').count() === 0 &&
      await target.locator('.book-v14-header-search').count() === 1,
      where + '/' + role + ': book header must have exactly one native search');
    const auth = target.locator('.site-header__auth');
    assert(await auth.evaluate(node => getComputedStyle(node).display) === 'flex',
      where + '/' + role + ': shared search grid leaked into the book account shell');
    const bounds = await auth.evaluate(node => {
      const rect = node.getBoundingClientRect();
      const controls = Array.from(node.children).filter(el => el.getBoundingClientRect().width > 0);
      return {right: Math.max(rect.right, ...controls.map(el => el.getBoundingClientRect().right)),
        viewport: document.documentElement.clientWidth};
    });
    assert(bounds.right <= bounds.viewport + 1, where + '/' + role + ': book header overflows');
  };
  await checkNativeHeader(page, 'owner');
  const ownerSearch = await page.locator('.book-v14-header-search').boundingBox();
  assert(ownerSearch && ownerSearch.width > 0, where + ': header search missing');
  const guest = await page.context().browser().newPage({ viewport: page.viewportSize() });
  try {
    await guest.goto(base + '/books/' + bookId);
    await checkNativeHeader(guest, 'guest');
    const guestSearch = await guest.locator('.book-v14-header-search').boundingBox();
    assert(guestSearch && Math.abs(guestSearch.x - ownerSearch.x) <= 1 &&
      Math.abs(guestSearch.width - ownerSearch.width) <= 1,
      where + ': role switch moved the header search');
    assert(await guest.locator('.owner-toc-row').count() === 0,
      where + ': guest received owner controls');
    await require('./site_theme_navigation.cjs').chooseSiteTheme(
      guest, base, 'dark', '/books/' + bookId);
    assert(await guest.locator('.book-v14-theme').isHidden(),
      where + ': duplicate guest theme control');
    await guest.reload({waitUntil:'load'});
    assert(await guest.locator('html').getAttribute('data-tor-theme') === 'dark',
      where + ': global dark theme did not persist');
  } finally {
    await guest.close();
  }
  const compositions = [];
  for (const style of ['showcase', 'library', 'minimal']) {
    await setAppearance('style', style);
    for (const theme of ['light', 'dark']) {
      await setAppearance('theme', theme);
      await page.evaluate(() => window.scrollTo({top: 0, behavior: 'instant'}));
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(resolve)));
      const view = await page.evaluate(() => ({
        width: document.documentElement.clientWidth,
        root: document.documentElement.scrollWidth,
        body: document.body.scrollWidth,
        height: innerHeight,
      }));
      assert(view.root <= view.width + 1 && view.body <= view.width + 1,
        where + '/' + style + '/' + theme + ': horizontal overflow ' + JSON.stringify(view));
      await require('./enot_typography_roles.cjs').assertHeadingRole(
        page.locator('.book-hero-card__title'),['book','compact'],where+'/'+style+'/'+theme);
      const titleBox = await page.locator('.book-hero-card__title').boundingBox();
      const primaryBox = await primary.boundingBox();
      assert(titleBox && titleBox.y >= 0 && titleBox.y < view.height,
        where + '/' + style + '/' + theme + ': real book title is below first screen');
      assert(primaryBox && primaryBox.y >= 0 && primaryBox.y + primaryBox.height <= view.height,
        where + '/' + style + '/' + theme + ': real read action is below first screen');
      assert(await primary.getAttribute('href') !== null,
        where + '/' + style + '/' + theme + ': primary action lost its href');
      assert(JSON.stringify(await readStableLinks()) ===
        JSON.stringify(expectedLinks),
        where + '/' + style + '/' + theme + ': style or theme changed real book links');
      const signature = await hero.evaluate(node => {
        const css = getComputedStyle(node);
        return css.gridTemplateAreas + '|' + css.gridTemplateColumns + '|' + css.borderTopWidth;
      });
      if (theme === 'light') compositions.push(signature);
      await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'ui10a-' + viewport + '-' + style + '-' + theme + '.png');
      if (manualVisualReviewEnabled()) await page.screenshot({
        path: path.join(out, 'ui10a-' + viewport + '-' + style + '-' + theme + '.png'),
        fullPage: true,
      });
    }
  }
  assert(new Set(compositions).size === 1,
    where + ': v14 book layout must remain canonical across site styles');
  await setAppearance('theme', 'system');
  await setAppearance('style', 'showcase');
  await page.reload({waitUntil: 'networkidle'});
  assert(await page.locator('.chapter-toc__item').count() === 2,
    where + ': reload after changing appearance lost published TOC');
  assert(await page.locator('.book-hero-actions a[href^="/reader/"]').count() === 1,
    where + ': reload after changing appearance lost read action');
}

async function inspectAuthorEditor(page, viewport, width, height, kind) {
  const form = page.locator('.author-editor__form');
  assert(await form.count() === 1, 'shared author form missing');
  assert(await page.locator('.account-sidebar').count() === 1, 'author form lost account navigation');
  const creation = kind === 'book';
  if (creation) {
    assert(await page.locator('.author-new-book-page .ui-page-header__text').count() === 1,
      'draft creation guidance must remain visible after compacting the header');
    assert(await page.locator('.author-new-book-page .ui-page-header__kicker').count() === 0,
      'decorative new-book kicker must not return');
  }
  const active = '.dashboard-nav a[href="/me/books"][aria-current="location"]';
  assert(await page.locator(active).count() === 1, 'author form selected the wrong navigation item');
  assert(await page.locator('.dashboard-nav a[aria-current="page"]').count() === 0,
    'author form has an incorrect current-page marker');
  assert(await page.locator('.account-sidebar a[href="/me/books/new"]').count() === 0,
    'creation must not be duplicated in section navigation');
  const values = await form.evaluate(node => JSON.stringify([...new FormData(node)]));
  for (const size of viewport === 'desktop' ? [1440, 1024, 768, 390] : [390, 320]) {
    await page.setViewportSize({ width: size, height: 844 });
    for (const colorScheme of ['light', 'dark']) {
      await page.emulateMedia({ colorScheme });
      await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      if (size === 1440) {
        const sidebar = await page.locator('.account-sidebar').boundingBox();
        assert(sidebar.y >= 0 && sidebar.y <= 180, 'sticky navigation did not settle before capture');
      }
      if (size === 390) await inspectCompactAuthorNav(page, 'author form');
      const title = form.locator('input[name="title"]');
      assert((await title.boundingBox()).height >= 44, 'author title control is too small');
      if (creation) {
        const accents = {
          'rgb(128, 148, 187)': ['names', 'description', 'catalog', 'source'],
          'rgb(193, 160, 107)': ['price'],
          'rgb(151, 132, 188)': ['project'],
          'rgb(127, 169, 155)': ['opening', 'schedule', 'guest-reading'],
        };
        for (const [color, panels] of Object.entries(accents)) {
          for (const panel of panels) {
            const border = await form.locator('#book-' + panel + '-panel').evaluate(node => {
              const style = getComputedStyle(node);
              return [style.borderLeftColor, style.borderLeftWidth, style.borderTopWidth];
            });
            assert(border[0] === color && border[1] === '3px' && border[2] === '1px',
              'unexpected new-book panel accent: ' + panel + '/' + colorScheme);
          }
        }
      }
      if (!creation && await page.locator('.author-chapter-editor').count()) {
        const number = await form.locator('input[name="number"]').boundingBox();
        const titleBox = await title.boundingBox();
        const body = form.locator('textarea[name="body"]');
        const bodyBox = await body.boundingBox();
        assert(number && titleBox && Math.abs(number.y - titleBox.y) < 2,
          'chapter number and title must share one row');
        assert(bodyBox && bodyBox.y < 844, 'chapter text must start on first screen');
        assert(await form.locator('legend').count() === 0, 'redundant chapter panel headings returned');
        assert(await body.getAttribute('maxlength') === '50000',
          'native chapter character limit missing');
        assert((await form.locator('.author-editor__body-hint').innerText()).includes('50 000'),
          'chapter character limit hint missing');
        const nav = page.locator('.author-editor-nav').first();
        if (await nav.count()) {
          const navBox = await nav.boundingBox();
          const mainBox = await page.locator('.account-main').boundingBox();
          assert(navBox && mainBox && Math.abs(navBox.width - mainBox.width) < 2,
            'chapter navigation must span editor width');
        }
      }
      if (creation && size === 390) {
        const box = await title.boundingBox();
        assert(box.y >= 0 && box.y + box.height <= 844, 'book title is outside the first mobile screen');
      }
      await inspect(page, viewport + '-' + size + '-' + colorScheme, 'author-form-' + kind);
    }
  }
  assert(await form.evaluate(node => JSON.stringify([...new FormData(node)])) === values,
    'viewport/theme change lost author input');
  await page.setViewportSize({ width, height });
  await page.emulateMedia({ colorScheme: 'light' });
  await form.getByRole('button', { name: /Создать книгу|Сохранить/ }).focus();
  assert(await form.getByRole('button', { name: /Создать книгу|Сохранить/ })
    .evaluate(button => document.activeElement === button), 'save action cannot receive keyboard focus');
  await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
}

async function inspectBookIndex(page, viewport, width, height, count) {
  assert(await page.locator('.account-sidebar').count() === 1, 'author navigation missing');
  assert(await page.locator('.author-books-page').count() === 1, 'compact author list shell missing');
  assert(await page.locator('.account-sidebar a[href="/me/books/new"]').count() === 0,
    'creation must not be duplicated in section navigation');
  const createAction = page.locator('.account-main a[href="/me/books/new"]');
  assert(await createAction.count() === 1 && await createAction.isVisible(),
    'one visible creation action must remain in the owner list');
  assert(await page.locator('.author-books-page .ui-page-header__kicker').count() === 0,
    'decorative author list kicker must not return');
  const active = page.locator('.dashboard-nav a[aria-current="page"]');
  assert(await active.count() === 1 && await active.getAttribute('href') === '/me/books',
    'author list must have exactly one current navigation item');
  assert(await page.locator('.author-workspace__book').count() === count,
    'owner list leaked another account or lost an owned book');
  assert(await page.locator('.author-workspace__book .author-book-link').count() === count,
    'each owned book title must be its management link');
  assert(await page.getByRole('link', {name:'Управлять книгой', exact:true}).count() === 0,
    'duplicate management buttons must not return');
  for (const row of await page.locator('.author-workspace__book').all()) {
    const href = await row.locator('.author-book-link').getAttribute('href');
    assert(/^\/books\/[1-9]\d*$/.test(href), 'owner title must use the canonical URL');
    const pending = row.locator('.author-book-state');
    assert(await pending.count() === 1 && await pending.innerText() === 'На модерации'
      && await pending.getAttribute('href') === href + '#book-state',
      'each pending fixture must link to its own review status');
    assert(!(await row.innerText()).includes('Черновик'), 'technical draft state leaked into owner list');
    for (const label of ['+ Глава', 'Импорт', 'Свойства', 'Статистика']) {
      assert(await row.getByRole('link', {name:label, exact:true}).isVisible(),
        'missing direct owner action: ' + label);
    }
  }
  assert(await page.locator('.owner-book-filters [name=q]').isVisible(), 'owner search missing');
  const widths = viewport === 'desktop' ? [1440, 1024, 768, 390] : [390, 320];
  for (const size of widths) {
    await page.setViewportSize({ width: size, height: 844 });
    for (const colorScheme of ['light', 'dark']) {
      await page.emulateMedia({ colorScheme });
      if (size === 390) {
        await inspectCompactAuthorNav(page, 'author book index');
        const titleBox = await page.locator('.account-main .ui-page-header__title').boundingBox();
        assert(titleBox && titleBox.y < 285,
          'author book index still starts below redundant mobile navigation');
        const create = await page.locator('.account-main > header .ui-button').boundingBox();
        assert(create.y + create.height <= 844, 'create-book action is below the first screen');
        if (count > 0) {
          const firstBook = await page.locator('.author-workspace__book').first().boundingBox();
          assert(firstBook && firstBook.y < 844,
            'first owned book must start within the first mobile screen');
        }
      }
      // AUTHOR-V2: bound title geometry without truncating the accessible name.
      const titles = await page.locator('.author-workspace__book-summary .author-book-link')
        .evaluateAll(nodes => nodes.map(node => {
          const css = getComputedStyle(node);
          const bounds = node.getBoundingClientRect();
          const title = { clamp: css.webkitLineClamp, height: bounds.height,
            lineHeight: parseFloat(css.lineHeight), overflow: css.overflow,
            clipped: node.scrollHeight > node.clientHeight + 1 };
          // Character count is not a geometry measurement. A title may fit on
          // a wide desktop, so measure its natural height at the same width.
          const probe = node.cloneNode(true);
          Object.assign(probe.style, {
            position: 'absolute', visibility: 'hidden', pointerEvents: 'none',
            display: 'block', width: bounds.width + 'px', height: 'auto',
            maxHeight: 'none', overflow: 'visible', webkitLineClamp: 'unset',
          });
          node.parentElement.append(probe);
          try {
            title.naturalHeight = probe.getBoundingClientRect().height;
          } finally {
            probe.remove();
          }
          return title;
        }));
      assert(titles.length === count, 'owned book title links missing');
      for (const title of titles) {
        assert(title.clamp === '2' && title.overflow === 'hidden' &&
          title.height <= title.lineHeight * 2 + 1,
          'author title exceeds two lines');
        const needsClamp = title.naturalHeight > title.lineHeight * 2 + 1;
        if (needsClamp) assert(title.clipped, 'overflowing book title not visually bounded');
        else assert(Math.abs(title.naturalHeight - title.height) <= 1,
          'book title was truncated despite fitting');
      }
      if (count > 1 && size <= 390) {
        assert(titles.some(title => title.naturalHeight > title.lineHeight * 2 + 1 && title.clipped),
          'long-title fixture must exercise actual overflow on mobile');
      }
      await require('./owner_book_card_contract.cjs').assertOwnerBookCards(page, size);
      await inspect(page, viewport + '-' + size + '-' + colorScheme, 'book-index-' + count);
    }
  }
  await page.setViewportSize({ width, height });
  await page.emulateMedia({ colorScheme: 'light' });
  const toggle = page.locator('#account-workspace-nav-toggle');
  if (width <= 800) { await toggle.focus(); await page.keyboard.press('Space'); }
  const authorMenu = page.locator('.account-nav-group').filter({
    has: page.locator('a[href="/me/books"][aria-current="page"]'),
  });
  assert(await authorMenu.count() === 1, 'current author page must belong to one menu group');
  assert(await authorMenu.evaluate(node => node.open) && await active.isVisible(),
    'current author group must open automatically when the workspace menu is visible');
  await authorMenu.locator('summary').focus();
  await page.keyboard.press('Enter');
  assert(!await authorMenu.evaluate(node => node.open) && !await active.isVisible(),
    'keyboard must collapse the current author group');
  await page.keyboard.press('Enter');
  assert(await authorMenu.evaluate(node => node.open) && await active.isVisible(),
    'keyboard must reveal the current author page again');
  if (width <= 800) {
    await toggle.focus();
    await page.keyboard.press('Space');
    assert(await page.locator('.account-sidebar .dashboard-nav').isHidden(),
      'keyboard must close the compact workspace menu');
  }
  if (count) {
    const more = page.locator('.author-workspace__more').first();
    assert(!await more.getByRole('link', { name: 'Удаление книги' }).isVisible(),
      'deletion should be separate from the primary book action');
    await more.locator('summary').focus();
    await page.keyboard.press('Enter');
    assert(await more.getByRole('link', { name: 'Удаление книги' }).isVisible(),
      'keyboard must reach the existing deletion request');
    await page.keyboard.press('Enter');
  }
  await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
}

async function inspectBookWorkspace(page, viewport, width, height, state, count) {
  const canonical = page.url();
  assert(/^\/books\/\d+$/.test(new URL(canonical).pathname), 'not the canonical Book V14 URL');
  assert(await page.locator('.book-detail-v14').count() === 1, 'one canonical book page required');
  assert(await page.locator('.account-sidebar, .author-book-workspace').count() === 0,
    'duplicate author workspace must not return');
  assert(await page.locator('#book-state').count() === (['empty','draft'].includes(state) ? 1 : 0),
    'book state notice does not match availability');
  assert(await page.locator('#chapters .owner-toc-row').count() === count, 'chapter list size changed');
  const settings = page.locator('.book-owner-actions').getByRole('link', {name:'Свойства книги',exact:true});
  assert(await settings.count() === 1 && await settings.isVisible(), 'owner settings missing');
  for (const size of viewport === 'desktop' ? [1440,1024,768,390] : [390,320]) {
    await page.setViewportSize({width:size,height:844});
    for (const colorScheme of ['light','dark']) {
      await page.emulateMedia({colorScheme});
      assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth+1),
        'canonical book has horizontal overflow at '+size+'/'+colorScheme);
      const add = page.getByRole('link',{name:'Добавить главу',exact:true});
      assert(await add.isVisible(), 'author add action unavailable');
      const box = await add.boundingBox();
      assert(box && box.width >= 32 && box.height >= 32, 'add action is too small');
      await inspect(page, viewport+'-'+size+'-'+colorScheme, 'book-workspace-'+state);
    }
  }
  await page.setViewportSize({width,height});
  await page.emulateMedia({colorScheme:'light'});
  const target = new URL(await settings.getAttribute('href'), canonical).href;
  await settings.focus();
  await Promise.all([page.waitForURL(target), page.keyboard.press('Enter')]);
  assert(await page.locator('#bp-main').isVisible(), 'keyboard cannot open the book properties');
  await page.goto(canonical);
  await page.evaluate(()=>window.scrollTo({ top: 0, behavior: 'instant' }));
}

(async () => {
  const browser = await chromium.launch({ headless: true });
  try {
    // Each viewport registers different authors/readers, owns different Books,
    // and writes viewport-qualified screenshots. Run both contexts in one
    // Chromium while preserving the complete acceptance sequence per actor.
    // allSettled avoids closing the shared browser while a peer is still active.
    const viewportRuns = await Promise.allSettled(
      [['desktop', 1440, 900], ['mobile', 390, 844]].map(async ([viewport, width, height]) => {
      const viewportStarted = performance.now();
      let phaseStarted = viewportStarted;
      const context = await browser.newContext({ viewport: { width, height } });
      const page = await context.newPage();
      await registerFixture(page, base, 'author.chapter.' + viewport + '@example.test', randomBytes(24).toString('hex'));
      await setFixtureDisplayName(page, 'Автор ' + viewport);
      require('./book_creation_permission_ci.cjs').grantBookCreationForIsolatedCi('author.chapter.' + viewport + '@example.test');
      await page.goto(base + '/me/settings');
      const authorPriceForm = page.locator('form[action="/me/settings/chapter-price"]');
      await authorPriceForm.locator('[name="price_pc"]').fill('1,25');
      await authorPriceForm.getByRole('button', { name: 'Сохранить цену автора' }).click();
      await page.waitForURL(base + '/me/settings');
      assert(await authorPriceForm.locator('[name="price_pc"]').inputValue() === '1,25',
        viewport + ': account default price was not persisted');
      await openingSettings.account(page, base);
      await inspect(page, viewport, 'author-paid-opening-settings');
      await page.goto(base + '/me/teams');
      const teamForm = page.locator('form[action="/me/teams"]');
      await teamForm.locator('[name="name"]').fill('Команда ' + viewport);
      await teamForm.locator('button[type="submit"]').click();
      await page.waitForURL(/\/me\/teams\/\d+$/);
      const teamId = page.url().split('/').pop();
      await page.goto(base + '/me');

      const navigation = await require('./workspace_navigation.cjs').openAccountNavigation(page);
      const authorGroup = navigation.locator('details').filter({ has: page.locator('a[href="/me/books"]') });
      assert(await authorGroup.count() === 1, viewport + ': author navigation group missing');
      if (!(await authorGroup.evaluate(node => node.open))) await authorGroup.locator('summary').click();
      await authorGroup.getByRole('link', { name: 'Мои книги', exact: true }).click();
      await page.waitForURL('**/me/books');
      await inspectBookIndex(page, viewport, width, height, 0);
      phaseStarted = reportPhase('registration_and_navigation', viewport, phaseStarted);
      await page.locator('.account-main').getByRole('link', { name: 'Создать книгу' }).click();
      await page.waitForURL('**/me/books/new');
      const createTab = key => page.locator('[data-new-book-tab="' + key + '"]').click();
      assert(await page.locator('[data-new-book-tab]').count() === 6, 'six registration tabs missing');
      assert(await page.locator('#new-book-pane-main').isVisible(), 'main tab must be initially visible');
      await createTab('access');
      assert(await page.locator('#book-price-panel').innerText().then(text => text.includes('1,25 PC')),
        viewport + ': inherited account price absent from unified form');
      await page.locator('#book-chapter-price-override').fill('1,75');
      const emptyTitle = page.getByLabel('Название книги');
      await page.getByRole('button', { name: 'Создать книгу', exact: true }).click();
      assert(page.url() === base + '/me/books/new', 'invalid book form navigated away');
      assert(await emptyTitle.evaluate(input => input.validity.valueMissing
        && document.activeElement === input), 'native required-title validation was lost');
      const importedMetadata = await require('./book_metadata_import_visual.cjs').verify(page, base, viewport);
      await page.getByLabel('Название книги').fill('Новая книга ' + viewport);
      await page.getByLabel('Язык', { exact: true }).fill('ru');
      const createForm = page.locator('form[action="/me/books"]');
      assert(await createForm.locator('details').count() === 0,
        viewport + ': metadata must not be hidden behind a disclosure');
      const orderedFields = ['title', 'alt_title_1', 'original_title', 'description',
        'genres', 'tags', 'fandoms', 'source_url', 'project_status',
        'project_vk_url', 'project_telegram_url', 'project_comment'];
      assert(await createForm.evaluate((form, names) => {
        const controls = [...form.elements];
        let last = -1;
        return names.every(name => {
          const index = controls.findIndex(control => control.name === name);
          if (index <= last) return false;
          last = index;
          return true;
        });
      }, orderedFields), viewport + ': metadata order is incorrect');
      await page.getByLabel('Название на английском').fill('English title ' + viewport);
      await page.getByLabel('Оригинальное название').fill('原作 ' + viewport);
      await createTab('origin');
      const source = page.getByLabel('Ссылка на первоисточник');
      await source.fill('not-a-url');
      await createTab('main');
      assert(!await source.isVisible(), 'inactive source pane must be hidden');
      await page.getByRole('button', { name: 'Создать книгу', exact: true }).click();
      assert(page.url() === base + '/me/books/new',
        viewport + ': invalid optional URL bypassed native validation');
      assert(await source.evaluate(node => node.validity.typeMismatch && document.activeElement === node),
        viewport + ': invalid optional URL must receive focus');
      await source.fill('');
      const initialDescription = importedMetadata?.description || 'Первичная аннотация ' + viewport;
      if (!importedMetadata) {
        await createTab('main');
        await page.getByLabel('Описание', { exact: true }).fill(initialDescription);
        await createTab('origin');
        await page.getByLabel('Жанры через запятую (до 16)').fill('Фэнтези, Приключения');
        await page.getByLabel('Теги через запятую (до 16)').fill('Магия');
        await page.getByLabel('Фэндомы через запятую (до 16)').fill('Наруто');
      }
      await createTab('team');
      await createForm.locator('[name="team_id"]').selectOption(teamId);
      await createTab('release');
      await createForm.locator('[name="project_status"]').selectOption('ongoing');
      await page.getByLabel('Ссылка на проект ВК').fill('https://vk.com/club123');
      await page.getByLabel('Ссылка на проект в Telegram').fill('https://t.me/project');
      const projectComment = 'Комментарий ' + viewport + ' </textarea><script>window.projectInjected=true</script>';
      await page.getByLabel('Комментарий к состоянию проекта').fill(projectComment);
      const publicCatalog = await context.request.get(base + '/api/v1/books?limit=1');
      assert(publicCatalog.ok(), viewport + ': public catalog fixture unavailable');
      const [relatedTarget] = await publicCatalog.json();
      assert(relatedTarget && relatedTarget.title.length >= 3, 'missing public related target');
      const relatedId = String(relatedTarget.id);
      await createTab('promo');
      await page.locator('#related-title-search').fill(relatedTarget.title);
      await page.locator('#related-language-search').fill(relatedTarget.target_language);
      await page.locator('#related-search-button').click();
      const selectedRow = page.locator('#related-search-results li').filter({
        has: page.locator('a[href="/books/' + relatedId + '"]'),
      });
      await selectedRow.getByRole('button', { name: 'Добавить', exact: true }).click();
      assert(await page.locator('#related-book-ids').inputValue() === relatedId,
        viewport + ': related search did not populate explicit selection');
      await selectedRow.getByRole('button', { name: 'Убрать', exact: true }).click();
      assert(await page.locator('#related-book-ids').inputValue() === '',
        viewport + ': related selection could not be removed');
      await selectedRow.getByRole('button', { name: 'Добавить', exact: true }).click();
      await createTab('release');
      await createForm.locator('[name="schedule_count"]').fill('5');
      await createForm.locator('[name="schedule_days"]').fill('1');
      await createForm.locator('[name="schedule_time"]').fill('06:00');
      await openingSettings.creation(page);
      const creationSnapshot = await createForm.evaluate(form => JSON.stringify([...new FormData(form)]));
      for (const key of ['main', 'origin', 'access', 'release', 'team', 'promo']) {
        await createTab(key);
        assert(await page.locator('#new-book-pane-' + key).isVisible(), 'tab did not reveal its pane: ' + key);
        assert(await page.locator('.new-book-pane:visible').count() === 1, 'multiple creation panes visible');
        assert(await page.locator('[data-new-book-tab="' + key + '"]').getAttribute('aria-selected') === 'true');
      }
      await page.locator('[data-new-book-tab="promo"]').press('Home');
      assert(await page.locator('#new-book-pane-main').isVisible(), 'keyboard tab navigation lost');
      assert(await createForm.evaluate(form => JSON.stringify([...new FormData(form)])) === creationSnapshot,
        'switching creation tabs lost form data');
      await require('./new_book_tab_geometry.cjs').assertCreationTabGeometry(page, viewport);
      await inspectAuthorEditor(page, viewport, width, height, 'book');
      await page.getByRole('button', { name: 'Создать книгу' }).click();
      await page.waitForURL(url => /^\/books\/\d+$/.test(url.pathname));

      const bookId = page.url().split('/').pop();
      const bookSettings = base + '/me/books/' + bookId + '/settings';
      await page.goto(bookSettings);
      const bookPanels = page.locator('.bp-sections');
      assert(await page.locator('.bp-index').count() === 0, 'secondary property navigation returned');
      const propertyTabs = page.locator('.bp-tabs');
      assert(await propertyTabs.count() === 1 && await propertyTabs.locator('a').count() === 6,
        'properties must have one horizontal navigation bar including Promo');
      const horizontal = await propertyTabs.evaluate(nav => {
        const style = getComputedStyle(nav);
        const tops = [...nav.querySelectorAll('a')].map(a => a.getBoundingClientRect().top);
        return style.display === 'flex' && style.flexDirection === 'row' &&
          Math.max(...tops) - Math.min(...tops) <= 1;
      });
      assert(horizontal, 'property tabs must remain horizontal');
      assert(await bookPanels.locator(':scope > section:visible').count() === 1 &&
        await bookPanels.locator('#bp-main').isVisible() && await bookPanels.locator('#bp-cover').isVisible(),
        'main and cover must share the default tab');
      const checkBookTitle = async label => {
        const heading = page.locator('.book-settings-header h1');
        const link = heading.locator('a.bp-book-title');
        assert(await heading.count() === 1 && await link.isVisible(), label + ': linked book heading missing');
        assert(await link.innerText() === 'Новая книга ' + viewport &&
          await link.getAttribute('href') === '/books/' + bookId,
          label + ': wrong book title or canonical book destination');
        const centered = await heading.evaluate(node => {
          const content = node.closest('.account-main').getBoundingClientRect();
          const title = node.getBoundingClientRect();
          return getComputedStyle(node).textAlign === 'center' &&
            Math.abs(title.x + title.width / 2 - content.x - content.width / 2) <= 1;
        });
        assert(centered, label + ': book title is not centered in its workspace');
        assert(await page.locator('.book-settings-header .ui-page-header__actions').count() === 0,
          label + ': redundant return button');
      };
      await checkBookTitle('properties');
      const tabGeometry = () => page.evaluate(() => {
        const rect = selector => {
          const box = document.querySelector(selector).getBoundingClientRect();
          return [box.x, box.y, box.width, box.height];
        };
        return {
          header: rect('.book-settings-header'),
          tabs: rect('.bp-tabs'),
          scroll: window.scrollY,
          width: document.documentElement.clientWidth
        };
      });
      const stableGeometry = async (before, label) => {
        await page.evaluate(() => new Promise(resolve =>
          requestAnimationFrame(() => requestAnimationFrame(resolve))));
        const after = await tabGeometry();
        for (const key of ['header', 'tabs']) {
          assert(before[key].every((value, i) => Math.abs(value - after[key][i]) <= 1),
            label + ': ' + key + ' moved: ' + JSON.stringify({before, after}));
        }
        assert(Math.abs(before.scroll - after.scroll) <= 1 && before.width === after.width,
          label + ': tab switch changed scroll position or page width');
      };
      await page.evaluate(() => window.scrollTo({top: 0, behavior: 'instant'}));
      const fixedGeometry = await tabGeometry();
      const savedDescription = await bookPanels.locator('#book-description').inputValue();
      await bookPanels.locator('#book-description').fill('Несохранённое описание');
      // Keep the viewport at the tabs after the form was edited.
      await page.evaluate(() => window.scrollTo({top: 0, behavior: 'instant'}));
      for (const pane of ['origin', 'access', 'release', 'team', 'main']) {
        await propertyTabs.locator('[data-bp-tab="' + pane + '"]').click();
        await page.waitForURL(bookSettings + '?tab=' + pane);
        const count = 1;
        assert(await bookPanels.locator(':scope > section:visible').count() === count &&
          await bookPanels.locator('#bp-' + pane).isVisible(), 'wrong visible property pane: ' + pane);
        if (pane === 'release') {
          const release = bookPanels.locator('#bp-release');
          const cadence = release.locator('[data-bp-schedule]');
          const toggle = cadence.locator('input[name=enabled]');
          assert(await release.locator('[data-queue-count]').textContent() === '0' &&
            await release.locator('.bp-queue-forecast').count() === 0, 'empty queue has a forecast');
          assert(!await toggle.isChecked() && !await cadence.locator('#schedule-times').isVisible(),
            'disabled cadence must hide its settings');
          await toggle.check({force: true});
          assert(await cadence.locator('#schedule-times').isVisible(), 'cadence controls did not open');
          await cadence.locator('button[type=reset]').click();
          assert(!await toggle.isChecked() && !await cadence.locator('#schedule-times').isVisible(),
            'reset did not restore disabled cadence');
          await page.evaluate(() => window.scrollTo({top: 0, behavior: 'instant'}));
        }
        if (width >= 1024) await stableGeometry(fixedGeometry, 'tab ' + pane);
      }
      assert(await bookPanels.locator('#book-description').inputValue() === 'Несохранённое описание',
        'switching local tabs discarded an unsaved description');
      await bookPanels.locator('#book-description').fill(savedDescription);
      await page.goBack();
      assert(await bookPanels.locator('#bp-team').isVisible(), 'back did not restore property tab');
      await page.goForward();
      assert(await bookPanels.locator('#bp-main').isVisible(), 'forward did not restore property tab');
      // Cross-route Promo uses the same header and a fragment-free native URL.
      await page.evaluate(() => window.scrollTo({top: 0, behavior: 'instant'}));
      const beforePromo = await tabGeometry();
      await propertyTabs.locator('[data-bp-tab="promo"]').click();
      await page.waitForURL(bookSettings + '/related');
      await checkBookTitle('Promo');
      if (width >= 1024) await stableGeometry(beforePromo, 'open Promo');
      await propertyTabs.locator('[data-bp-tab="access"]').click();
      await page.waitForURL(bookSettings + '?tab=access');
      assert(await bookPanels.locator('#bp-access').isVisible(), 'Promo return selected wrong pane');
      if (width >= 1024) await stableGeometry(beforePromo, 'return from Promo');
      await propertyTabs.locator('[data-bp-tab="main"]').click();
      await page.waitForURL(bookSettings + '?tab=main');
      console.log('TOR_PROPERTIES_STABLE_TABS_OK ' + viewport);
      const sectionOrder = await bookPanels.locator(':scope > section').evaluateAll(nodes =>
        nodes.map(node => node.id).join(','));
      assert(sectionOrder === 'bp-main,bp-origin,bp-access,bp-release,bp-team',
        'property sections are out of order');
      assert(await bookPanels.locator('#bp-origin #source-original').count() === 1,
        'source links must be editable below origin metadata');
      for (const section of ['main', 'cover', 'origin', 'access', 'release', 'team', 'status']) {
        assert(await bookPanels.locator('#bp-' + section).count() === 1,
          'missing property section ' + section);
      }
      for (const route of ['/settings/titles', '/settings/origin']) {
        const form = bookPanels.locator('form[action="/me/books/' + bookId + route + '"]');
        assert(await form.count() === 1 && await form.locator('[name=csrf_token]').count() === 1,
          'missing protected form ' + route);
      }
      await require('./book_taxonomy_input_contract.cjs').verify(page, base, bookId);
      const sourceForm = bookPanels.locator('#bp-origin form');
      assert(await sourceForm.count() === 1 &&
        await sourceForm.locator('button[type=submit]').count() === 1 &&
        await sourceForm.locator('[name=source_revision]').count() === 1,
        'sources must use one form with both revisions');
      assert(await sourceForm.locator('[data-property-save]').isDisabled(),
        'unchanged source settings must not be submitted');
      const mainForm = bookPanels.locator('#bp-main form[data-property-save-form]');
      assert(await mainForm.count() === 1 &&
        await mainForm.locator('button[type=submit]').count() === 1,
        'main settings must have one save action');
      assert(await mainForm.locator('[data-property-save]').isDisabled(),
        'unchanged main properties must not be submitted');
      await propertyTabs.locator('[data-bp-tab="origin"]').click();
      const savedGenres = await sourceForm.locator('[name="genres"]').inputValue();
      const genreEntry = sourceForm.locator('#s020-genres.bp-tag-entry');
      await genreEntry.fill('bp-v8-test');
      await genreEntry.press('Enter');
      assert((await sourceForm.locator('[name="genres"]').inputValue()).includes('bp-v8-test'),
        'topic chip did not update the actual submitted field');
      assert(await sourceForm.locator('[data-property-save]').isEnabled(), 'topic edit did not mark form dirty');
      await sourceForm.locator('button[type=reset]').click();
      assert(await sourceForm.locator('[name="genres"]').inputValue() === savedGenres,
        'native source reset lost saved genres');
      await page.waitForFunction(() => document.querySelector('#bp-origin [data-property-save]').disabled);
      await propertyTabs.locator('[data-bp-tab="main"]').click();
      const annotation = bookPanels.locator('#book-description');
      const originalAnnotation = await annotation.inputValue();
      if (importedMetadata) {
        assert(originalAnnotation === importedMetadata.description,
          viewport + ': imported synopsis did not survive real creation');
        const originForm = bookPanels.locator('form[action="/me/books/' + bookId + '/settings/origin"]');
        for (const name of ['genres', 'tags', 'fandoms']) {
          assert(await originForm.locator('[name="' + name + '"]').inputValue()
            === importedMetadata[name].toLowerCase(),
          viewport + ': imported ' + name + ' did not survive real PG creation');
        }
        console.log('TOR_META_IMPORT_FORM_PG_OK ' + viewport);
      }
      const count = page.locator('#book-description-count');
      const countText = text => String(text.length).replace(/\B(?=(\d{3})+(?!\d))/g, ' ') + ' / 4 000';
      const expectCount = async value => {
        await page.waitForFunction(expected => document.getElementById('book-description-count')
          .textContent === expected, countText(value));
      };
      await expectCount(originalAnnotation);
      assert(await count.isVisible(), 'description character counter missing');
      assert(await bookPanels.locator('h3').filter({ hasText: /^Аннотация книги$/ }).count() === 0,
        'duplicate description heading returned');
      await annotation.fill('Краткое описание');
      await expectCount('Краткое описание');
      const shortHeight = (await annotation.boundingBox()).height;
      assert(shortHeight >= 219, 'description editor is too short');
      const longer = ('Строка текста.\n').repeat(23);
      await annotation.fill(longer);
      await expectCount(longer);
      const grown = (await annotation.boundingBox()).height;
      assert(grown > shortHeight + 20, 'description editor did not grow with text');
      const full = ('Строка текста.\n').repeat(300).slice(0, 4000);
      await annotation.fill(full);
      await expectCount(full);
      const metrics = await annotation.evaluate(node => ({
        height: node.getBoundingClientRect().height, maximum: parseFloat(getComputedStyle(node).maxHeight),
        scroll: node.scrollHeight, client: node.clientHeight, overflow: getComputedStyle(node).overflowY,
        atLimit: document.getElementById('book-description-count').dataset.atLimit
      }));
      assert(metrics.height <= metrics.maximum + 1 && metrics.height <= 641 &&
        metrics.scroll > metrics.client && metrics.overflow === 'auto' && metrics.atLimit === 'true',
        'description editor must stop growing at the height cap and scroll internally');
      await annotation.fill('Проверка отмены');
      await expectCount('Проверка отмены');
      assert((await annotation.boundingBox()).height <= shortHeight + 1, 'editor did not shrink');
      await bookPanels.locator('form:has(#book-description) button[type=reset]').click();
      assert(await annotation.inputValue() === originalAnnotation, 'native reset lost description');
      await expectCount(originalAnnotation);
      await reviewPrivateMatrix(page, { surface: 'author', variant: 'book-properties', width, out,
        fullPage: true,
        check: async label => {
          assert(await page.locator('.bp-index').count() === 0, label + ': duplicate property navigation');
          assert(await annotation.inputValue() === originalAnnotation, label + ': annotation changed');
        }
      });
      // V8 acceptance must capture the real pane, not only the default Main.
      // Keep the registered main capture name and use distinct names for the other five.
      for (const pane of ['origin', 'access', 'release', 'team', 'promo']) {
        await propertyTabs.locator('[data-bp-tab="' + pane + '"]').click();
        await page.waitForURL(pane === 'promo' ? bookSettings + '/related' : bookSettings + '?tab=' + pane);
        await reviewPrivateMatrix(page, {
          surface: 'author', variant: 'book-properties-' + pane, width, out, fullPage: true,
          check: async label => {
            assert(await propertyTabs.locator('a').count() === 6 &&
              await page.locator('.bp-index').count() === 0, label + ': wrong navigation');
            assert(await bookPanels.locator(':scope > section:visible').count() === 1 &&
              await bookPanels.locator('#bp-' + pane).isVisible(), label + ': wrong visible pane');
            await checkBookTitle(label);
          }
        });
      }
      // Exercise the real combined POSTs; restore fixtures for later scenarios.
      const submitProperty = async (form, action) => {
        const [response] = await Promise.all([
          page.waitForResponse(r => r.url() === bookSettings + action && r.request().method() === 'POST'),
          page.waitForNavigation({waitUntil: 'load'}),
          form.locator('[data-property-save]').click()
        ]);
        assert(response.status() === 303, viewport + ': property POST failed: ' + action);
      };
      await page.goto(bookSettings);
      const alternates = mainForm.locator('[name=alt_title_1], [name=alt_title_2], [name=alt_title_3]');
      const values = fields => fields.evaluateAll(nodes => nodes.map(node => node.value));
      const restore = async (fields, saved) => {
        for (let i = 0; i < saved.length; i++) await fields.nth(i).fill(saved[i]);
      };
      const compact = items => {
        const result = [...new Set(items.map(item => item.trim()).filter(Boolean))];
        return result.concat(Array(items.length - result.length).fill(''));
      };
      const originalAlternates = await values(alternates);
      assert(originalAlternates.length === 3, viewport + ': missing alternative title fields');
      const changedAlternate = 'V8 alternative ' + viewport;
      const changedAnnotation = 'V8 description ' + viewport;
      // The title repository stores a compact ordered list, not three
      // independent nullable columns. Exercise a gap without assuming a slot.
      const editedAlternates = [...originalAlternates];
      editedAlternates[2] = changedAlternate;
      await alternates.nth(2).fill(changedAlternate);
      await annotation.fill(changedAnnotation);
      await submitProperty(mainForm, '/titles');
      await page.goto(bookSettings);
      assert(JSON.stringify(await values(alternates)) === JSON.stringify(compact(editedAlternates)) &&
        await annotation.inputValue() === changedAnnotation, viewport + ': Main changes did not survive reload');
      await restore(alternates, originalAlternates);
      await annotation.fill(originalAnnotation);
      await submitProperty(mainForm, '/titles');
      await page.goto(bookSettings);
      assert(JSON.stringify(await values(alternates)) === JSON.stringify(originalAlternates) &&
        await annotation.inputValue() === originalAnnotation, viewport + ': Main fixture restore failed');

      await page.goto(bookSettings + '?tab=origin');
      const originalAuthorField = sourceForm.locator('[name=author_name]');
      const primarySourceField = sourceForm.locator('[name=source_url]');
      const extraSources = sourceForm.locator('[name=extra_source_1], [name=extra_source_2]');
      const originalAuthor = await originalAuthorField.inputValue();
      const originalPrimarySource = await primarySourceField.inputValue();
      const originalExtraSources = await values(extraSources);
      assert(originalExtraSources.length === 2, viewport + ': missing optional source fields');
      const changedAuthor = 'V8 author ' + viewport;
      const changedSource = 'https://example.com/tor-v8/' + viewport;
      const editedSources = [...originalExtraSources];
      editedSources[1] = changedSource;
      // Optional sources are read ORDER BY source_url. Compare the full set,
      // including untouched entries, regardless of sorting or empty slots.
      const sourceSet = items => JSON.stringify(items.filter(Boolean).sort());
      await originalAuthorField.fill(changedAuthor);
      await extraSources.nth(1).fill(changedSource);
      await submitProperty(sourceForm, '/origin');
      await page.goto(bookSettings + '?tab=origin');
      assert(await originalAuthorField.inputValue() === changedAuthor &&
        await primarySourceField.inputValue() === originalPrimarySource &&
        sourceSet(await values(extraSources)) === sourceSet(editedSources),
        viewport + ': Sources changes did not survive reload');
      await originalAuthorField.fill(originalAuthor);
      await restore(extraSources, originalExtraSources);
      await submitProperty(sourceForm, '/origin');
      await page.goto(bookSettings + '?tab=origin');
      assert(await originalAuthorField.inputValue() === originalAuthor &&
        await primarySourceField.inputValue() === originalPrimarySource &&
        sourceSet(await values(extraSources)) === sourceSet(originalExtraSources),
        viewport + ': Sources fixture restore failed');
      console.log('TOR_PROPERTIES_V8_MAIN_ORIGIN_PG_OK ' + viewport);
      await page.goto(bookSettings);
      await openingSettings.book(page, bookSettings, bookId);
      await inspect(page, viewport, 'book-paid-opening-settings');
      await page.goto(bookSettings + '#bp-access');
      const bookPriceForm = page.locator('form[action="/me/books/' + bookId + '/settings/chapter-price"]');
      const levels = bookPriceForm.locator('input[type=radio][name=requested_level]');
      assert(await levels.count() === 3 && await levels.first().isChecked(), 'wrong initial age tier');
      await levels.nth(1).check();
      const confirmation = bookPriceForm.locator('[name=age_confirm]');
      assert(await confirmation.isVisible() && await confirmation.evaluate(el => el.required),
        'age change must require confirmation');
      await confirmation.check();
      await bookPriceForm.locator('button[type=reset]').click();
      await confirmation.waitFor({state: 'hidden'});
      assert(await levels.first().isChecked() && !await confirmation.isChecked() &&
        await bookPriceForm.locator('[data-access-save]').isDisabled(), 'age reset left pending changes');
      assert(await bookPriceForm.locator('[name="price_pc"]').inputValue() === '1,75',
        viewport + ': creation override missing');
      await bookPriceForm.locator('[name="price_pc"]').fill('');
      await bookPriceForm.locator('[data-access-save]').click();
      await page.waitForURL(bookSettings + '?tab=access');
      assert((await bookPriceForm.innerText()).includes('Действующее значение: 1,25 PC'),
        viewport + ': book did not return to account inheritance');
      await bookPriceForm.locator('[name="price_pc"]').fill('0');
      await bookPriceForm.locator('[data-access-save]').click();
      await page.waitForURL(bookSettings + '?tab=access');
      assert((await bookPriceForm.innerText()).includes('Действующее значение: 0 PC'),
        viewport + ': explicit opt-out was treated as inheritance');
      await propertyTabs.locator('[data-bp-tab="promo"]').click();
      await page.waitForURL(bookSettings + '/related');
      assert(await page.locator('.bp-tabs [data-bp-tab="promo"][aria-current="page"]').count() === 1 &&
        await page.locator('#bp-promo').isVisible(), 'Promo must use the shared property navigation');
      for (const heading of ['Связанные книги', 'Автоматические подборки', 'Предпросмотр рекомендаций']) {
        assert(await page.locator('#bp-promo').getByRole('heading', { name: heading, exact: true }).isVisible(),
          'missing Promo section: ' + heading);
      }
      const assertPromoPolicy = response => {
        assert(response.status() === 200, viewport + ': Promo response failed');
        const headers = response.headers();
        const csp = headers['content-security-policy'] || '';
        assert(headers['cache-control'] === 'no-store' &&
          csp.includes("script-src 'self';") && csp.includes("frame-ancestors 'none'") &&
          !/unsafe-inline|unsafe-eval|blob:/.test(csp), viewport + ': wrong Promo editor CSP');
      };
      assertPromoPolicy(await context.request.get(bookSettings + '/related'));
      const creator = page.locator('#bp-promo [data-creator-promo]');
      const creatorMode = creator.locator('select[name=mode]');
      const creatorSave = creator.locator('[data-property-save]');
      const creatorPool = creator.locator('.bp-creator-pool');
      assert((await creatorMode.locator('option').evaluateAll(nodes => nodes.map(n => n.value))).join(',') ===
        'popular,new,random,pool', viewport + ': creator modes missing');
      const originalMode = await creatorMode.inputValue();
      await creatorMode.selectOption('pool');
      assert(await creatorPool.isVisible(), viewport + ': pool not available');
      await creatorPool.locator('summary').click();
      const poolQuery = creatorPool.getByRole('searchbox');
      await poolQuery.waitFor({state: 'visible', timeout: 5000});
      assert(await creatorSave.isEnabled(), viewport + ': changing creator mode did not enable save');
      const poolCards = creatorPool.locator('[data-pool-cards] > div');
      const initialCount = await poolCards.count();
      const available = creatorPool.locator('[data-pool-row]:visible').first();
      if (await available.count()) {
        const target = await available.getAttribute('data-id');
        await poolQuery.fill('/books/' + target);
        await creatorPool.locator('[data-pool-row][data-id="' + target + '"] input').check();
        assert(await poolCards.count() === initialCount + 1, viewport + ': missing selected card');
        await poolQuery.fill('unmatched-' + target);
        assert(await poolCards.count() === initialCount + 1, viewport + ': filter lost selection');
        await poolCards.last().getByRole('button').click();
        assert(await poolCards.count() === initialCount, viewport + ': card removal failed');
      }
      await poolQuery.fill(String(relatedId));
      await creator.locator('button[type=reset]').click();
      await page.waitForFunction(() => document.querySelector('[data-creator-promo] [data-property-save]').disabled);
      assert(await creatorMode.inputValue() === originalMode, viewport + ': reset changed saved mode');
      for (const mode of [originalMode === 'random' ? 'new' : 'random', originalMode]) {
        const revision = creator.locator('input[name=revision]');
        const before = Number(await revision.inputValue());
        await creatorMode.selectOption(mode);
        await Promise.all([
          page.waitForResponse(r => r.url().endsWith('/settings/related') &&
            r.request().method() === 'POST' && r.status() === 303),
          creatorSave.click(),
        ]);
        await page.waitForFunction(expected =>
          Number(document.querySelector('[data-creator-promo] input[name=revision]')?.value) === expected, before + 1);
        assert(await creatorMode.inputValue() === mode, viewport + ': saved creator mode was lost');
      }
      assert(await page.locator('a[href="/books/' + relatedId + '"]').count() >= 1,
        viewport + ': related selection was not persisted with creation');
      const linked = () => page.locator('#bp-promo .bp-promo-list li').filter({
        has: page.locator('form[action$="/settings/related/remove"] input[name="target_id"][value="' + relatedId + '"]'),
      });
      assert(await linked().count() === 1, 'manual link missing');
      await linked().getByRole('button', { name: 'Удалить связь' }).click();
      await page.waitForURL(bookSettings + '/related');
      assert(await linked().count() === 0, 'manual removal not persisted');
      const scope = page.locator('#bp-promo input[name=scope]');
      assert(await scope.count() === 3 && await scope.first().isChecked(), 'missing promo scope');
      await page.locator('#related-name').fill(relatedId);
      const [searchResponse] = await Promise.all([
        page.waitForResponse(r => r.url() === bookSettings + '/related/search' &&
          r.request().method() === 'POST'),
        page.locator('form[action$="/settings/related/search"]').getByRole('button', {name:'Найти',exact:true}).click(),
      ]);
      assertPromoPolicy(searchResponse);
      await creatorMode.selectOption('pool');
      await creatorPool.locator('summary').click();
      await poolQuery.waitFor({state: 'visible', timeout: 5000});
      await creator.locator('button[type=reset]').click();
      assert(await linked().count() === 0, 'search must not create links');
      assert(await page.locator('#related-name').inputValue() === String(relatedId),
        'search lost the original query');
      const candidate = page.locator('#bp-promo form[action$="/settings/related/add"]').filter({
        has: page.locator('input[name="target_id"][value="' + relatedId + '"]'),
      });
      assert(await candidate.count() === 1, 'exact ID search must expose only an explicit add action');
      await candidate.getByRole('button', {name:'Добавить книгу',exact:true}).click();
      await page.waitForURL(bookSettings + '/related');
      assert(await linked().count() === 1, 'explicit ID selection not persisted');
      // Both navigation routes must lead to the same book, not a detached legacy editor.
      await page.locator('.bp-tabs [data-bp-tab="main"]').click();
      await page.waitForURL(bookSettings + '?tab=main');
      assert(await page.locator('#bp-main').isVisible(), viewport + ': Promo cannot return to Main');
      await page.locator('.bp-tabs [data-bp-tab="promo"]').click();
      await page.waitForURL(bookSettings + '/related');
      assert(await linked().count() === 1, 'returning to Promo lost the saved link');
      await page.locator('.book-settings-header a.bp-book-title').click();
      await page.waitForURL(base + '/books/' + bookId);
      const projectSettings = base + '/me/books/' + bookId + '/settings/project-status';
      // The publication tab is the canonical V8 editor; the legacy URL
      // is checked separately below for backwards compatibility.
      await page.goto(bookSettings + '?tab=release');
      const projectForm = bookPanels.locator('#bp-release .bp-project-form');
      assert(await projectForm.isVisible(), viewport + ': missing publication status form');
      assert(await projectForm.getByLabel('Ссылка на проект ВК').inputValue() === 'https://vk.com/club123',
        viewport + ': VK project link was not saved');
      assert(await page.getByLabel('Ссылка на проект в Telegram').inputValue() === 'https://t.me/project',
        viewport + ': Telegram project link was not saved');
      assert(await page.getByLabel('Комментарий к состоянию проекта').inputValue() === projectComment
        && await page.evaluate(() => window.projectInjected === undefined),
        viewport + ': project comment was lost or rendered as markup');
      await inspect(page, viewport, 'book-project-settings');
      await projectForm.getByLabel('Статус перевода').selectOption('paused');
      await projectForm.locator('.bp-project-links > summary').click();
      await projectForm.getByLabel('Ссылка на проект ВК').fill('');
      await projectForm.getByLabel('Ссылка на проект в Telegram').fill('https://t.me/project_updated');
      await projectForm.getByLabel('Комментарий к состоянию проекта').fill('Выпуск приостановлен');
      await submitProperty(projectForm, '/project-status');
      await page.waitForURL(base + '/me/books/' + bookId + '/settings#bp-release');
      await page.goto(projectSettings);
      assert(await page.getByLabel('Статус перевода').inputValue() === 'paused'
        && await page.getByLabel('Ссылка на проект ВК').inputValue() === ''
        && await page.getByLabel('Ссылка на проект в Telegram').inputValue() === 'https://t.me/project_updated'
        && await page.getByLabel('Комментарий к состоянию проекта').inputValue() === 'Выпуск приостановлен',
        viewport + ': project changes did not survive reload');
      await page.goto(base + '/me/teams/' + teamId + '/books');
      assert(await page.getByText('Новая книга ' + viewport, { exact: false }).count() >= 1,
        viewport + ': team association was not saved');
      await page.goto(base + '/me/books/' + bookId + '/settings/delayed-publication');
      assert(await page.locator('[name="publication_times"]').inputValue() === '06:00, 06:00, 06:00, 06:00, 06:00',
        viewport + ': publication cadence was not saved');
      assert(!(await page.locator('[name="enabled"]').isChecked()),
        viewport + ': disabled schedule was enabled without consent');
      await inspect(page, viewport, 'book-delayed-publication');
      await page.goto(base + '/me/books');
      assert(await page.locator('.author-workspace__book').count() === 1,
        'a newly created owned book must appear in the list');
      await page.locator('.account-main').getByRole('link', { name: 'Создать книгу' }).click();
      const longTitle = 'Длинное название '.repeat(8) + viewport + ' <script>window.authorTitleInjected=true</script>';
      await page.getByLabel('Название книги').fill(longTitle);
      await page.getByLabel('Язык', { exact: true }).fill('ru');
      const [createdLong] = await Promise.all([
        page.waitForResponse(response => response.request().method() === 'POST'
          && response.url() === base + '/me/books'),
        page.getByRole('button', { name: 'Создать книгу' }).click(),
      ]);
      assert(createdLong.status() === 303, 'long-title creation returned ' + createdLong.status());
      await page.waitForURL(url => /^\/books\/\d+$/.test(url.pathname));
      assert(await page.getByRole('heading', { level: 1 }).textContent() === longTitle,
        'book workspace must preserve the complete escaped title');
      await inspect(page, viewport, 'book-workspace-long-title');
      await page.goto(base + '/me/books');
      assert(await page.getByRole('link', { name: longTitle, exact: true }).count() === 1,
        'long title must remain complete and escaped');
      assert(await page.evaluate(() => window.authorTitleInjected === undefined), 'title executed as HTML');
      const query = page.locator('.owner-book-filters [name=q]');
      await query.fill(longTitle.slice(0, 35));
      await Promise.all([
        page.waitForURL(url => url.pathname === '/me/books' && url.searchParams.has('q')),
        page.locator('.owner-book-filters button[type=submit]').click(),
      ]);
      assert(await page.locator('.author-workspace__book').count() === 1,
        'owner search must filter server-side');
      assert(await page.getByRole('link', {name:longTitle,exact:true}).count() === 1);
      await page.goto(base + '/me/books');
      await inspectBookIndex(page, viewport, width, height, 2);
      await page.goto(base + '/me/books/' + bookId);
      assert(await page.getByRole('link', { name: 'Добавить главу' }).isVisible(),
        viewport + ': missing author chapter action');
      await inspectBookWorkspace(page,viewport,width,height,'empty',0);
      await inspect(page, viewport, 'draft');
      const description = 'Аннотация ' + viewport + ': <script>window.seoInjected=true</script> & текст';
      assert(await page.getByRole('link', { name: 'Свойства книги', exact: true }).isVisible());
      await page.goto(base + '/me/books/' + bookId + '/description');
      assert(await page.getByLabel('Описание', { exact: true }).inputValue() === initialDescription,
        viewport + ': metadata submitted from the unified form was lost');
      await page.waitForFunction(expected => document.getElementById('book-description-count')
        .textContent === expected, countText(initialDescription));
      await page.getByLabel('Описание', { exact: true }).fill(description);
      await inspect(page, viewport, 'description-editor');
      await page.getByRole('button', { name: 'Сохранить описание', exact: true }).click();
      await page.waitForURL(base + '/me/books/' + bookId + '/settings');
      assert(await page.locator('#bp-main').isVisible(), viewport + ': main properties pane hidden');
      assert(await page.getByLabel('Описание', { exact: true }).inputValue() === description,
        viewport + ': unified description did not survive save and reload');
      await page.locator('.book-settings-header a.bp-book-title').click();
      await page.waitForURL(base + '/books/' + bookId);
      await page.goto(base + '/me/books/' + bookId + '/description');
      assert(await page.getByLabel('Описание', { exact: true }).inputValue() === description,
        viewport + ': description did not survive save and reload');
      const propertiesLink = page.getByRole('link', { name: 'Свойства книги', exact: true });
      assert(await propertiesLink.getAttribute('href') === '/me/books/' + bookId + '/settings',
        viewport + ': description editor must link back to this book');
      await propertiesLink.click();
      await page.waitForURL(bookSettings);
      // This actor owns the Book. Chapter controls remain owner-only.
      await page.goto(base + '/me/books/' + bookId);
      await page.getByRole('link', { name: 'Добавить главу' }).click();
      await page.waitForURL('**/chapters/new');
      const chapterNumber = page.getByLabel('Номер главы');
      assert(await page.getByRole('checkbox', { name: 'Платная глава' }).isDisabled(),
        viewport + ': paid publication must be visibly unavailable for a draft book');
      assert(await page.getByText('Платные главы доступны после одобрения регистрации книги.').isVisible(),
        viewport + ': unavailable paid publication reason missing');
      assert(await chapterNumber.inputValue() === '1',
        viewport + ': first auto-number preview must be 1');
      assert(await chapterNumber.getAttribute('readonly') !== null,
        viewport + ': automatic chapter number must be read-only');
      await page.getByLabel('Название главы').fill('Глава для проверки');
      await page.getByLabel('Текст главы').fill('Проверочный текст: **важная строка**.');
      await inspectAuthorEditor(page, viewport, width, height, 'new-chapter');
      await inspect(page, viewport, 'editor');
      await page.getByRole('button', { name: 'Сохранить главу' }).click();
      await page.waitForURL(base + '/books/' + bookId);
      assert(await page.getByText('Глава для проверки').isVisible(),
        viewport + ': saved chapter absent from author list');
      assert(await page.locator('#book-state').getByText('Ожидает модерации', {exact:true}).isVisible(),
        viewport + ': saving chapter must not publish the book');
      assert(await page.getByRole('button', { name: 'Опубликовать книгу' }).count() === 0,
        viewport + ': obsolete manual publication returned');
      await inspectBookWorkspace(page,viewport,width,height,'draft',1);
      await inspect(page, viewport, 'chapter-saved');
      await page.getByRole('link', { name: 'Редактировать главу 1', exact: true }).click();
      await page.waitForURL(/\/chapters\/\d+\/edit$/);
      assert(await page.getByRole('heading', { name: 'Глава для проверки', exact: true }).isVisible(),
        viewport + ': missing draft editor');
      assert(await page.locator('h1 a[href^="/reader/"]').count() === 0,
        viewport + ': unpublished draft must not advertise an unreadable reader page');
      assert(await page.getByText('Редакция №1.').isVisible(),
        viewport + ': initial chapter revision missing');
      await page.getByLabel('Текст главы').fill('Обновлённая версия: **важная строка**.');
      await inspectAuthorEditor(page, viewport, width, height, 'edit-draft');
      await inspect(page, viewport, 'edit-draft');
      await page.getByRole('button', { name: 'Сохранить изменения' }).click();
      await page.waitForURL(base + '/books/' + bookId);
      assert(await page.locator('#book-state').getByText('Ожидает модерации', {exact:true}).isVisible(),
        viewport + ': draft edit must not publish book');

      const awaitingApproval = await page.goto(base + '/books/' + bookId);
      assert(awaitingApproval && awaitingApproval.status() === 200,
        viewport + ': owner must see the canonical closed book');
      assert(await page.getByRole('heading', { name: 'Ожидает модерации', exact: true }).isVisible());
      const guestCheck = await browser.newContext();
      try {
        assert((await guestCheck.request.get(base + '/books/' + bookId)).status() === 404,
          viewport + ': new book bypassed pending site review');
      } finally {
        await guestCheck.close();
      }
      const staff = await reviewWithSupport(browser, page, bookId, viewport);
      const newlyApproved = await page.goto(base + '/books/' + bookId);
      assert(newlyApproved && newlyApproved.status() === 200,
        viewport + ': site-approved book is not publicly visible');
      assert(await page.getByRole('heading', { name: 'Новая книга ' + viewport }).isVisible(),
        viewport + ': public book missing after release');
      await inspect(page, viewport, 'published');
      assert(await page.getByText(description, { exact: true }).isVisible(),
        viewport + ': public description missing or changed');
      assert(await page.evaluate(() => window.seoInjected === undefined),
        viewport + ': description executed as HTML');

      const firstOwnerRow = page.locator('#chapters .owner-toc-row').filter({
        has: page.locator('.book-detail-v14__number').getByText('1', { exact: true }),
      });
      const firstEditor = firstOwnerRow.locator('.book-detail-v14__chapter-name');
      assert(await firstEditor.isVisible(), viewport + ': owner chapter name must open editor');
      const firstEditHref = await firstEditor.getAttribute('href');
      assert(/^\/me\/books\/\d+\/chapters\/\d+\/edit$/.test(firstEditHref || ''),
        viewport + ': chapter name does not open the editor');
      const properties = firstOwnerRow.getByRole('link', { name: 'Свойства главы 1', exact: true });
      assert(await properties.getAttribute('href') === firstEditHref + '#chapter-properties',
        viewport + ': properties action does not target the existing parameter panel');
      await firstOwnerRow.getByRole('link', { name: 'Читать главу 1', exact: true }).click();
      await page.waitForURL(/\/reader\/\d+$/);
      assert(await page.getByText('Обновлённая версия:').isVisible(),
        viewport + ': published chapter text missing');
      await inspect(page, viewport, 'reader');
      phaseStarted = reportPhase('draft_and_initial_publication', viewport, phaseStarted);

      // BKR-96: one Save on an already public book immediately publishes
      // the new free chapter, without a second release confirmation.
      await page.goto(base + '/me/books/' + bookId);
      await page.getByRole('link', { name: 'Добавить главу' }).click();
      await page.waitForURL('**/chapters/new');
      assert(await page.getByText(/сразу после сохранения/).isVisible(),
        viewport + ': immediate release help text missing');
      assert(await page.getByLabel('Номер главы').inputValue() === '2',
        viewport + ': second auto-number preview must be 2');
      await page.getByLabel('Название главы').fill('Вторая глава опубликована');
      await page.getByLabel('Текст главы').fill('PUBLIC B06 new');
      await inspect(page, viewport, 'second-editor');
      await page.getByRole('button', { name: 'Сохранить главу' }).click();
      await page.waitForURL(base + '/books/' + bookId);
      assert(await page.getByText('Вторая глава опубликована').isVisible(),
        viewport + ': second saved chapter missing in author list');
      assert(await page.locator('.owner-toc-status').filter({ hasText: 'Черновик' }).count() === 0,
        viewport + ': saved free chapter must be released immediately');
      assert(await page.getByRole('link', { name: 'Выпустить главу' }).count() === 0,
        viewport + ': released free chapter still asks for confirmation');
      await inspectBookWorkspace(page,viewport,width,height,'published',2);
      await inspect(page, viewport, 'second-published-author');

      const publicBook = await page.goto(base + '/books/' + bookId);
      assert(publicBook && publicBook.status() === 200,
        viewport + ': public book missing after second Save');
      const secondLink = page.locator('#chapters').getByRole('link', { name: 'Читать главу 2', exact: true });
      assert(await secondLink.isVisible(),
        viewport + ': second free chapter not visible in public TOC');
      const href = await secondLink.getAttribute('href');
      assert(href && /^\/reader\/\d+$/.test(href),
        viewport + ': released chapter reader link invalid');
      await inspect(page, viewport, 'second-public-toc');

      // The shared editor uses actual neighbor identities; the final arrow
      // only opens a blank creation form and does not create/publish anything.
      await page.goto(base + firstEditHref);
      const editorNav = page.locator('.author-editor-nav');
      assert(await editorNav.count() === 2, viewport + ': editor navigation missing');
      const nextEditor = editorNav.first().getByRole('link', { name: 'Следующая глава', exact: true });
      const secondEditorHref = await nextEditor.getAttribute('href');
      assert(secondEditorHref === href.replace('/reader/', '/me/books/' + bookId + '/chapters/') + '/edit',
        viewport + ': next editor did not resolve the actual adjacent chapter');
      await nextEditor.click();
      await page.waitForURL(base + secondEditorHref);
      await editorNav.last().getByRole('link', { name: 'Предыдущая глава', exact: true }).click();
      await page.waitForURL(base + firstEditHref);
      await editorNav.first().getByRole('link', { name: 'Следующая глава', exact: true }).click();
      await page.waitForURL(base + secondEditorHref);
      const createNext = editorNav.last().getByRole('link', { name: 'Создать следующую главу', exact: true });
      await createNext.click();
      await page.waitForURL(base + '/me/books/' + bookId + '/chapters/new');
      assert(await page.getByLabel('Номер главы').inputValue() === '3',
        viewport + ': final arrow did not open auto-numbered creation');
      assert(await page.getByLabel('Название главы').inputValue() === '' &&
        await page.getByLabel('Текст главы').inputValue() === '',
        viewport + ': creation form was not blank');
      await page.goto(base + '/books/' + bookId);
      assert(await page.locator('#chapters .owner-toc-row').count() === 2,
        viewport + ': navigation unexpectedly created a chapter');
      await inspectRealBookAppearances(page, viewport, bookId, href);
      await secondLink.click();
      await page.waitForURL(/\/reader\/\d+$/);
      assert(await page.getByText('PUBLIC B06 new').isVisible(),
        viewport + ': reader did not display new public version');
      await inspect(page, viewport, 'second-reader');

      // S058: a published book must still allow a deliberately private free
      // draft, then owner-only scheduling, rescheduling and cancellation.
      await page.goto(base + '/me/books/' + bookId);
      await page.getByRole('link', { name: 'Добавить главу' }).click();
      await page.waitForURL('**/chapters/new');
      const privateChoice = page.getByLabel('Отложенная публикация');
      assert(await privateChoice.isVisible(),
        viewport + ': missing S058 delayed-publication option on public book');
      assert(await page.getByLabel('Номер главы').inputValue() === '3',
        viewport + ': delayed draft auto-number preview must be 3');
      await page.getByLabel('Название главы').fill('S058 scheduled draft');
      await page.getByLabel('Текст главы').fill('PRIVATE S058 browser content\n' + ('Длиннаястрокапредпросмотра'.repeat(10) + '\n').repeat(60));
      await privateChoice.check();
      await Promise.all([
        page.waitForURL(/\/chapters\/\d+\/release$/),
        page.getByRole('button', { name: 'Сохранить главу' }).click(),
      ]);
      const scheduledDraftUrl = page.url();
      const scheduledDraftId = scheduledDraftUrl.match(/\/chapters\/(\d+)\/release$/)?.[1];
      assert(scheduledDraftId,
        viewport + ': S058 new draft did not open release confirmation');
      assert(await page.getByText('PRIVATE S058 browser content').isVisible(),
        viewport + ': scheduled author preview lost exact private draft');
      await page.goto(base + '/me/books/' + bookId);
      await inspectBookWorkspace(page,viewport,width,height,'delayed',3);
      const beforeTime = await page.goto(base + '/reader/' + scheduledDraftId);
      assert(beforeTime && beforeTime.status() === 404,
        viewport + ': scheduled free chapter exposed before due time');
      await page.goto(scheduledDraftUrl);
      await inspectChapterRelease(page, viewport, width, height, out);
      const queue = require('./delayed_queue_browser.cjs');
      await queue.verifySharedSchedule(page, base, bookId, scheduledDraftId, viewport);
      await page.goto(scheduledDraftUrl);
      const scheduledUtc = new Date(Date.now() + 60 * 60 * 1000)
        .toISOString().slice(0, 16);
      // Exercise the compatibility HTTP contract without restoring the retired individual form.
      await queue.saveLegacySchedule(page, base, scheduledDraftUrl, scheduledUtc);
      assert(await page.locator('.author-release__status').filter({ hasText: 'Ожидает выпуска' }).isVisible(),
        viewport + ': scheduled release not shown as pending');
      await inspect(page, viewport, 's058-scheduled');
      // A single report permit is shared by the two concurrent owner journeys.
      if (viewport === 'desktop') {
        await require('./flow_report_visual.cjs').inspectReport(context, base, out, bookId);
      }
      await require('./author_shared_toc_visual.cjs').verifyOwnerToc(page, base, bookId, scheduledDraftId, scheduledUtc, viewport, inspect);
      const rescheduledUtc = new Date(Date.now() + 2 * 60 * 60 * 1000)
        .toISOString().slice(0, 16);
      await queue.saveLegacySchedule(page, base, scheduledDraftUrl, rescheduledUtc);
      assert((await page.content()).includes(rescheduledUtc),
        viewport + ': S058 changed UTC deadline was not persisted');
      await Promise.all([
        page.waitForNavigation(),
        page.getByRole('button', { name: 'Отменить отложенный выпуск' }).click(),
      ]);
      assert(await page.locator('.author-release__status').filter({ hasText: 'Отменено' }).isVisible(),
        viewport + ': cancelled S058 release still appears active');
      const afterCancel = await page.goto(base + '/reader/' + scheduledDraftId);
      assert(afterCancel && afterCancel.status() === 404,
        viewport + ': cancelled S058 draft became publicly readable');

      // BKR-96: the published free chapter editor is available to its owner.
      // A second release remains forbidden; Save immediately publishes V2.
      const chapterId = href.split('/').pop();
      const edit = await page.goto(base + '/me/books/' + bookId +
        '/chapters/' + chapterId + '/edit');
      assert(edit && edit.status() === 200,
        viewport + ': owner cannot edit a published free chapter');
      assert(await page.getByText(/Сохранение сразу обновит опубликованную редакцию/).isVisible(),
        viewport + ': published editor lacks immediate release explanation');
      assert(await page.getByRole('button', { name: 'Сохранить изменения' }).isVisible(),
        viewport + ': published free chapter editor has no Save');
      // NEwBOO "В главу": in TOR the chapter title itself is clickable.
      const linkedTitle = page.locator('h1 a.author-chapter-view-link');
      assert(await linkedTitle.getAttribute('href') === '/reader/' + chapterId,
        viewport + ': published chapter title does not lead to the real reader');
      await linkedTitle.click();
      await page.waitForURL(base + '/reader/' + chapterId);
      assert(await page.getByText('PUBLIC B06 new').isVisible(),
        viewport + ': title-to-reader navigation lost the published chapter');
      const editorHref = '/me/books/' + bookId + '/chapters/' + chapterId + '/edit';
      const ownerTitle = page.locator('#reader-title a.reader-owner-edit-title');
      assert(await ownerTitle.getAttribute('href') === editorHref,
        viewport + ': owner chapter title must return to the editor');
      await ownerTitle.click();
      await page.waitForURL(base + editorHref);
      assert(await page.getByRole('button', { name: 'Сохранить изменения' }).isVisible(),
        viewport + ': owner title did not open the editor');
      await page.goto(base + '/read/' + chapterId);
      assert(await ownerTitle.getAttribute('href') === editorHref,
        viewport + ': account reader lost the owner shortcut');
      await ownerTitle.click();
      await page.waitForURL(base + editorHref);
      await inspect(page, viewport, 'published-editor-title-link');
      await inspectAuthorEditor(page, viewport, width, height, 'edit-published');
      const release = await page.goto(base + '/me/books/' + bookId +
        '/chapters/' + chapterId + '/release');
      assert(release && release.status() === 404,
        viewport + ': published chapter still permits second release');

      // S001/S002/S006/S007: follow the same book across three independent
      // browser identities. A working author session must not substitute for
      // a guest's discovery or a reader's durable personal progress.
      phaseStarted = reportPhase('new_free_chapters_and_scheduling', viewport, phaseStarted);
      const guestContext = await browser.newContext({ viewport: { width, height } });
      const readerContext = await browser.newContext({ viewport: { width, height } });
      try {
        const guest = await guestContext.newPage();
        const catalogResponse = await guest.goto(base + '/catalog?q=' +
          encodeURIComponent('Новая книга ' + viewport), { waitUntil: 'networkidle' });
        assert(catalogResponse && catalogResponse.status() === 200,
          viewport + ': anonymous catalog failed');
        const bookCard = guest.locator('.book-mini-card__link[href="/books/' + bookId + '"]');
        assert(await bookCard.isVisible(),
          viewport + ': author publication is not discoverable by a guest');
        await bookCard.click();
        await guest.waitForURL(base + '/books/' + bookId);
        await require('./author_shared_toc_visual.cjs').verifyReaderToc(guest, viewport);
        const freeLink = guest.locator('a[href="' + href + '"]');
        assert(await freeLink.isVisible(), viewport + ': published free chapter missing in guest TOC');
        await freeLink.click();
        await guest.waitForURL(base + href);
        assert(await guest.getByText('PUBLIC B06 new').isVisible(),
          viewport + ': guest cannot read the real published chapter');
        assert(await guest.locator('#reader-title a').count() === 0,
          viewport + ': guest received an owner editor link');

        const reader = await readerContext.newPage();
        const readerEmail = 'reader.chapter.' + viewport + '@example.test';
        const readerPassword = randomBytes(24).toString('hex');
        await registerFixture(reader, base, readerEmail, readerPassword);
        await setFixtureDisplayName(reader, 'Читатель новой книги ' + viewport);

        const bookResponse = await reader.goto(base + '/books/' + bookId);
        assert(bookResponse && bookResponse.status() === 200,
          viewport + ': distinct reader cannot open the book');
        await require('./author_shared_toc_visual.cjs').verifyReaderToc(reader, viewport);
        await reader.getByRole('link', { name: 'Добавить в библиотеку' }).click();
        await reader.waitForURL(base + '/me/library/add/' + bookId);
        await reader.getByRole('button', { name: 'Сохранить книгу' }).click();
        await reader.waitForURL('**/me/library');
        await reader.goto(base + '/me/library?view=saved');
        assert(await reader.locator('.library-shelf-card a[href="/books/' + bookId + '"]').isVisible(),
          viewport + ': new reader bookmark is missing');
        assert((await reader.request.get(base + '/me/books/' + bookId + '/registration-status')).status() === 404,
          viewport + ': reader must not see the author review');
        assert((await reader.request.get(base + '/odmen/support')).status() === 403,
          viewport + ': reader must not see the support queue');
        console.log('ENOT09_FOUR_ROLES_OK ' + viewport + ': independent review, support, publication, discovery and bookmark');

        // S010: real reader UI -> server-side book like -> public counter.
        await reader.goto(base + '/books/' + bookId);
        const likeLink = reader.locator('a[href="/books/' + bookId + '/like"]');
        assert(await likeLink.isVisible(), viewport + ': S010 book like entry missing');
        await likeLink.click();
        await reader.waitForURL(base + '/books/' + bookId + '/like');
        assert(await reader.getByText('Отметок «Нравится»: 0').isVisible(),
          viewport + ': S010 initial public count wrong');
        await reader.getByRole('button', { name: 'Нравится', exact: true }).click();
        await reader.waitForURL(base + '/books/' + bookId + '/like?done=added');
        assert(await reader.getByText('Отметок «Нравится»: 1').isVisible(),
          viewport + ': S010 like was not persisted');
        await reader.reload();
        assert(await reader.getByText('Отметок «Нравится»: 1').isVisible(),
          viewport + ': S010 like lost on reload');
        await guest.goto(base + '/books/' + bookId);
        assert(await guest.getByText('Нравится: 1').isVisible(),
          viewport + ': S010 public counter not visible to guest');
        await reader.getByRole('button', { name: 'Убрать отметку «Нравится»' }).click();
        await reader.waitForURL(base + '/books/' + bookId + '/like?done=removed');
        assert(await reader.getByText('Отметок «Нравится»: 0').isVisible(),
          viewport + ': S010 unlike did not restore zero');
        await reader.reload();
        assert(await reader.getByRole('button', { name: 'Нравится', exact: true }).isVisible(),
          viewport + ': S010 unlike state was not durable');
        await guest.reload();
        assert(await guest.getByText('Нравится: 0').isVisible(),
          viewport + ': S010 public counter not updated after unlike');

        phaseStarted = reportPhase('guest_discovery_and_reader_likes', viewport, phaseStarted);
        // E-05 / S014: an account-follow is independent of saving a Book.
        // Exercise the real user action and private author-follow listing.
        await reader.goto(base + '/books/' + bookId);
        assert(await reader.getByRole('button', { name: 'Следить за автором' }).isVisible(),
          viewport + ': creator-follow control missing from book');
        await reader.getByRole('button', { name: 'Следить за автором' }).click();
        await reader.waitForURL(base + '/books/' + bookId);
        assert(await reader.getByRole('button', { name: 'Отписаться от автора' }).isVisible(),
          viewport + ': account-follow did not persist');
        await reader.goto(base + '/me/creators');
        const followed = reader.locator('.creator-follow-workspace');
        assert(await followed.isVisible(), viewport + ': private followed-creators page missing');
        assert(await followed.getAttribute('aria-label') === 'Подписки на авторов',
          viewport + ': accessible section label missing');
        assert(await followed.locator('h1').count() === 0 &&
          await followed.getByRole('heading', { name: 'Подписки на авторов', exact: true }).count() === 0,
          viewport + ': duplicate author-follow heading must not exist in HTML');
        assert(await reader.locator('a[href="/me/creators"][aria-current="page"]').count() === 1,
          viewport + ': current author-follow navigation missing');
        assert(await reader.getByText('Автор ' + viewport).isVisible(),
          viewport + ': authoritative owner not in reader follows');
        assert(await reader.getByRole('link', { name: 'Новая книга ' + viewport }).isVisible(),
          viewport + ': source Book attribution missing');
        await inspect(reader, viewport, 'creator-followed');
        await reader.getByRole('button', { name: 'Отписаться от автора' }).click();
        await reader.waitForURL(base + '/me/creators');
        assert(await reader.getByText(/Вы пока не подписаны на авторов/).isVisible(),
          viewport + ': unsubscribe did not deactivate the follow');
        assert(await followed.locator('h1').count() === 0 &&
          await followed.getByRole('heading', { name: 'Подписки на авторов', exact: true }).count() === 0,
          viewport + ': empty author-follow page must not render a duplicate heading');
        await reader.goto(base + '/books/' + bookId);
        assert(await reader.getByRole('button', { name: 'Следить за автором' }).isVisible(),
          viewport + ': re-follow after unsubscribe unavailable');
        await reader.getByRole('button', { name: 'Следить за автором' }).click();
        await reader.waitForURL(base + '/books/' + bookId);
        assert(await reader.getByRole('button', { name: 'Отписаться от автора' }).isVisible(),
          viewport + ': new active creator period absent');

        // The author publishes a new chapter in the same account after the
        // reader follows the author. This is not a BookFollow: the feed entry
        // must be produced by the creator-follow period alone.
        await page.goto(base + '/me/books/' + bookId);
        await page.getByRole('link', { name: 'Добавить главу' }).click();
        await page.waitForURL('**/chapters/new');
        assert(await page.getByLabel('Номер главы').inputValue() === '4',
          viewport + ': follower update auto-number preview must be 4');
        await page.getByLabel('Название главы').fill('Глава после подписки');
        await page.getByLabel('Текст главы').fill('Новая глава после подписки автора.');
        await page.getByRole('button', { name: 'Сохранить главу' }).click();
        await page.waitForURL(base + '/books/' + bookId);
        await reader.goto(base + '/me/library?view=updates');
        const updates = reader.locator('#new-chapters');
        assert(await updates.getByRole('heading', { name: 'Новые главы подписок' }).isVisible(),
          viewport + ': release feed missing');
        assert(await updates.getByText('Глава после подписки').isVisible(),
          viewport + ': release by followed author in same account was not delivered to feed');
        // The authenticated follow feed intentionally opens free chapters in
        // /read/:id so the reader can save progress and complete the chapter.
        const newRelease = updates.locator('a[href^="/read/"]').last();
        assert(await newRelease.isVisible(), viewport + ': free author release has no private reader link');
        const newReleaseHref = await newRelease.getAttribute('href');
        assert(/^\/read\/\d+$/.test(newReleaseHref),
          viewport + ': free author release must open the completion-capable reader');
        await newRelease.click();
        await reader.waitForURL(base + newReleaseHref);
        assert(await reader.getByText('Новая глава после подписки автора.').isVisible(),
          viewport + ': reader could not open the author release');
        await inspect(reader, viewport, 'author-release-feed');

        const privateReader = await reader.goto(base + '/read/' + chapterId);
        assert(privateReader && privateReader.status() === 200,
          viewport + ': account-only free reader failed');
        assert(await reader.locator('#reader-title a.reader-owner-edit-title').count() === 0,
          viewport + ': non-owner received an editor link');
        assert(await reader.getByRole('heading', { name: 'Вторая глава опубликована' }).isVisible(),
          viewport + ': saved free edition heading missing');
        await reader.locator('#p-1 .reader-piece__text').click();
        const savePlace = reader.getByRole('button', { name: 'Сохранить место здесь' });
        assert(await savePlace.isVisible(), viewport + ': progress form absent');
        await savePlace.click();
        await reader.waitForURL(base + '/read/' + chapterId + '#p-1');
        await reader.goto(base + '/me/library');
        assert(await reader.locator('a[href="/read/' + chapterId + '#p-1"]').isVisible(),
          viewport + ': new reader did not persist a chapter-specific place');
        await inspect(reader, viewport, 'cross-user-saved');

        // C-08/S007: saved books and reading positions have independent lifetimes.
        // A second authenticated account must not inherit the reader's bookmark.
        await page.goto(base + '/me/library?view=saved');
        assert(await page.locator('#saved-books a[href="/books/' + bookId + '"]').count() === 0,
          viewport + ': reader bookmark leaked into the author account');
        await reader.goto(base + '/me/library?view=saved');
        const savedBooks = reader.locator('#saved-books');
        const savedCard = savedBooks.locator('.library-shelf-card').filter({
          has: reader.locator('a[href="/books/' + bookId + '"]'),
        });
        await savedCard.getByRole('button', { name: 'Убрать из библиотеки' }).click();
        await reader.waitForURL(base + '/me/library');
        await reader.goto(base + '/me/library?view=saved');
        assert(await savedBooks.locator('a[href="/books/' + bookId + '"]').count() === 0,
          viewport + ': removed bookmark returned after reload');
        await reader.goto(base + '/me/library');
        assert(await reader.locator('a[href="/read/' + chapterId + '#p-1"]').isVisible(),
          viewport + ': removing bookmark erased the saved reading position');
        await inspect(reader, viewport, 'bookmark-removed');

        await reader.goto(base + '/me');
        assert(await reader.locator('.account-sidebar form[action="/logout"]').count() === 0,
          viewport + ': logout must not appear in account section navigation');
        await reader.locator('.site-account-menu__trigger').click();
        const headerLogoutForm = reader.locator('#tor-account-menu form[action="/logout"]');
        assert(await headerLogoutForm.locator('input[name="csrf_token"]').count() === 1,
          viewport + ': global logout must retain CSRF');
        await headerLogoutForm.getByRole('button', { name: 'Выйти', exact: true }).click();
        await reader.waitForURL('**/login');
        await reader.goto(base + '/me/library');
        assert(new URL(reader.url()).pathname === '/login',
          viewport + ': revoked reader session still accesses personal library');
        assert(new URL(reader.url()).searchParams.get('next') === '/me/library',
          viewport + ': library login lost its return destination');
        await reader.getByLabel('Электронная почта').fill(readerEmail);
        await reader.getByLabel('Пароль').fill(readerPassword);
        await reader.getByRole('button', { name: 'Войти', exact: true }).click();
        await reader.waitForURL(base + '/me/library');
        const resume = reader.locator('a[href="/read/' + chapterId + '#p-1"]');
        await reader.goto(base + '/me/library?view=saved');
        assert(await savedBooks.locator('a[href="/books/' + bookId + '"]').count() === 0,
          viewport + ': removed bookmark returned after logout and login');
        await reader.goto(base + '/me/library');
        assert(await resume.isVisible(),
          viewport + ': reader lost saved place after logout and login');
        await resume.click();
        await reader.waitForURL(base + '/read/' + chapterId + '#p-1');
        assert(await reader.locator('#p-1:target').count() === 1 && await reader.locator('.reader-resume__link').count() === 0,
          viewport + ': saved anchor not available after return');
        assert(await reader.getByText('PUBLIC B06 new').isVisible(),
          viewport + ': resumed reader text differs from author publication');
        await inspect(reader, viewport, 'cross-user-resumed');

        await reader.goto(base + '/books/' + bookId);
        await reader.getByRole('link', { name: 'Добавить в библиотеку' }).click();
        await reader.waitForURL(base + '/me/library/add/' + bookId);
        await reader.getByRole('button', { name: 'Сохранить книгу' }).click();
        await reader.waitForURL(base + '/me/library');
        await reader.goto(base + '/me/library?view=saved');
        assert(await savedBooks.locator('a[href="/books/' + bookId + '"]').count() === 1,
          viewport + ': removed book could not be saved again exactly once');
        await reader.goto(base + '/me/library');
        assert(await resume.isVisible(),
          viewport + ': re-adding bookmark changed saved reading position');
        await inspect(reader, viewport, 'bookmark-restored');
        phaseStarted = reportPhase('creator_follow_and_reading_progress', viewport, phaseStarted);
        await require('./enot_restart_browser.cjs').verifyRestart(browser, {
          viewport, staff, owner: page, reader, bookId, chapterId, scheduledDraftId,
        });
        phaseStarted = reportPhase('four_role_restart', viewport, phaseStarted);
        // E-12/S047-S048: a real reader selection becomes a version-pinned
        // issue. The author edits the chapter separately and closes the task.
        const issueReader = await reader.goto(base + '/read/' + chapterId);
        assert(issueReader && issueReader.status() === 200,
          viewport + ': E-12 reader is not available');
        assert(await reader.locator('.reader-issues > summary').isVisible() &&
          await reader.locator('.reader-issues form').isHidden(),
          viewport + ': E-12 correction form must start collapsed');
        const selectIssueQuote = async () => reader.evaluate(() => {
          const span = Array.from(document.querySelectorAll(
            '.reader-private__content [data-md-start]')).find(
              element => element.textContent.includes('PUBLIC'));
          if (!span || !span.firstChild || span.firstChild.nodeType !== Node.TEXT_NODE) return false;
          const offset = span.firstChild.textContent.indexOf('PUBLIC');
          if (offset < 0) return false;
          const range = document.createRange();
          range.setStart(span.firstChild, offset);
          range.setEnd(span.firstChild, offset + 6);
          const selection = window.getSelection();
          selection.removeAllRanges();
          selection.addRange(range);
          document.dispatchEvent(new Event('selectionchange'));
          return true;
        });
        const selectedQuote = await selectIssueQuote();
        assert(await reader.locator('.reader-issues form').isVisible(),
          viewport + ': E-12 valid selection must open the correction form');
        assert(selectedQuote && await reader.locator('#issue-quote').inputValue() === 'PUBLIC',
          viewport + ': E-12 exact source quotation was not selected');
        assert(await reader.locator('#issue-block').inputValue() === '1',
          viewport + ': E-12 selection lost its block');
        await reader.getByLabel('Предложение').fill('PUBLIC исправлено');
        await reader.getByRole('button', { name: 'Отправить автору' }).click();
        await reader.waitForURL(base + '/read/' + chapterId + '?issue=sent');
        assert(await reader.locator('.reader-issue-feedback[role="status"]')
          .getByText('Сообщение об ошибке отправлено автору.').isVisible(),
          viewport + ': E-12 reader got no visible submission receipt');
        assert(await selectIssueQuote(), viewport + ': E-12 repeat selection failed');
        await reader.getByLabel('Предложение').fill('PUBLIC исправлено');
        await reader.getByRole('button', { name: 'Отправить автору' }).click();
        await reader.waitForURL(base + '/read/' + chapterId + '?issue=repeat');
        assert(await reader.locator('.reader-issue-feedback[role="status"]')
          .getByText('Такое сообщение уже было отправлено автору.').isVisible(),
          viewport + ': E-12 duplicate submission had no visible result');

        const issueQueue = base + '/me/books/' + bookId + '/issues';
        const forbiddenReaderQueue = await reader.goto(issueQueue);
        assert(forbiddenReaderQueue && forbiddenReaderQueue.status() === 404,
          viewport + ': E-12 reader gained access to someone else\'s issue queue');
        const authorQueue = await page.goto(issueQueue);
        assert(authorQueue && authorQueue.status() === 200,
          viewport + ': E-12 owner cannot open the issue queue');
        const issueCard = page.getByTestId('author-text-issue');
        assert(await issueCard.locator('blockquote').getByText('PUBLIC', { exact: true }).isVisible(),
          viewport + ': E-12 author cannot see the verified quote');
        assert(await issueCard.count() === 1,
          viewport + ': E-12 duplicate submission created two author tasks');
        assert(await issueCard.locator('select[name="status"]').inputValue() === 'new', 'E-12 wrong initial state');
        await inspect(page, viewport, 'text-issue-author-queue');
        await issueCard.locator('select[name="status"]').selectOption('fixed');
        await page.getByRole('button', { name: 'Сохранить состояние' }).click();
        await page.waitForURL(issueQueue + '?error=revision');
        assert(await page.getByRole('alert').getByText(/Сначала опубликуйте исправленную редакцию/).isVisible(),
          viewport + ': E-12 premature fixed status was not rejected');
        await page.goto(issueQueue);

        const editIssueChapter = '/me/books/' + bookId + '/chapters/' + chapterId + '/edit';
        const issueEditorLink = page.locator('a[href="' + editIssueChapter + '"]');
        assert(await issueEditorLink.isVisible(),
          viewport + ': E-12 task does not lead to the correct chapter editor');
        await issueEditorLink.click();
        await page.waitForURL(base + editIssueChapter);
        await page.getByLabel('Текст главы').fill('PUBLIC B06 corrected');
        await page.getByRole('button', { name: 'Сохранить изменения' }).click();
        await page.waitForURL(base + '/books/' + bookId);
        const fixedReader = await reader.goto(base + '/read/' + chapterId);
        assert(fixedReader && fixedReader.status() === 200
          && await reader.getByText('PUBLIC B06 corrected').isVisible(),
          viewport + ': E-12 new published version not visible to reader');

        await page.goto(issueQueue);
        await issueCard.locator('select[name="status"]').selectOption('fixed');
        await issueCard.locator('textarea[name="resolution_note"]')
          .fill('Исправлено в новой редакции');
        await page.getByRole('button', { name: 'Сохранить состояние' }).click();
        await page.waitForURL(issueQueue);
        await page.goto(issueQueue + '?status=fixed');
        assert(await issueCard.locator('blockquote').getByText('PUBLIC', { exact: true }).isVisible(),
          viewport + ': E-12 old immutable quote lost after chapter update');
        assert(await issueCard.getByText(/Состояние: Исправлена/).isVisible() &&
          await issueCard.locator('select[name="status"]').inputValue() === 'fixed' &&
          await issueCard.locator('textarea[name="resolution_note"]').inputValue() === 'Исправлено в новой редакции',
          viewport + ': E-12 fixed status and author decision not durable');
        assert(await page.getByText(/Исправлено в опубликованной редакции №/).isVisible(),
          viewport + ': E-12 fixed issue is not linked to a published revision');
        const anonymousQueue = await guest.goto(issueQueue);
        assert(anonymousQueue && new URL(guest.url()).pathname === '/login',
          viewport + ': E-12 guest gained access to private author issues');
        await inspect(page, viewport, 'text-issue-fixed');
        phaseStarted = reportPhase('chapter_correction_issues', viewport, phaseStarted);
        await require('./enot_reader_audit.cjs')(context, base, out, viewport, width, height, [
          ['/me/books/{id}/settings', '/me/books/' + bookId + '/settings'],
          ['/me/books/{id}/settings/access-level', '/me/books/' + bookId + '/settings/access-level'],
          ['/me/books/{id}/settings/delete', '/me/books/' + bookId + '/settings/delete'],
          ['/me/books/{id}/settings/lifecycle', '/me/books/' + bookId + '/settings/lifecycle'],
          ['/me/books/{id}/settings/origin', '/me/books/' + bookId + '/settings/origin'],
          ['/me/books/{id}/settings/ownership', '/me/books/' + bookId + '/settings/ownership'],
          ['/me/books/{id}/settings/project-status', '/me/books/' + bookId + '/settings/project-status'],
          ['/me/books/{id}/settings/related', '/me/books/' + bookId + '/settings/related'],
          ['/me/books/{id}/settings/sources', '/me/books/' + bookId + '/settings/sources'],
          ['/me/books/{id}/settings/titles', '/me/books/' + bookId + '/settings/titles'],
          ['/me/books/{id}/preview', '/me/books/' + bookId + '/preview'],
          ['/me/books/{id}/recommendations', '/me/books/' + bookId + '/recommendations'],
          ['/me/books/{id}/chapters/illustrated', '/me/books/' + bookId + '/chapters/illustrated'],
          ['/books/{id}/stats', '/books/' + bookId + '/stats'],
          ['/me/teams/{id}/books', '/me/teams/' + teamId + '/books'],
          ['/me/teams/{id}/analytics', '/me/teams/' + teamId + '/analytics'],
        ], 'existing-author');
        await require('./enot_package_fixture_audit.cjs')(context,base,out,viewport,width,height);
        // Existing real owner session, GET-only: no package, offer or grant is created.
        for (const [route,next,name] of [
          ['/me/layers','section[aria-labelledby="author-layers-list-heading"]','package-list-header'],
          ['/me/layers/new','.author-layers-page__empty','package-new-header'],
        ]) {
          const response=await page.goto(base+route);
          assert(response&&response.status()===200&&page.url()===base+route,
            viewport+': owner package page unavailable');
          await require('./enot_stackable_header.cjs').assertStackableHeader(page,next,viewport+'/'+name);
          if(name==='package-new-header'){
            const {assertFormControl,assertFormPanel}=require('./enot_form_roles.cjs');
            await assertFormControl(page,'#layer-title','label[for="layer-title"]',viewport+'/package/title');
            await assertFormControl(page,'.author-layer-card__form button[type="submit"]',null,viewport+'/package/create');
            await assertFormPanel(page,'.author-layers-page__empty',viewport+'/package/panel');
          }
          await inspect(page,viewport,name);
        }
        // Reuse the already approved solo-owned book, Team, owner and
        // distinct reader, only after all existing author fixture checks.
        await require('./d2_public_matrix.cjs')({
          owner: page, reader, guest, base, out, viewport, width, bookId, teamId,
        });
      } finally {
        await guestContext.close();
        await readerContext.close();
      }
      await context.close();
      reportPhase('context_cleanup', viewport, phaseStarted);
      console.log(`CI_BROWSER_PHASE_SECONDS scenario=${timingScenario} phase=viewport_total viewport=${viewport} seconds=${((performance.now() - viewportStarted) / 1000).toFixed(3)}`);
      })
    );
    const failures = viewportRuns.filter(result => result.status === 'rejected');
    if (failures.length) {
      throw new AggregateError(failures.map(result => result.reason),
        'Author desktop/mobile browser acceptance failed');
    }
    console.log('TOR H/S001/S002/S006/S007 browser PASS: 390/1440 author release, guest discovery, distinct reader bookmark and resumed progress');
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
