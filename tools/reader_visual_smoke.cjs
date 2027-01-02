const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
const { chromium } = require('playwright');
const fs = require('node:fs');
const path = require('node:path');
const { assertSiteTheme, chooseSiteTheme, verifySiteThemeNavigation, assertPrivateShellCsp } = require('./site_theme_navigation.cjs');
const { reviewPrivateMatrix } = require('./ui_private_matrix.cjs');
const { openAccountNavigation, closeAccountNavigation } = require('./workspace_navigation.cjs');

const { performance } = require('node:perf_hooks');
const timingScenario = 'tools/reader_visual_smoke.cjs';
const ioTotals = {
  goto: { count: 0, elapsedMs: 0 },
  reload: { count: 0, elapsedMs: 0 },
  screenshot: { count: 0, elapsedMs: 0 }
};

function reportPhase(phase, viewport, started) {
  const finished = performance.now();
  console.log(`CI_BROWSER_PHASE_SECONDS scenario=${timingScenario} phase=${phase} viewport=${viewport} seconds=${((finished - started) / 1000).toFixed(3)}`);
  return finished;
}

async function measureIo(operation, execute) {
  const started = performance.now();
  try {
    return await execute();
  } finally {
    ioTotals[operation].count += 1;
    ioTotals[operation].elapsedMs += performance.now() - started;
  }
}

async function timedGoto(page, ...args) {
  return measureIo('goto', () => page.goto(...args));
}

async function timedReload(page, ...args) {
  return measureIo('reload', () => page.reload(...args));
}

function reportIoTotals() {
  // Only direct calls in this script are included; click-driven navigations
  // and nested browser modules are covered by phase totals, not IO totals.
  for (const [operation, values] of Object.entries(ioTotals)) {
    console.log(`CI_BROWSER_IO_SECONDS scenario=${timingScenario} operation=${operation} scope=main_script count=${values.count} seconds=${(values.elapsedMs / 1000).toFixed(3)}`);
  }
}

const base = 'http://127.0.0.1:3098';
const out = process.env.TOR_READER_SHOTS || 'reader-shots';
fs.mkdirSync(out, { recursive: true });

function assert(ok, why) {
  if (!ok) throw new Error(why);
}

async function inspectLibraryNoOverflow(page, label) {
  const widths = await page.evaluate(() => ({
    root: document.documentElement.scrollWidth,
    body: document.body.scrollWidth,
    viewport: document.documentElement.clientWidth
  }));
  assert(widths.root <= widths.viewport + 1 && widths.body <= widths.viewport + 1,
    label + ': private library horizontal overflow ' + JSON.stringify(widths));
}

async function inspectBookTocContrast(page, name) {
  const failures = await page.locator('.chapter-toc__item').evaluateAll(rows => {
    const luminance = color => {
      const rgb = color.match(/[\d.]+/g).slice(0, 3).map(Number).map(v => {
        v /= 255;
        return v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4;
      });
      return .2126 * rgb[0] + .7152 * rgb[1] + .0722 * rgb[2];
    };
    return rows.flatMap(row => {
      const background = luminance(getComputedStyle(row).backgroundColor);
      return [...row.querySelectorAll('a, .book-detail-v14__number, .book-detail-v14__chapter-name, .chapter-toc__badge')].flatMap(text => {
        const foreground = luminance(getComputedStyle(text).color);
        const ratio = (Math.max(foreground, background) + .05) /
          (Math.min(foreground, background) + .05);
        return ratio < 4.5 ? [{ text: text.textContent, ratio }] : [];
      });
    });
  });
  assert(failures.length === 0, name + ': unreadable TOC text ' + JSON.stringify(failures));
}

// Mobile private /read regression: the screenshot used to show a technical
// paragraph card and an always-open, unstyled correction form.
async function assertPrivateReaderPresentation(page, label) {
  const panel = page.locator('.reader-private details#text-issues');
  assert(await panel.count() === 1, label + ': correction form must have one native disclosure');
  const summary = panel.locator('summary');
  const form = panel.locator('form');
  assert(await form.count() === 1 && await form.isHidden(),
    label + ': technical correction form visible before interaction');
  const reading = await page.evaluate(() => {
    const article = document.querySelector('.reader-private .chapter-content');
    const boxes = [article, ...article.querySelectorAll('.reader-piece')];
    const styled = boxes.every(node => {
      const css = getComputedStyle(node);
      return css.backgroundColor === 'rgba(0, 0, 0, 0)' &&
        css.boxShadow === 'none' && ['Top','Right','Bottom','Left'].every(side =>
          parseFloat(css['border' + side + 'Width']) === 0);
    });
    return { styled, count: document.querySelectorAll('.reader-private .reader-topbar').length,
      instruction: !!document.querySelector('.reader-private .reader-page__subtitle'),
      thanks: document.querySelectorAll('.reader-private .reader-page__thanks button').length };
  });
  assert(reading.styled && reading.count === 1 && !reading.instruction && reading.thanks === 1,
    label + ': card, duplicate toolbar, instruction or thanks regression');
  await summary.click();
  try {
    assert(await form.isVisible(), label + ': native correction disclosure is not usable');
    const layout = await form.evaluate(node => {
      const frame = node.getBoundingClientRect();
      const fields = [...node.querySelectorAll('textarea, select')].map(field => {
        const rect = field.getBoundingClientRect();
        const css = getComputedStyle(field);
        return { left:rect.left, right:rect.right, top:rect.top, bottom:rect.bottom,
          height:rect.height, font:parseFloat(css.fontSize), radius:parseFloat(css.borderTopLeftRadius) };
      });
      const button = node.querySelector('button[type=submit]');
      const rect = button.getBoundingClientRect();
      return { overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        grid: getComputedStyle(node).display === 'grid',
        aligned: fields.every((f, i) => Math.abs(f.left-frame.left)<=1 &&
          Math.abs(f.right-frame.right)<=1 && f.height>=44 && f.font>=16 && f.radius>0 &&
          (!i || f.top >= fields[i-1].bottom)),
        fields: fields.length,
        submit: rect.height>=44 && rect.left>=frame.left-1 && rect.right<=frame.right+1 };
    });
    assert(layout.overflow<=1 && layout.grid && layout.aligned && layout.fields===3 && layout.submit,
      label + ': expanded issue form overflows or uses raw inline controls ' + JSON.stringify(layout));
  } finally {
    await summary.click();
  }
  assert(await form.isHidden(), label + ': correction form did not collapse');
}

async function inspect(page, name, where) {
  const metrics = await page.evaluate(() => ({
    content: document.documentElement.scrollWidth,
    viewport: document.documentElement.clientWidth,
    body: document.body.scrollWidth
  }));
  assert(metrics.content <= metrics.viewport + 1 && metrics.body <= metrics.viewport + 1,
    name + ': ' + where + ' horizontal overflow ' + JSON.stringify(metrics));
  assert(await page.locator('h1').isVisible(), name + ': missing h1');
  const headingRoles = {
    catalog:['compact'], toc:['book','compact'], book:['book','compact'],
    me:['section'], library:['page'], bookmarked:['page'], 'library-saved':['page'],
  };
  if (where === 'catalog' && await page.locator('.catalog-v5').count() === 1) {
    // The approved V5 catalogue deliberately has no visible title row.
    // Keep an accessible, named heading and verify its visually hidden geometry.
    const heading = page.getByRole('heading', { level: 1, name: 'Каталог', exact: true });
    assert(await heading.count() === 1, name + ': catalogue heading missing or duplicated');
    assert(await page.locator('.catalog-v5').getAttribute('aria-labelledby') === 'catalog-title',
      name + ': catalogue accessible name is not wired');
    assert(await heading.getAttribute('id') === 'catalog-title', name + ': catalogue heading ID changed');
    const hidden = await heading.evaluate(node => {
      const css = getComputedStyle(node);
      const rect = node.getBoundingClientRect();
      return { position: css.position, overflow: css.overflow,
        clipPath: css.clipPath, width: rect.width, height: rect.height };
    });
    assert(hidden.position === 'absolute' && hidden.overflow === 'hidden' &&
      hidden.clipPath === 'inset(50%)' && hidden.width === 1 && hidden.height === 1,
      name + ': catalogue accessible heading is not visually hidden ' + JSON.stringify(hidden));
  } else if (headingRoles[where]) {
    const {assertHeadingRole}=require('./enot_typography_roles.cjs');
    await assertHeadingRole(page.locator('h1'),headingRoles[where],name+'/'+where);
    if(where==='me') {
      const resume = page.getByRole('heading', { name: 'Продолжить чтение', level: 2, exact: true });
      assert(await resume.isVisible() && await resume.evaluate(node =>
        getComputedStyle(node).fontSize === '16px' && node.scrollWidth <= node.clientWidth + 1),
        name + ': reading heading missing, clipped or outside the compact profile scale');
    }
  }
  await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, name + '-' + where + '.png');
  if (manualVisualReviewEnabled()) {
    const screenshotStarted = performance.now();
    try {
      await page.screenshot({ path: path.join(out, name + '-' + where + '.png'), fullPage: true });
    } finally {
      ioTotals.screenshot.count += 1;
      ioTotals.screenshot.elapsedMs += performance.now() - screenshotStarted;
    }
  }
}

(async () => {
  const suiteStarted = performance.now();
  const browser = await chromium.launch({ headless: true });
  reportPhase('chromium_launch', 'all', suiteStarted);
  try {
    for (const [name, width, height] of [['desktop', 1440, 900], ['mobile', 390, 844]]) {
      let checkpoint = performance.now();
      const page = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: 1 });
      const book = await timedGoto(page, base + '/books/1', { waitUntil: 'load' });
      assert(book && book.status() === 200, name + ': public book missing');
      const hero = await page.locator('.book-hero-card').evaluate(node => {
        const bounds = selector => node.querySelector(selector).getBoundingClientRect().toJSON();
        return { title: bounds('h1'), actions: bounds('.book-hero-actions'),
          cover: bounds('.book-cover-xl'), secondary: bounds('.book-hero-secondary-actions') };
      });
      assert(Math.abs(hero.cover.width / hero.cover.height - 2 / 3) < .035,
        name + ': book hero lost its 2:3 cover');
      assert(hero.actions.y < height, name + ': reading actions are below the first viewport');
      assert(hero.secondary.y >= hero.actions.y + hero.actions.height,
        name + ': secondary actions precede reading');
      if (name === 'mobile') {
        assert(hero.title.y + hero.title.height <= hero.actions.y,
          name + ': mobile title must precede reading and secondary controls');
        assert(hero.cover.width <= 128, name + ': mobile cover dominates the first viewport');
      }
      const freeRow = page.locator('.chapter-toc__item').filter({ has: page.locator('a[href="/reader/101"]') });
      const paidRow = page.locator('.chapter-toc__item--paid').filter({ has: page.locator('a[href="/reader/103"]') });
      assert(await freeRow.getByText('Начало истории', { exact: true }).isVisible(), name + ': TOC invisible');
      assert(await freeRow.locator('.book-detail-v14__read').isVisible(), name + ': free read action missing');
      assert(await paidRow.getByText('Платная глава', { exact: true }).isVisible(), name + ': paid metadata missing');
      assert(await paidRow.locator('.book-detail-v14__read').count() === 0, name + ': guest received a paid read action');
      assert(!(await page.content()).includes('PRIVATE-PAID-MARKER'), name + ': paid text in TOC');
      await inspectBookTocContrast(page, name);
      await inspect(page, name, 'toc');
      checkpoint = reportPhase('guest_toc', name, checkpoint);
      // S005: a visible paid TOC entry must lead to an explanatory page,
      // not an empty 404, an invented checkout, or private chapter text.
      const paidLink = paidRow.locator('a[href="/reader/103"]');
      assert(await paidLink.isVisible(), name + ': paid chapter link missing');
      await paidLink.click();
      await page.waitForURL('**/reader/103');
      assert(await page.getByRole('heading', { name: 'Для чтения нужен доступ' }).isVisible(),
        name + ': paywall heading missing');
      assert(await page.locator('.reader-access-page').getByRole('link', { name: 'Войти', exact: true }).isVisible(),
        name + ': paywall sign-in link missing');
      assert(await page.getByRole('link', { name: 'Вернуться к книге' }).isVisible(),
        name + ': paywall return link missing');
      assert(!(await page.content()).includes('PRIVATE-PAID-MARKER'),
        name + ': paid chapter leaked in paywall');
      const paidResponse = await timedGoto(page, base + '/reader/103');
      assert(paidResponse && paidResponse.status() === 200,
        name + ': published paid chapter should show access explanation');
      assert((paidResponse.headers()['cache-control'] || '').includes('no-store'),
        name + ': paywall must not enter shared caches');
      assert((paidResponse.headers()['x-robots-tag'] || '').includes('noindex'),
        name + ': paywall must not be indexed');
      await inspect(page, name, 'paywall');
      checkpoint = reportPhase('guest_paywall', name, checkpoint);
      await timedGoto(page, base + '/books/1');
      // E-02: Chromium must exercise the actual NEwBOO discussion link and page,
      // not just HTTP tests of the Rust handlers. Use only public fixture data.
      const commentsLink = page.getByRole('link', { name: 'Читать и оставить комментарий' });
      assert(await commentsLink.isVisible(), name + ': book discussion link missing');
      await commentsLink.click();
      await page.waitForURL('**/books/1/comments');
      assert(await page.getByRole('heading', { name: /Комментарии к книге/ }).isVisible(),
        name + ': discussion heading missing');
      assert(await page.getByRole('link', { name: 'Войти, чтобы оставить комментарий' }).isVisible(),
        name + ': anonymous reader must see sign-in invitation');
      assert(await page.locator('form.comments-form').count() === 0,
        name + ': guest must not receive an authenticated comment form');
      assert(await page.getByText('Комментариев пока нет.').isVisible(),
        name + ': empty discussion state missing');
      const commentsHTML = await page.content();
      assert(!commentsHTML.includes('PRIVATE-PAID-MARKER') &&
        !commentsHTML.includes('PRIVATE-DRAFT-MARKER'),
        name + ': private text leaked through discussion page');
      await inspect(page, name, 'comments-guest');
      checkpoint = reportPhase('guest_comments', name, checkpoint);
      const hiddenDiscussion = await timedGoto(page, base + '/books/2/comments');
      assert(hiddenDiscussion && hiddenDiscussion.status() === 404,
        name + ': hidden book discussion must be denied');
      assert((hiddenDiscussion.headers()['cache-control'] || '').includes('no-store'),
        name + ': hidden discussion response must not enter shared caches');
      await timedGoto(page, base + '/books/1');
      const pageOne = await timedGoto(page, base + '/books/1?limit=1');
      assert(pageOne && pageOne.status() === 200, name + ': paginated book HTTP');
      assert(await page.getByRole('link', { name: 'Следующие главы' }).isVisible(),
        name + ': missing keyset navigation');
      await page.getByRole('link', { name: 'Следующие главы' }).click();
      await page.waitForURL(/after=1\.101#chapters$/);
      assert(await page.locator('.chapter-toc__item--paid a[href="/reader/103"]').getByText('Платная глава', {exact: true}).isVisible(),
        name + ': second keyset page invisible');
      assert(!(await page.content()).includes('PRIVATE-PAID-MARKER'),
        name + ': paid body leaked in keyset page');
      await timedGoto(page, base + '/books/1');
      await page.locator('.chapter-toc__item .book-detail-v14__read[href="/reader/101"]').click();
      await page.waitForURL('**/reader/101');
      assert(await page.locator('.reader-public .reader-topbar__back[href="/books/1"]').isVisible(),
        name + ': NEwBOO reader back link missing');
      assert(await page.locator('.reader-public .reader-topbar__title').isVisible(),
        name + ': reader topbar missing');
      assert(await page.locator('.reader-public .reader-page__title').isVisible(),
        name + ': original chapter heading missing');
      assert(await page.locator('body.reader-standalone [data-free-toc]').count() === 1,
        name + ': standalone chapter must have a single table of contents');
      assert(await page.locator('.reader-page__meta, .site-header, .site-footer, [data-support-widget]').count() === 0,
        name + ': unexpected chrome or version label in the reader');
      assert(await page.locator('[data-reader-settings-open]').isVisible(),
        name + ': free settings missing');
      // H/S047: TOC is loaded from the real bounded, free+paid metadata API.
      assert(await page.locator('[data-free-toc-list] li').count() === 0,
        name + ': free TOC loaded before opening');
      if (name !== 'mobile') {
        await page.locator('[data-free-toc] > summary').hover();
        assert(!(await page.locator('[data-free-toc]').evaluate(el => el.open)),
          name + ': hovering the TOC trigger must not open it');
      }
      await page.locator('[data-free-toc] > summary').click();
      await page.waitForFunction(() =>
        document.querySelectorAll('[data-free-toc-list] li').length >= 2);
      assert(await page.locator('[data-free-toc-list] [aria-current="page"]').count() === 1,
        name + ': free reader TOC lacks active chapter');
      assert(await page.locator('[data-free-toc-list] a[href="/reader/103"]').isVisible(),
        name + ': published paid chapter metadata missing from free TOC');
      assert(await page.locator('[data-free-toc-list]').getByText('Платная · нужен доступ').isVisible(),
        name + ': free reader TOC missing paid access warning');
      assert(!(await page.locator('[data-free-toc-list]').innerText()).includes('PRIVATE-PAID-MARKER'),
        name + ': paid content leaked into public TOC');
      assert(await page.locator('[data-free-toc-modal][role="dialog"]').isVisible(),
        name + ': centered TOC modal was not shown');
      assert(await page.locator('[data-free-toc-list] [aria-current="page"]').textContent() ===
        await page.locator('#reader-title').textContent(), name + ': TOC changed the authored title');
      assert(await page.locator('[data-free-toc-status]').textContent() === '',
        name + ': technical row count must not remain after loading');
      assert(await page.locator('[data-free-toc-list] .reader-free-toc__row--current small').count() === 0,
        name + ': redundant current-chapter label');
      const tocViewport = page.viewportSize();
      for (const checkWidth of (name === 'mobile' ? [320, 390] : [1440])) {
        await page.setViewportSize({ width: checkWidth, height });
        const geometry = await page.locator('[data-free-toc-modal]').evaluate(modal => {
          const head = modal.querySelector('.reader-free-toc__head');
          const title = head.querySelector('strong');
          const close = head.querySelector('[data-free-toc-close]');
          const rect = element => element.getBoundingClientRect();
          return { width: rect(close).width, height: rect(close).height,
            titleWidth: rect(title).width, titleRight: rect(title).right,
            closeLeft: rect(close).left, closeRight: rect(close).right,
            headHeight: rect(head).height, modalHeight: rect(modal).height,
            modalRight: rect(modal).right, viewport: innerWidth };
        });
        assert(geometry.width >= 44 && geometry.width <= 48 &&
          geometry.height >= 44 && geometry.height <= 48 &&
          geometry.titleWidth >= 100 && geometry.headHeight <= 112 &&
          geometry.titleRight <= geometry.closeLeft + 1 &&
          geometry.closeRight <= geometry.modalRight + 1 &&
          geometry.modalRight <= geometry.viewport + 1 &&
          geometry.modalHeight < 360,
          name + '/' + checkWidth + ': TOC layout broken ' + JSON.stringify(geometry));
        if (checkWidth === 1440) {
          const backdrop = page.locator('[data-free-toc-backdrop]');
          await page.locator('[data-free-toc-close]').hover();
          const idle = await backdrop.evaluate(el => getComputedStyle(el).backgroundColor);
          await page.mouse.move(2, 2);
          const hovered = await backdrop.evaluate(el => ({
            color: getComputedStyle(el).backgroundColor, hovered: el.matches(':hover'),
          }));
          assert(idle === 'rgba(18, 22, 29, 0.45)' && hovered.hovered && hovered.color === idle,
            name + ': TOC backdrop must remain translucent on hover ' + JSON.stringify(hovered));
          // Temporarily reduce the rendered metadata window to exercise the
          // small-book CSS without changing the server fixture or paging state.
          const small = await page.locator('[data-free-toc-modal]').evaluate(modal => {
            const list = modal.querySelector('[data-free-toc-list]');
            const rows = [...list.children];
            const measure = () => ({
              width: modal.getBoundingClientRect().width,
              columns: getComputedStyle(list).gridTemplateColumns.split(' ').length,
            });
            try {
              list.replaceChildren(rows[0]);
              const one = measure();
              list.replaceChildren(...rows.slice(0, 2));
              return { one, two: measure() };
            } finally {
              list.replaceChildren(...rows);
            }
          });
          assert(small.one.columns === 1 && small.one.width <= 420 &&
            small.two.columns === 2 && small.two.width <= 720,
            name + ': compact TOC sizing broken ' + JSON.stringify(small));
        }
      }
      await page.setViewportSize(tocViewport);
      await page.locator('[data-free-toc-close]').click();
      assert(!(await page.locator('[data-free-toc-modal]').isVisible()),
        name + ': TOC close button must hide the modal');
      assert(await page.locator('[data-free-toc] > summary').evaluate(el => el === document.activeElement),
        name + ': TOC must restore focus to its trigger');
      assert(await page.locator('[data-free-issue-form]').count() === 0,
        name + ': guest must not receive issue submission form');
      assert(await page.locator('[data-chapter-comments]').count() === 1,
        name + ': guest cannot read public chapter discussion');
      assert(await page.locator('[data-chapter-comment-form]').count() === 0,
        name + ': guest received chapter comment form or CSRF');
      assert(await page.locator('[data-chapter-comments]')
        .getByRole('link', { name: 'Войти, чтобы оставить комментарий' }).isVisible(),
        name + ': guest missing chapter-only login action');
      assert(await page.getByRole('link', { name: 'Войти, чтобы сообщить автору' }).isVisible(),
        name + ': guest lacks account-only report entrypoint');
      assert(await page.locator('[data-free-progress-chapter]').count() === 0,
        name + ': guest received authenticated progress metadata');
      const freeResponse = await page.request.get(base + '/reader/101');
      assert((freeResponse.headers()['content-security-policy'] || '').includes("script-src 'self'"),
        name + ': free reader script blocked');
      assert((freeResponse.headers()['content-security-policy'] || '').includes("connect-src 'self'"),
        name + ': authenticated reader cannot reach its own progress API');
      const lockedResponse = await page.request.get(base + '/reader/103');
      const lockedPolicy = lockedResponse.headers()['content-security-policy'] || '';
      assert(/script-src 'sha256-[A-Za-z0-9+/]{43}=';/.test(lockedPolicy) &&
        lockedPolicy.includes("connect-src 'self';") &&
        !lockedPolicy.includes("script-src 'self'") &&
        !lockedPolicy.includes("unsafe-inline"),
        name + ': guest paywall must allow only the integrity-pinned auth dialog');
      // NEwBOO's original reader keeps a scroll/paginated setting in the
      // same storage key. TOR must not erase an unsupported setting.
      await page.evaluate(() => {
        const saved = JSON.parse(localStorage.getItem('readerSettings') || '{}');
        localStorage.setItem('readerSettings',
          JSON.stringify({ ...saved, renderMode: 'paginated' }));
      });
      await timedReload(page, { waitUntil: 'load' });
      await page.locator('[data-reader-settings-open]').click();
      await page.locator('[data-reader-theme="sepia"]').click();
      await page.locator('[data-reader-font-family="sans"]').click();
      await page.locator('[data-reader-font-scale]').fill('120');
      await page.locator('[data-reader-line-height]').fill('200');
      await page.locator('[data-reader-width]').fill('980');
      await page.locator('[data-reader-gap]').fill('140');
      await page.keyboard.press('Escape');
      await timedReload(page, { waitUntil: 'load' });
      const preferences = await page.evaluate(() => ({
        theme: document.documentElement.dataset.freeReaderTheme,
        width: document.querySelector('[data-free-reader]').style.getPropertyValue('--free-reader-width'),
        font: document.querySelector('[data-free-reader]').style.getPropertyValue('--free-font-family'),
        stored: JSON.parse(localStorage.getItem('readerSettings') || '{}')
      }));
      assert(preferences.theme === 'sepia' && preferences.width === '980px' &&
        preferences.font.includes('Arial') && preferences.stored.fontScale === 1.2 &&
        preferences.stored.paragraphGap === 1.4 && preferences.stored.renderMode === 'paginated',
        name + ': saved preferences failed ' + JSON.stringify(preferences));
      await inspect(page, name + '-preferences', 'reader');
      await page.locator('[data-reader-settings-open]').click();
      await page.locator('[data-reader-settings-reset]').click();
      await page.keyboard.press('Escape');
      await timedReload(page, { waitUntil: 'load' });
      assert(await page.locator('[data-reader-font-output]').textContent() === '100%',
        name + ': reset not persisted');
      const afterReset = await page.evaluate(() =>
        JSON.parse(localStorage.getItem('readerSettings') || '{}'));
      assert(afterReset.renderMode === 'paginated',
        name + ': reset erased NEwBOO render mode');
      assert(await page.getByText('Первая строка').count() > 0, name + ': no actual text');
      const html = await page.content();
      assert(!html.includes('<script>alert(1)</script>'), name + ': unsafe author HTML');
      assert(html.includes('&lt;script&gt;'), name + ': escaped author HTML not displayed');
      assert(!html.includes('PRIVATE-PAID-MARKER'), name + ': paid body leaked');
      assert(html.includes('д'.repeat(1200)), name + ': long Unicode fixture missing');
      if (width === 1440) await require('./reader_surface_contract.cjs')(page, 'free');
      await inspect(page, name, 'reader');
      checkpoint = reportPhase('guest_reader', name, checkpoint);
      for (const url of [
        '/api/v1/chapters/101/read',
        '/api/v1/chapters/103/read?purchase_id=999',
        '/api/v1/chapters/102/read?preview=1'
      ]) {
        const denied = await timedGoto(page, base + url);
        assert(denied && denied.status() === 404, name + ': alternative reader access ' + url);
        assert((denied.headers()['cache-control'] || '').includes('no-store'),
          name + ': cacheable alternative reader denial ' + url);
        assert(!(await page.content()).includes('PRIVATE-PAID-MARKER'),
          name + ': private marker leaked from ' + url);
      }
      for (const denied of ['/reader/102', '/reader/104', '/books/2', '/api/v1/books/2/toc']) {
        const response = await timedGoto(page, base + denied);
        assert(response && response.status() === 404, name + ': denied URL ' + denied);
        assert((response.headers()['cache-control'] || '').includes('no-store'),
          name + ': shared-cacheable denied URL ' + denied);
        if (denied === '/books/2') {
          const cards = page.locator('.book-error-promos__card');
          assert(await cards.count() >= 1 && await cards.count() <= 3,
            name + ': missing published-book recovery links');
          assert(await page.getByRole('heading', { name: 'Другие книги на сайте' }).isVisible(),
            name + ': book recovery heading missing');
          assert(!(await page.content()).includes('PRIVATE-PAID-MARKER'),
            name + ': private chapter body leaked into 404');
          assert((await page.locator('meta[name="robots"]').getAttribute('content')).includes('noindex'),
            name + ': 404 indexed');
        }
      }
      await page.close();
      reportPhase('guest_denials', name, checkpoint);
    }
    // H-web-07: real source dark tokens and original dark logo, no JavaScript.
    // The old NEwBOO manual theme control is intentionally not advertised
    // until the strict script-src 'none' policy has a reviewed server alternative.
    for (const [name, width, height] of [['desktop', 1440, 900], ['mobile', 390, 844]]) {
      let checkpoint = performance.now();
      const page = await browser.newPage({
        viewport: { width, height }, deviceScaleFactor: 1, colorScheme: 'dark'
      });
      for (const [location, url] of [
        ['home', '/'],
        ['catalog', '/catalog'],
        ['book', '/books/1'],
        ['comments', '/books/1/comments'],
        ['reader', '/reader/101'],
        ['register', '/register']
      ]) {
        const response = await timedGoto(page, base + url, { waitUntil: 'load' });
        assert(response && response.status() === 200,
          name + ': dark theme ' + location + ' failed HTTP');
        const css = await page.evaluate(() => {
          const root = getComputedStyle(document.documentElement);
          const logo = document.querySelector('.site-logo');
          const body = getComputedStyle(document.body);
          return {
            scheme: root.colorScheme,
            background: body.backgroundColor,
            token: root.getPropertyValue('--bg-main').trim(),
            text: root.getPropertyValue('--text-main').trim(),
            logo: logo ? getComputedStyle(logo).backgroundImage : null
          };
        });
        assert(css.scheme.includes('dark'), name + ': CSS did not advertise dark controls');
        assert(css.token === '#0b1120' && css.text === '#f8fafc',
          name + ': original NEwBOO dark tokens missing: ' + JSON.stringify(css));
        assert(css.background === 'rgb(11, 17, 32)',
          name + ': still uses light page background');
        assert(location === 'reader' ? css.logo === null : css.logo.includes('pandaolate-header-dark.png'),
          name + ': original dark PNG not selected');
        if (location === 'book') await inspectBookTocContrast(page, name + '-dark');
        await inspect(page, name + '-dark', location);
        if (location === 'catalog' && width === 390) {
          await page.locator('.site-mobile-menu__trigger').click();
          assert(await page.getByRole('navigation', { name: 'Мобильная навигация' }).isVisible(),
            name + ': dark mobile menu not usable');
          await page.locator('.site-mobile-menu__trigger').click();
        }
        checkpoint = reportPhase('theme_dark_' + location, name, checkpoint);
      }
      await page.emulateMedia({ colorScheme: 'light' });
      await timedGoto(page, base + '/catalog', { waitUntil: 'load' });
      const restored = await page.evaluate(() => {
        const root = getComputedStyle(document.documentElement);
        return {
          scheme: root.colorScheme,
          token: root.getPropertyValue('--bg-main').trim(),
          logo: getComputedStyle(document.querySelector('.site-logo')).backgroundImage,
          background: getComputedStyle(document.body).backgroundColor
        };
      });
      assert(restored.scheme.includes('light') && restored.token === '#f7f7f8',
        name + ': light theme should be preserved on preference change');
      assert(restored.background === 'rgb(247, 247, 248)' &&
        restored.logo.includes('pandaolate-header.png') &&
        !restored.logo.includes('-dark.png'),
        name + ': original light logo and surface not restored');
      await inspect(page, name + '-light', 'catalog');
      await page.close();
      reportPhase('theme_light', name, checkpoint);
    }
    await require('./enot_typography_browser.cjs')(browser, base, out);
    // Exercise real PostgreSQL account forms on both target viewport sizes.
    for (const [name, width, height] of [['desktop', 1440, 900], ['mobile', 390, 844]]) {
      let checkpoint = performance.now();
      const context = await browser.newContext({
        viewport: { width, height }, deviceScaleFactor: 1
      });
      const page = await context.newPage();
      await timedGoto(page, base + '/register');
      assert(await page.getByRole('heading', { name: 'Регистрация' }).isVisible(), name + ': registration form hidden');
      assert(await page.locator('.auth-card--newboo .auth-panda__svg').isVisible(),
        name + ': original NEwBOO panda missing on registration');
      const authHeading = page.locator('.auth-card--newboo h1.auth-card__title');
      assert(await authHeading.count() === 1 && await authHeading.isVisible(),
        name + ': exactly one visible auth heading required');
      assert((await authHeading.textContent()).trim() === 'Пандаолейт',
        name + ': auth brand heading missing');
      assert(await authHeading.getAttribute('aria-label') === 'Регистрация — Пандаолейт',
        name + ': accessible registration heading missing');
      assert(await page.locator('.auth-card--newboo .auth-card__kicker').count() === 0,
        name + ': duplicate auth kicker returned');
      assert(await page.locator('form[action="/register"][novalidate]').count() === 1,
        name + ': browser-native English validation must be disabled');
      await inspect(page, name, 'register');
      checkpoint = reportPhase('registration_form', name, checkpoint);
      assert(await page.locator('form[action="/register"] input[required]').count() === 3);
      assert(await page.locator('form[action="/register"] [name="display_name"]').count() === 0);
      await page.getByLabel('Электронная почта').fill('visual.' + name + '@example.test');
      await page.getByLabel('Пароль (8–128 символов)').fill('1234');
      await page.getByLabel('Повторите пароль', { exact: true }).fill(await page.getByLabel('Пароль (8–128 символов)', { exact: true }).inputValue());
      const invalidPost = page.waitForResponse(response =>
        response.url().endsWith('/register') && response.request().method() === 'POST'
      );
      await page.getByRole('button', { name: 'Создать учётную запись' }).click();
      const invalidResponse = await invalidPost;
      assert(invalidResponse.status() === 400, name + ': expected server-side weak-password rejection');
      assert(await page.getByRole('alert').getByText('Пароль должен содержать от 8 до 128 символов').isVisible(),
        name + ': Russian password feedback missing');
      assert(await page.getByLabel('Электронная почта').inputValue() === 'visual.' + name + '@example.test',
        name + ': email lost after validation error');
      assert(await page.getByLabel('Пароль (8–128 символов)').inputValue() === '',
        name + ': submitted password must not be replayed');
      await inspect(page, name, 'register-validation');
      checkpoint = reportPhase('registration_validation', name, checkpoint);
      await page.getByLabel('Пароль (8–128 символов)').fill('TestPassphrase2026');
      await page.getByLabel('Повторите пароль', { exact: true }).fill(await page.getByLabel('Пароль (8–128 символов)', { exact: true }).inputValue());
      const beforeCookies = await page.context().cookies(base);
      const beforeCsrf = beforeCookies.find(c => c.name === 'tor-dev-csrf');
      const beforeToken = await page.locator('input[name="csrf_token"]').inputValue();
      // Never print CSRF/session values. Metadata is sufficient to debug cookies.
      const before = {
        csrfCookie: Boolean(beforeCsrf),
        hasMatchingToken: beforeCsrf ? beforeCsrf.value === beforeToken : false,
        tokenLength: beforeToken.length,
        cookieNames: beforeCookies.map(c => c.name),
      };
      const submitted = page.waitForResponse(response =>
        response.url().endsWith('/register') && response.request().method() === 'POST'
      );
      await page.getByRole('button', { name: 'Создать учётную запись' }).click();
      const registerResponse = await submitted;
      if (registerResponse.status() !== 303) {
        const headers = await registerResponse.request().allHeaders();
        const requestCookieNames = (headers.cookie || '').split(';')
          .map(x => x.trim().split('=')[0]).filter(Boolean);
        throw new Error(name + ': register HTTP ' + registerResponse.status() +
          ', diagnostics ' + JSON.stringify({
            ...before,
            origin: headers.origin || null,
            fetchSite: headers['sec-fetch-site'] || null,
            cookieNamesInRequest: requestCookieNames,
            postsCsrf: (registerResponse.request().postData() || '').includes('csrf_token=')
          }));
      }
      await page.waitForURL('**/me', { timeout: 10000 });
      const profileName = page.locator('h1.me-home-name');
      const generatedName = await profileName.innerText();
      assert(/^Читатель №[0-9a-f]{16}$/.test(generatedName), name + ': neutral profile missing');
      assert(!generatedName.includes('visual.'), name + ': email leaked into name');
      assert(await page.getByRole('heading', { name: generatedName, level: 1, exact: true }).isVisible(),
        name + ': profile identity heading missing');
      assert(await page.locator('.me-home-resume a[href="/me/library"]').isVisible(),
        name + ': empty reading history must offer the library');
      const accountNav = await openAccountNavigation(page);
      const authorMenu = accountNav.locator('summary').filter({ hasText: /^Книги и авторство$/ });
      await authorMenu.click();
      assert(await accountNav.locator('a[href="/me/books/new"]').count() === 0,
        name + ': fresh reader must not receive book creation access');
      for (const [label, href] of [['Мои книги', '/me/books']]) {
        const link = accountNav.getByRole('link', { name: label, exact: true });
        assert(await link.isVisible() && await link.getAttribute('href') === href,
          name + ': missing or misdirected author action ' + label);
      }
      await authorMenu.click();
      await closeAccountNavigation(page);
      assert(!(await page.content()).includes('Анализ ваших переходов'),
        name + ': unimplemented personal analysis advertised');
      assert(!(await page.content()).includes('<h2>Приватность</h2>'),
        name + ': obsolete privacy panel still rendered');
      await inspect(page, name, 'me');
      checkpoint = reportPhase('registration_success', name, checkpoint);
      await verifySiteThemeNavigation(page, base, name);
      checkpoint = reportPhase('site_theme_navigation', name, checkpoint);
      const libraryNav = await openAccountNavigation(page);
      await libraryNav.getByRole('link', { name: 'Библиотека', exact: true }).click();
      await page.waitForURL('**/me/library');
      // UI-13: at 320 and 390px all native GET tabs must fit without
      // hidden horizontal scrolling or a script-dependent overflow menu.
      const libraryTabs = page.getByRole('navigation', { name: 'Разделы библиотеки' });
      const openLibraryMenu = async () => {
        if (page.viewportSize().width <= 800 && !await libraryTabs.isVisible()) {
          await page.locator('label[for="library-workspace-nav-toggle"]').click();
        }
        assert(await libraryTabs.isVisible(), name + ': library menu unavailable');
      };
      for (const checkWidth of (name === 'mobile' ? [390, 320] : [1440])) {
        await page.setViewportSize({ width: checkWidth, height });
        await openLibraryMenu();
        await require('./shared_shell_geometry.cjs').assertStableNavigationItems(page,'.library-v10__nav-body','a.library-tab',name+'/'+checkWidth);
        const navBox = await libraryTabs.boundingBox();
        assert(navBox, name + ': missing private library tabs');
        const sidebar = await page.locator('.library-v10__sidebar').boundingBox();
        const results = await page.locator('.library-v10__main').boundingBox();
        assert(sidebar && results, name + ': V10 library workspace missing');
        assert(await libraryTabs.locator('.library-v10__nav-group').count() === 3,
          name + ': library navigation groups missing');
        if (checkWidth > 800) {
          assert(sidebar.x + sidebar.width <= results.x + 1,
            name + ': library desktop sidebar overlaps results');
        } else {
          assert(sidebar.y + sidebar.height <= results.y + 1,
            name + ': library mobile navigation overlaps results');
        }
        assert(await page.locator('.library-v10__main > .library-display-controls').count() === 1,
          name + ': layout choices must be in the results toolbar');
        assert(await libraryTabs.getByRole('link').count() === 7, name + ': unexpected library sections');
        assert(await libraryTabs.locator('a[href*="shelf_state="], a[href*="shelf_favorite="]').count() === 0, name + ': filters duplicated in navigation');
        for (const label of ['Все книги', 'Продолжить чтение', 'Сохранённые книги', 'Новые главы', 'Рекомендации друзей', 'История чтения', 'Приобретения']) {
          const tab = libraryTabs.getByRole('link', { name: label, exact: true });
          const box = await tab.boundingBox();
          assert(box && box.x >= navBox.x - 1 &&
            box.x + box.width <= navBox.x + navBox.width + 1,
          name + '/' + checkWidth + ': tab is clipped or off-screen: ' + label);
        }
        const choices = page.getByRole('navigation', { name: 'Вид личной библиотеки' });
        for (const label of ['Обычный', 'Компактный', 'Карточки']) {
          assert(await choices.getByRole('link', { name: label, exact: true }).isVisible(),
            name + '/' + checkWidth + ': native library layout action lost: ' + label);
        }
        await inspectLibraryNoOverflow(page, name + '/' + checkWidth);
      }
      await page.setViewportSize({ width, height });
      assert((await page.locator('.library-intro, .library-kicker').count()) === 0,
        name + ': decorative private-library header returned');
      assert(await page.getByRole('link', { name: 'Рекомендации друзей' }).isVisible(),
        name + ': friend recommendations link is lost');
      if (width <= 800) {
        await page.locator('label[for="library-workspace-nav-toggle"]').click();
        assert(!await libraryTabs.isVisible(), name + ': mobile library menu must collapse');
      }
      assert(await page.getByText('Ваша книжная полка пока пуста').isVisible(), name + ': empty library state missing');

      await inspect(page, name, 'library');
      // Account -> Library -> Friends -> Library -> Account, real links under
      // the same session and strict private CSP. Check both direct and deep URLs.
      await require('./account_library_navigation.cjs')(page, base, name);
      // S007: a book can be saved before any progress or purchase is recorded.
      await timedGoto(page, base + '/books/1');
      await page.getByRole('link', { name: 'Добавить в библиотеку' }).click();
      await page.waitForURL('**/me/library/add/1');
      assert(await page.getByRole('button', { name: 'Сохранить книгу' }).isVisible(),
        name + ': bookmark confirmation missing');
      await page.getByRole('button', { name: 'Сохранить книгу' }).click();
      await page.waitForURL('**/me/library');
      await openLibraryMenu();
      await libraryTabs.getByRole('link', { name: 'Сохранённые книги', exact: true }).click();
      await page.waitForURL('**/me/library?view=saved');
      assert(await page.locator('#saved-books').getByRole('link', { name: 'Книга для браузерной приёмки', exact: true }).isVisible(),
        name + ': personal bookmark missing');
      const shelfCard = page.locator('#saved-books .library-shelf-card').filter({
        has: page.getByRole('link', { name: 'Книга для браузерной приёмки', exact: true })
      });
      const filterPanel = page.locator('details.library-v10__filter-panel');
      const filterSummary = filterPanel.locator('summary');
      assert(await filterPanel.count() === 1 && await filterPanel.getAttribute('open') === null,
        name + ': default shelf filters must be collapsed');
      assert(await filterSummary.isVisible(), name + ': native filter summary missing');
      if (name === 'mobile') {
        for (const checkWidth of [320, 390]) {
          await page.setViewportSize({ width: checkWidth, height });
          await page.evaluate(() => window.scrollTo(0, 0));
          const box = await shelfCard.boundingBox();
          assert(box && box.y < height - 20,
            name + '/' + checkWidth + ': first saved card is pushed below the viewport');
          await inspectLibraryNoOverflow(page, name + '/' + checkWidth + '/collapsed-filter');
        }
        await page.setViewportSize({ width, height });
      }
      await filterSummary.click();
      assert(await filterPanel.getAttribute('open') !== null &&
        await filterPanel.getByRole('form', { name: 'Фильтры сохранённых книг' }).isVisible(),
        name + ': native filter disclosure did not open');
      await inspectLibraryNoOverflow(page, name + '/expanded-filter');
      await filterSummary.click();
      assert(await filterPanel.getAttribute('open') === null, name + ': filters did not collapse');
      const preferences = shelfCard.locator('.library-v10__preferences');
      assert(await preferences.locator('select[name="reading_state"]').inputValue() === '',
        name + ': legacy/new bookmark was assigned an invented reading state');
      await preferences.locator('select[name="reading_state"]').selectOption('planned');
      await preferences.getByRole('checkbox', { name: 'Избранное' }).check();
      await preferences.getByRole('button', { name: 'Сохранить статус' }).click();
      await page.waitForURL('**/me/library?view=saved');
      assert(await shelfCard.locator('select[name="reading_state"]').inputValue() === 'planned',
        name + ': explicit reading state not persisted');
      assert(await shelfCard.getByRole('checkbox', { name: 'Избранное' }).isChecked(),
        name + ': private favorite not persisted');
      const cover = shelfCard.locator('.library-book-art');
      const heartOff = cover.getByRole('button', { name: 'Убрать из избранного' });
      assert(await heartOff.getAttribute('aria-pressed') === 'true',
        name + ': saved cover heart must reflect the actual favorite');
      await heartOff.click();
      await page.waitForURL('**/me/library?view=saved');
      assert(await shelfCard.locator('select[name="reading_state"]').inputValue() === 'planned',
        name + ': favorite-only update changed reading state');
      assert(!await shelfCard.locator('.library-v10__preferences').getByRole('checkbox', { name: 'Избранное' }).isChecked(),
        name + ': favorite-only update not persisted');
      await cover.getByRole('button', { name: 'Добавить в избранное' }).click();
      await page.waitForURL('**/me/library?view=saved');
      assert(await cover.getByRole('button', { name: 'Убрать из избранного' }).getAttribute('aria-pressed') === 'true',
        name + ': favorite did not return');
      await cover.getByRole('button', { name: 'Подписаться на обновления', exact: true }).click();
      await page.waitForURL('**/me/library?view=saved');
      assert(await cover.getByRole('button', { name: 'Отписаться от обновлений', exact: true }).getAttribute('aria-pressed') === 'true',
        name + ': cover follow not persisted');
      await cover.getByRole('button', { name: 'Отписаться от обновлений', exact: true }).click();
      await page.waitForURL('**/me/library?view=saved');
      assert(await cover.getByRole('button', { name: 'Подписаться на обновления', exact: true }).isVisible(),
        name + ': cover unfollow not persisted');
      const shelfFilters = page.getByRole('form', { name: 'Фильтры сохранённых книг' });
      // Existing deep links remain valid; both select the saved section, not a second nav item.
      const savedTab = libraryTabs.getByRole('link', { name: 'Сохранённые книги', exact: true });
      await timedGoto(page, base + '/me/library?view=saved&shelf_state=planned');
      await openLibraryMenu();
      assert(await shelfCard.isVisible() && await savedTab.getAttribute('aria-current') === 'page',
        name + ': direct state filter lost');
      assert(await shelfFilters.locator('select[name="shelf_state"]').inputValue() === 'planned', name + ': direct state filter not selected');
      await timedGoto(page, base + '/me/library?view=saved&shelf_favorite=1');
      await openLibraryMenu();
      assert(await filterPanel.getAttribute('open') !== null && await shelfFilters.isVisible(),
        name + ': active filters must remain expanded');
      assert(await shelfCard.isVisible() && await savedTab.getAttribute('aria-current') === 'page',
        name + ': direct favorite filter lost');
      assert(await shelfFilters.getByRole('checkbox', { name: 'Только избранное' }).isChecked());
      await shelfFilters.getByRole('searchbox').fill('браузерной');
      await shelfFilters.locator('select[name="shelf_state"]').selectOption('planned');
      await shelfFilters.getByRole('checkbox', { name: 'Только избранное' }).check();
      await Promise.all([
        page.waitForResponse(r => r.url().includes('shelf_state=planned') && r.status() === 200),
        shelfFilters.getByRole('button', { name: 'Найти' }).click()
      ]);
      assert(await shelfCard.isVisible(), name + ': filtered bookmark missing');
      await inspectLibraryNoOverflow(page, name + '/filtered-shelf');
      await shelfFilters.getByRole('link', { name: 'Сбросить' }).click();
      await page.waitForURL('**/me/library?view=saved');
      assert(await filterPanel.getAttribute('open') === null,
        name + ': reset must restore compact filter state');
      await inspect(page, name, 'bookmarked');
      // UI-04: authenticated library layouts still use a native GET selector.
      // Only the two exact global assets may run; keep the protected form.
      const layoutNav = page.getByRole('navigation', { name: 'Вид личной библиотеки' });
      for (const [title, mode] of [
        ['Компактный', 'compact'], ['Карточки', 'cards'], ['Обычный', 'standard']
      ]) {
        const expected = base + '/me/library?view=saved&layout=' + mode;
        const navigation = page.waitForResponse(response =>
          response.url() === expected && response.status() === 200);
        await layoutNav.getByRole('link', { name: title, exact: true }).click();
        const response = await navigation;
        assertPrivateShellCsp(response.headers(), name + ': library layout');
        assert((await page.locator('section.library-v2')
          .getAttribute('data-tor-library-layout')) === mode,
          name + ': selected layout is missing');
        assert((await page.locator('.library-display-controls a[aria-current="true"]').count()) === 1,
          name + ': layout navigation must expose one selected option');
        assert(await page.locator('#saved-books').getByRole('link', { name: 'Книга для браузерной приёмки', exact: true }).isVisible(),
          name + ': layout switch lost the saved book');
        assert((await page.locator('form[action="/me/library/1/remove"] input[name="csrf_token"]').count()) === 1,
          name + ': layout switch lost the protected remove form');
        const preference = (await page.context().cookies(base))
          .filter(cookie => cookie.name === 'tor-ui-library-v1');
        assert(preference.length === 1 && preference[0].value === mode &&
          preference[0].httpOnly === true,
        name + ': invalid or non-HttpOnly layout preference');
        const widths = await page.evaluate(() => ({
          document: document.documentElement.scrollWidth,
          viewport: document.documentElement.clientWidth
        }));
        assert(widths.document <= widths.viewport + 1,
          name + ': library layout horizontal overflow ' + mode);
        await reviewPrivateMatrix(page, { surface: 'library', variant: mode, width, out,
          check: async (label, size) => {
            const sidebar = await page.locator('.library-v10__sidebar').boundingBox();
            const results = await page.locator('.library-v10__main').boundingBox();
            assert(sidebar && results, label + ': library layout missing');
            assert(size > 800 ? sidebar.x + sidebar.width <= results.x + 1 :
              sidebar.y + sidebar.height <= results.y + 1, label + ': navigation overlaps results');
            assert(await filterPanel.getAttribute('open') === null,
              label + ': default filters must remain collapsed');
            const first = await shelfCard.boundingBox();
            assert(first && (size > 390 || first.y < height - 20),
              label + ': first saved card below viewport');
            await filterSummary.click();
            try {
              assert(await filterPanel.getAttribute('open') !== null &&
                await shelfFilters.isVisible(), label + ': expanded filters missing');
              const filterGeometry = await shelfFilters.evaluate(form => {
                const bounds = node => {
                  const { left, right, bottom } = node.getBoundingClientRect();
                  return { left, right, bottom };
                };
                return {
                  box: bounds(form),
                  fields: ['shelf_q', 'shelf_state', 'shelf_age', 'shelf_sort']
                    .map(key => bounds(form.elements.namedItem(key))),
                  columns: getComputedStyle(form).gridTemplateColumns.split(/\s+/).length
                };
              });
              assert(filterGeometry.columns === 2, label + ': filter grid must keep two columns');
              const fields = filterGeometry.fields;
              for (const [left, right] of [[fields[0], fields[1]], [fields[2], fields[3]]]) {
                assert(left.right <= right.left + 1 &&
                  Math.abs(left.bottom - right.bottom) <= 1 &&
                  left.left >= filterGeometry.box.left - 1 &&
                  right.right <= filterGeometry.box.right + 1,
                  label + ': filter fields not aligned within the same row');
              }
              assert(await shelfFilters.getByRole('checkbox', { name: 'Только избранное' }).isVisible(),
                label + ': favorite filter missing');
              assert(await shelfFilters.getByRole('button', { name: 'Найти' }).isVisible() &&
                await shelfFilters.getByRole('link', { name: 'Сбросить' }).isVisible(),
                label + ': filter actions missing');
            } finally {
              if (await filterPanel.getAttribute('open') !== null) await filterSummary.click();
              await page.evaluate(() => {
                window.scrollTo({top: 0, left: 0, behavior: 'instant'});
                return new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
              });
            }
            assert(await filterPanel.getAttribute('open') === null,
              label + ': matrix must capture the default collapsed state');
            assert(await shelfCard.isVisible(), label + ': saved book disappeared');
            // Page-level overflow passes even when the title has only a
            // single glyph per line. Measure this known fixture in all 24 states.
            const cardLayout = await shelfCard.evaluate(card => {
              const bounds = selector => card.querySelector(selector).getBoundingClientRect();
              const title = bounds('h3');
              const cover = bounds('.library-book-art');
              const body = bounds('.library-shelf-card__body');
              const action = bounds(':scope > form');
              return {
                titleWidth: title.width,
                lines: title.height / parseFloat(getComputedStyle(card.querySelector('h3')).lineHeight),
                besideCover: body.left >= cover.right - 1 && body.top < cover.bottom,
                actionBelow: action.top >= body.bottom - 1
              };
            });
            assert(cardLayout.titleWidth >= 120 && cardLayout.lines <= 4.1,
              label + ': unreadable title ' + JSON.stringify(cardLayout));
            assert((size > 360 && mode !== 'compact') || cardLayout.besideCover,
              label + ': title must share the cover row');
            assert(size > 360 || cardLayout.actionBelow,
              label + ': remove action must follow the book details');
            console.log('TOR_UI_SHELF ' + label + ' width=' + Math.floor(cardLayout.titleWidth) +
              ' lines=' + Math.round(cardLayout.lines) + ' below=' + cardLayout.actionBelow);
            assert(await page.locator('form[action="/me/library/1/remove"] input[name="csrf_token"]').count() === 1,
              label + ': protected remove form missing');
            assert(await layoutNav.locator('a[aria-current="true"]').count() === 1,
              label + ': selected layout missing');
          }
        });
      }
      await timedGoto(page, base + '/me/library?view=saved');
      assert((await page.locator('section.library-v2')
        .getAttribute('data-tor-library-layout')) === 'standard',
        name + ': library did not restore saved native layout');
      checkpoint = reportPhase('library_bookmark', name, checkpoint);
      const beforeRemoval = await page.request.get(base + '/api/v1/me/library');
      assert(beforeRemoval.status() === 200 &&
        (await beforeRemoval.json()).items.some(item => item.book_id === '1'),
        name + ': expected persisted bookmark before removal');
      const removal = page.waitForResponse(response =>
        response.url().endsWith('/me/library/1/remove') &&
        response.request().method() === 'POST');
      await page.getByRole('button', { name: 'Убрать из библиотеки' }).click();
      assert((await removal).status() === 303, name + ': removal POST did not redirect');
      await page.waitForURL('**/me/library');
      await openLibraryMenu();
      await libraryTabs.getByRole('link', { name: 'Сохранённые книги', exact: true }).click();
      await page.waitForURL('**/me/library?view=saved');
      assert(await page.locator('#saved-books').getByRole('heading', {
        name: 'Пока нет сохранённых книг', exact: true
      }).isVisible(), name + ': saved-tab empty state missing');
      assert(await page.locator('#saved-books .library-shelf-card').count() === 0,
        name + ': removed card still visible');
      const afterRemoval = await page.request.get(base + '/api/v1/me/library');
      assert(afterRemoval.status() === 200 &&
        !(await afterRemoval.json()).items.some(item => item.book_id === '1'),
        name + ': bookmark still exists in actor-scoped API after removal');
      // H-05/S006: an authenticated reader uses the existing PostgreSQL CAS
      // cursor through the public, themed chapter view. A guest has no token.
      await timedGoto(page, base + '/reader/101', { waitUntil: 'load' });
      const progressArticle = page.locator('[data-free-progress-chapter="101"]');
      assert(await progressArticle.count() === 1,
        name + ': authenticated free reader has no progress metadata');
      assert((await progressArticle.getAttribute('data-free-progress-csrf') || '').length === 43,
        name + ': missing server-origin CSRF token');
      await page.waitForFunction(() =>
        document.querySelector('[data-free-progress-chapter]')?.dataset.freeProgressReady === '1');
      // Merely opening a chapter and leaving must NOT create ChapterStarted.
      await timedGoto(page, base + '/books/1', { waitUntil: 'load' });
      const unopened = await page.request.get(base +
        '/api/v1/me/progress/free?chapter_id=101');
      const untouched = await unopened.json();
      assert(unopened.status() === 200 && untouched.revision === 0 &&
        untouched.block_id === null,
        name + ': GET/pagehide created progress without reading');
      await timedGoto(page, base + '/reader/101', { waitUntil: 'load' });
      await page.waitForFunction(() =>
        document.querySelector('[data-free-progress-chapter]')?.dataset.freeProgressReady === '1');
      const progressPost = page.waitForResponse(response =>
        response.url().endsWith('/api/v1/me/progress/free') &&
        response.request().method() === 'PUT', { timeout: 12000 });
      await page.evaluate(() =>
        window.scrollTo(0, document.documentElement.scrollHeight));
      const firstSaved = await progressPost;
      assert(firstSaved.status() === 200,
        name + ': free chapter auto-save failed HTTP ' + firstSaved.status());
      const sent = firstSaved.request().postDataJSON();
      const sourceBlocks = (await progressArticle.getAttribute('data-free-progress-blocks'))
        .split(',').map(part => Number(part.split(':')[1]));
      assert(sent.block_id >= 1 && sent.block_id <= sourceBlocks.length &&
        sent.char_offset < sourceBlocks[sent.block_id - 1],
        name + ': scroll must never silently mark chapter complete');
      const storedState = await page.request.get(base +
        '/api/v1/me/progress/free?chapter_id=101');
      assert(storedState.status() === 200,
        name + ': cannot read actor-scoped saved progress');
      const cursor = await storedState.json();
      assert(cursor.block_id === sent.block_id &&
        cursor.char_offset === sent.char_offset && cursor.revision > 0,
        name + ': PostgreSQL cursor does not match auto-save');
      await timedReload(page, { waitUntil: 'load' });
      await page.waitForFunction(() => {
        const article = document.querySelector('[data-free-progress-chapter]');
        return article && (article.dataset.freeProgressRestored === '1' ||
          window.scrollY > 0);
      });
      const secondTab = await page.context().newPage();
      await secondTab.goto(base + '/reader/101', { waitUntil: 'load' });
      await secondTab.waitForFunction(() =>
        document.querySelector('[data-free-progress-chapter]')?.dataset.freeProgressRestored === '1');
      assert(await secondTab.evaluate(() => window.scrollY > 0),
        name + ': second browser tab did not restore PostgreSQL cursor');
      await secondTab.close();
      await inspect(page, name, 'free-resume');
      checkpoint = reportPhase('reader_resume', name, checkpoint);
      // S047: a selected excerpt on the public themed page must bind to the
      // exact current ChapterVersion and canonical UTF-16 block, not free text.
      const selectIssueQuote = async () => page.evaluate(() => {
        const span = [...document.querySelectorAll(
          '[data-free-progress-chapter] span[data-md-start]'
        )].find(node => node.firstChild?.nodeType === Node.TEXT_NODE &&
          node.firstChild.textContent.includes('Первая строка'));
        if (!span) throw new Error('S047 public selected source span unavailable');
        const node = span.firstChild;
        const offset = node.textContent.indexOf('Первая');
        const range = document.createRange();
        range.setStart(node, offset);
        range.setEnd(node, offset + 6);
        const selection = window.getSelection();
        selection.removeAllRanges();
        selection.addRange(range);
        document.dispatchEvent(new Event('selectionchange'));
        return selection.toString();
      });
      const selectedQuote = await selectIssueQuote();
      assert(await page.locator('[data-free-issue-form]').isVisible(),
        name + ': exact selection should open the issue form');
      assert(await page.locator('[data-free-issue-quote]').inputValue() === selectedQuote,
        name + ': S047 selected quotation does not match browser text');
      assert(await page.locator('[data-free-issue-block]').inputValue() === '1',
        name + ': S047 incorrect canonical source block');
      const publicIssuePost = page.waitForResponse(response =>
        response.url().endsWith('/read/101/text-issues') &&
        response.request().method() === 'POST');
      await page.locator('[data-free-issue-suggestion]').fill('Верная строка');
      await page.locator('[data-free-issue-submit]').click();
      assert((await publicIssuePost).status() === 303,
        name + ': public reader report rejected by trusted E-12 handler');
      await page.waitForURL(/\/reader\/101\?issue=sent#text-issues$/);
      assert(await page.locator('[data-free-issues] .reader-issues__feedback')
        .getByText('Сообщение об ошибке отправлено автору.').isVisible(),
        name + ': report confirmation failed to return to modern public reader');
      // A replay from the same author+quote+suggestion must not create a second issue.
      await selectIssueQuote();
      await page.locator('[data-free-issue-suggestion]').fill('Верная строка');
      await page.locator('[data-free-issue-submit]').click();
      await page.waitForURL(/\/reader\/101\?issue=repeat#text-issues$/);
      assert(await page.locator('[data-free-issues] .reader-issues__feedback')
        .getByText('Такое сообщение уже было отправлено автору.').isVisible(),
        name + ': repeated report was not deduplicated');
      // E/S011: no book-level comments are recycled as chapter comments.
      // The selected quotation must have the immutable edition's UTF-16
      // offset; submission and replies use real PostgreSQL + the same CSRF.
      const chapterComments = page.locator('[data-chapter-comments]');
      const commentField = chapterComments.locator('.reader-comment-compose textarea');
      const commentSubmit = chapterComments.locator('.reader-comment-compose button[type=submit]');
      assert(await commentField.isVisible() && await commentSubmit.isHidden(),
        name + ': compact comment field must be visible without an extra disclosure');
      assert(await chapterComments.locator('.reader-comment-compose summary').count() === 0);
      await commentField.click();
      assert(await commentSubmit.isVisible(), name + ': comment field did not activate directly');
      assert(await chapterComments.count() === 1 &&
        await chapterComments.locator('[data-chapter-comment-form]').count() >= 1,
        name + ': signed free reader missing chapter discussion form');
      assert((await chapterComments.getAttribute('data-reader-comment-blocks') || '')
        .startsWith('0:'), name + ': missing canonical source offset map');
      await selectIssueQuote();
      assert(await chapterComments.locator('[data-chapter-comment-block]').inputValue() === '1' &&
        await chapterComments.locator('[data-chapter-comment-block]').getAttribute('name') === 'anchor_block',
        name + ': selected quote did not bind to E-01 canonical chapter anchor');
      const rootCommentBody = 'Сценарий ' + name + ': текст <script> ||секрет автора||';
      await chapterComments.locator('textarea[name="body"]').first().fill(rootCommentBody);
      const commentPost = page.waitForResponse(response =>
        response.url().endsWith('/reader/101/comments') &&
        response.request().method() === 'POST');
      await chapterComments.getByRole('button', { name: 'Отправить комментарий' }).click();
      const commentReply = await commentPost;
      assert(commentReply.status() === 303,
        name + ': real S011 chapter POST failed ' + commentReply.status());
      const postedForm = commentReply.request().postData();
      assert(postedForm.includes('anchor_block=1') && postedForm.includes('anchor_quote='),
        name + ': source-bound chapter comment was sent without its anchor');
      await page.waitForURL(/\/reader\/101\?comment=sent#chapter-comments$/);
      assert(await chapterComments.getByText('Комментарий опубликован.').isVisible(),
        name + ': S011 chapter submission did not return to public reader');
      assert(await chapterComments.locator('.comment-card').filter({ hasText: 'Сценарий ' + name }).count() >= 1,
        name + ': new chapter comment missing after redirect');
      assert((await chapterComments.locator('.comment-card').first().innerHTML()).includes('&lt;script&gt;'),
        name + ': comment body was not escaped');
      assert(await chapterComments.locator('.comment-spoiler').count() >= 1,
        name + ': chapter comment spoilers not masked');
      assert(await chapterComments.locator('[data-chapter-comment-goto]').count() >= 1,
        name + ': text-bound comment lacks source navigation');
      await chapterComments.locator('[data-chapter-comment-goto]').first().click();
      assert(await page.locator('span.reader-chapter-comments__source-highlight').count() > 0,
        name + ': click to UTF-16 source fragment failed');
      // Same command key+payload must not produce another row. Different
      // version, quote and paid target must be denied without leaking text.
      const sameOriginHeaders = {
        Origin: base, 'Content-Type': 'application/x-www-form-urlencoded'
      };
      const replay = await page.request.post(base + '/reader/101/comments', {
        data: postedForm, headers: sameOriginHeaders, maxRedirects: 0
      });
      assert(replay.status() === 303 &&
        (replay.headers().location || '').includes('comment=repeat'),
        name + ': chapter comment replay was not idempotent');
      const wrongQuote = new URLSearchParams(postedForm);
      wrongQuote.set('command_key', 'z'.repeat(43));
      wrongQuote.set('anchor_quote', 'несуществующая цитата');
      const rejectedQuote = await page.request.post(base + '/reader/101/comments', {
        data: wrongQuote.toString(), headers: sameOriginHeaders, maxRedirects: 0
      });
      assert(rejectedQuote.status() === 422,
        name + ': fabricated quote reached canonical chapter storage');
      const wrongVersion = new URLSearchParams(postedForm);
      wrongVersion.set('version_id', '99999999');
      const rejectedVersion = await page.request.post(base + '/reader/101/comments', {
        data: wrongVersion.toString(), headers: sameOriginHeaders, maxRedirects: 0
      });
      assert(rejectedVersion.status() === 404,
        name + ': wrong chapter edition accepted for discussion');
      const rejectedPaid = await page.request.post(base + '/reader/103/comments', {
        data: postedForm, headers: sameOriginHeaders, maxRedirects: 0
      });
      assert(rejectedPaid.status() === 404,
        name + ': paid chapter comment accepted from public free endpoint');
      const rejectedOrigin = await page.request.post(base + '/reader/101/comments', {
        data: postedForm,
        headers: { Origin: 'https://evil.invalid',
          'Content-Type': 'application/x-www-form-urlencoded' },
        maxRedirects: 0
      });
      assert(rejectedOrigin.status() === 403,
        name + ': cross-origin chapter comment forgery not blocked');
      const replyDetails = chapterComments.locator('.comment-reply').first();
      await replyDetails.locator('summary').click();
      await replyDetails.locator('textarea[name="body"]').fill('Ответ ' + name);
      const replyPost = page.waitForResponse(response =>
        response.url().endsWith('/reader/101/comments') &&
        response.request().method() === 'POST');
      await replyDetails.getByRole('button', { name: 'Отправить ответ' }).click();
      assert((await replyPost).status() === 303,
        name + ': same-edition comment reply rejected');
      await page.waitForURL(/\/reader\/101\?comment=sent#chapter-comments$/);
      assert(await chapterComments.getByText('Ответ ' + name, { exact: true }).count() === 1,
        name + ': chapter reply not visible after posting');
      await inspect(page, name, 'chapter-discussion');
      checkpoint = reportPhase('chapter_discussion', name, checkpoint);
      // Real browser: server-rendered chapter, CSRF POST, private library resume.
      await timedGoto(page, base + '/read/101');
      assert(await page.getByRole('heading', { name: 'Начало истории' }).isVisible(), name + ': private reader heading missing');
      const manual = page.locator('[data-reader-bookmark]');
      assert(await manual.count() === 1 && await manual.isHidden() &&
        await page.locator('.chapter-content .reader-save-button').count() === 0,
        name + ': repeated or visible manual bookmark');
      await page.waitForFunction(() =>
        document.querySelector('[data-free-piece-offsets]')?.dataset.freeProgressReady === '1');
      const manifest = page.locator('[data-free-piece-offsets]');
      assert(await manifest.getAttribute('data-free-progress-blocks') === sourceBlocks.map(
        (length, i) => sourceBlocks.slice(0, i).reduce((sum, n) => sum + n + 2, 0) + ':' + length
      ).join(','), name + ': private and public reader disagree on source blocks');
      assert(await chapterComments.locator('.comment-card').filter({ hasText: 'Сценарий ' + name }).count() >= 1,
        name + ': /read must show the exact free edition discussion');
      assert(await chapterComments.locator('.reader-comment-compose textarea').isVisible() &&
        await chapterComments.locator('.reader-comment-compose button[type=submit]').isHidden(),
        name + ': account comments must offer one compact input');
      if (width === 1440) await require('./reader_surface_contract.cjs')(page, 'account');
      await inspect(page, name, 'private-reader');
      await reviewPrivateMatrix(page, { surface: 'reader', variant: 'private-free', width, out,
        check: async label => {
          assert(await page.getByRole('heading', { name: 'Начало истории' }).isVisible(),
            label + ': private chapter heading missing');
          assert(await manual.count() === 1 && await manual.isHidden(),
            label + ': manual bookmark intrudes on the text');
          await assertPrivateReaderPresentation(page, label);
        }
      });
      const beforeThanks = page.url();
      const thanks = page.locator('.reader-page__thanks');
      await thanks.getByRole('button', { name: 'Спасибо', exact: true }).click();
      await thanks.locator('[role=status]').filter({hasText: /Спасибо отправлено|Вы уже поблагодарили/}).waitFor();
      assert(page.url() === beforeThanks && await thanks.locator('button').count() === 0,
        name + ': thanks must stay on the chapter and prevent duplicate submission');
      await manifest.press('Enter');
      await manual.waitFor({state:'visible'});
      await page.keyboard.press('Escape');
      assert(await manual.isHidden(), name + ': bookmark did not close on Escape');
      await page.locator('#p-1 .reader-piece__text').click();
      assert(await manual.locator('[name=block_index]').inputValue() === '1', name + ': wrong place');
      await page.getByRole('button', { name: 'Сохранить место здесь' }).click();
      await page.waitForURL('**/read/101#p-1');
      await timedGoto(page, base + '/me/library');
      assert(await page.locator('#continue-reading').getByRole('link', { name: 'Продолжить', exact: true }).isVisible(), name + ': resume card missing');
      assert(await page.getByText('Фрагмент 1').isVisible(), name + ': saved anchor missing');
      // The fixture has no published cover slot: the server must not render an image.
      assert(await page.locator('.library-reading-card .library-book-art img').count() === 0,
        name + ': missing public cover slot must not emit a broken image');
      assert(await page.locator('.library-reading-card .library-book-art__glyph').count() === 1,
        name + ': missing cover must preserve the illustrated fallback');
      await inspect(page, name, 'library-saved');

      // A populated reading card (not an empty library or saved-book tile)
      // must stack its cover, metadata and action inside the card at all
      // four widths. The old mobile row flex-basis became a height in cards.
      const resumeLink = page.locator('#continue-reading')
        .getByRole('link', { name: 'Продолжить', exact: true });
      const resumeHref = await resumeLink.getAttribute('href');
      const resumeLayouts = page.getByRole('navigation', { name: 'Вид личной библиотеки' });
      await resumeLayouts.getByRole('link', { name: 'Карточки', exact: true }).click();
      await page.waitForURL(url => url.searchParams.get('layout') === 'cards');
      assert(await page.locator('section.library-v2').getAttribute('data-tor-library-layout') === 'cards',
        name + ': populated reading cards layout not selected');
      assert(await resumeLink.getAttribute('href') === resumeHref,
        name + ': cards layout changed the saved reading target');
      await reviewPrivateMatrix(page, { surface: 'library-resume', variant: 'cards', width, out,
        check: async label => {
          assert(await page.locator('#continue-reading .library-reading-card').count() === 1,
            label + ': expected populated reading card');
          const geometry = await page.locator('#continue-reading .library-reading-card').evaluate(card => {
            const rect = node => {
              const { left, right, top, bottom, width, height } = node.getBoundingClientRect();
              return { left, right, top, bottom, width, height };
            };
            const cover = card.querySelector('.library-book-art');
            const copy = card.querySelector('.library-reading-card__copy');
            const action = card.querySelector(':scope > a.button');
            const style = getComputedStyle(card);
            return {
              card: rect(card), cover: rect(cover), copy: rect(copy), action: rect(action),
              direction: style.flexDirection, wrap: style.flexWrap,
              actionBasis: getComputedStyle(action).flexBasis,
              scrollWidth: card.scrollWidth, clientWidth: card.clientWidth
            };
          });
          const { card, cover, copy, action } = geometry;
          const inside = child => child.left >= card.left - 1 && child.right <= card.right + 1 &&
            child.top >= card.top - 1 && child.bottom <= card.bottom + 1;
          assert(geometry.direction === 'column' && geometry.wrap === 'nowrap' &&
            geometry.actionBasis === 'auto' &&
            inside(cover) && inside(copy) && inside(action) &&
            cover.bottom <= copy.top + 1 && copy.bottom <= action.top + 1 &&
            action.height >= 44 && action.height <= 80 &&
            geometry.scrollWidth <= geometry.clientWidth + 1,
            label + ': broken reading card geometry ' + JSON.stringify(geometry));
        }
      });
      await resumeLayouts.getByRole('link', { name: 'Обычный', exact: true }).click();
      await page.waitForURL(url => url.searchParams.get('layout') === 'standard');
      assert(await resumeLink.getAttribute('href') === resumeHref,
        name + ': restoring layout changed the saved reading target');
      checkpoint = reportPhase('private_library', name, checkpoint);
      await page.locator('#continue-reading').getByRole('link', { name: 'Продолжить', exact: true }).click();
      await page.waitForURL('**/read/101#p-1');
      assert(await page.locator('#p-1:target').count() === 1 && await page.locator('.reader-resume__link').count() === 0, name + ': resume target missing');

      // F-05: real browser, no script required in the reader itself.
      // Saving an ordinary paragraph must not mint a completion or a ranking.
      await timedGoto(page, base + '/me/rankings');
      assert(await page.getByText('Пока нет книг для сравнения').isVisible(),
        name + ': saved position incorrectly counted as completed chapter');
      await timedGoto(page, base + '/read/101');
      await page.locator('[data-free-progress-ready="1"]').waitFor();
      const bottomNext = page.locator('[data-reader-nav="bottom"] a[rel="next"]');
      const topNext = page.locator('[data-reader-nav="top"] a[rel="next"]');
      const nextHref = await bottomNext.getAttribute('href');
      assert(nextHref && await topNext.getAttribute('href') === nextHref);
      assert(await page.locator('form[action="/read/101/complete"]').count() === 1);
      assert(await page.locator('.reader-complete form').isHidden());
      await inspect(page, name, 'complete-action');
      let posts = 0;
      const isCompletion = r => r.url().endsWith('/read/101/complete') && r.method() === 'POST';
      page.on('request', r => { if (isCompletion(r)) posts++; });
      // Keep the paid neighbour out of this free-account test.
      const target = new URL(nextHref, base).href;
      const stopAtBoundary = route => route.fulfill({ status: 204 });
      await page.route(target, stopAtBoundary);
      await Promise.all([page.waitForRequest(target), topNext.click()]);
      await bottomNext.scrollIntoViewIfNeeded();
      assert(posts === 0, 'top link or scroll confirmed a read');
      await page.route('**/read/101/complete', route => route.abort(), {times: 1});
      await bottomNext.click();
      await page.locator('[data-free-progress-notice]').filter({hasText:'Не удалось подтвердить прочтение'}).waitFor();
      assert(posts === 1, 'failed completion sent unexpected requests');
      assert(new URL(page.url()).pathname === '/read/101', 'failed completion left the chapter');
      await timedGoto(page, base + '/read/101');
      await page.locator('[data-free-progress-ready="1"]').waitFor();
      const completionPost = page.waitForResponse(r => isCompletion(r.request()));
      const nextRequest = page.waitForRequest(target);
      await bottomNext.click();
      assert((await completionPost).status() === 204, 'completion did not succeed');
      await nextRequest;
      assert(posts === 2, 'successful click issued duplicate requests');
      await page.unroute(target, stopAtBoundary);
      await timedGoto(page, base + '/read/101');
      assert(await page.getByText('Глава уже отмечена прочитанной').isVisible(),
        name + ': completed reading must return to the same chapter');
      // Rankings are still available, but completion must not force the
      // reader away from the newly available continuation action.
      const rankLink = page.getByRole('link', { name: 'Мои рейтинги' });
      assert(await rankLink.isVisible(), name + ': explicit ranking link missing');
      await rankLink.click();
      await page.waitForURL('**/me/rankings');
      assert(await page.getByRole('heading', { name: 'Мои книги' }).isVisible(),
        name + ': trusted completion was not immediately added to personal ranking');
      assert(await page.locator('.ranking-books .ranking-book').count() === 1,
        name + ': exactly one verified book should be ranked');
      assert(await page.locator('.ranking-book__place').innerText() === 'Место 1',
        name + ': verified first book must occupy first rank');
      await inspect(page, name, 'completed-ranking');
      checkpoint = reportPhase('completion_ranking', name, checkpoint);
      await timedGoto(page, base + '/read/101');
      assert(await page.getByText('Глава уже отмечена прочитанной').isVisible(),
        name + ': durable completed state missing after reload');
      assert(await page.getByRole('button', { name: 'Глава прочитана' }).count() === 0,
        name + ': repeat completion action must be hidden');

      await require('./enot_reader_audit.cjs')(page.context(), base, out, name, width, height);
      await require('./enot_private_fixture_audit.cjs')(page.context(), base, out, name, width, height);
      for (const denied of ['/read/102', '/read/103', '/read/104', '/read/105']) {
        const response = await timedGoto(page, base + denied);
        assert(response && response.status() === 404, name + ': private denied ' + denied);
      }
      await page.emulateMedia({ colorScheme: 'dark' });
      await chooseSiteTheme(page, base, 'light');
      await timedGoto(page, base + '/me');
      assert(await page.locator('.account-sidebar form[action="/logout"]').count() === 0,
        name + ': logout must not appear beside account section navigation');
      await page.locator('.site-account-menu__trigger').click();
      const logoutForm = page.locator('#tor-account-menu form[action="/logout"]');
      assert(await logoutForm.locator('input[name="csrf_token"]').count() === 1,
        name + ': header logout must retain CSRF');
      await logoutForm.getByRole('button', { name: 'Выйти', exact: true }).click();
      await page.waitForURL('**/login');
      await assertSiteTheme(page, 'light', name + ': logout/login page');
      await page.getByLabel('Электронная почта').fill('visual.' + name + '@example.test');
      await page.getByLabel('Пароль').fill('TestPassphrase2026');
      assert(await page.locator('.auth-card--newboo .auth-panda__svg').isVisible(),
        name + ': original NEwBOO panda missing on login');
      await inspect(page, name, 'login');
      await page.getByRole('button', { name: 'Войти', exact: true }).click();
      await page.waitForURL('**/me');
      assert(await profileName.innerText() === generatedName,
        name + ': login did not restore session identity');
      await assertSiteTheme(page, 'light', name + ': signed in again');
      await chooseSiteTheme(page, base, 'system');
      await page.emulateMedia({ colorScheme: 'light' });
      // Same address as an existing account: a proper styled 409 page, never raw text.
      await timedGoto(page, base + '/register');
      await page.getByLabel('Электронная почта').fill('visual.' + name + '@example.test');
      await page.getByLabel('Пароль (8–128 символов)').fill('TestPassphrase2026');
      await page.getByLabel('Повторите пароль', { exact: true }).fill(await page.getByLabel('Пароль (8–128 символов)', { exact: true }).inputValue());
      const duplicatePost = page.waitForResponse(response =>
        response.url().endsWith('/register') && response.request().method() === 'POST'
      );
      await page.getByRole('button', { name: 'Создать учётную запись' }).click();
      const conflict = await duplicatePost;
      assert(conflict.status() === 409, name + ': duplicate account status changed');
      assert(await page.getByRole('heading', { name: 'Не удалось завершить регистрацию' }).isVisible(),
        name + ': styled registration error heading missing');
      assert(await page.getByRole('link', { name: 'Повторить регистрацию' }).isVisible(),
        name + ': retry registration action absent');
      assert(await page.locator('.account-error__actions').getByRole('link', { name: 'Войти', exact: true }).isVisible(),
        name + ': login action absent');
      await inspect(page, name, 'registration-error');
      await page.emulateMedia({ colorScheme: 'dark' });
      const errorStyle = await page.locator('.account-error__card')
        .evaluate(node => ({
          background: getComputedStyle(node).backgroundColor,
          text: getComputedStyle(node).color
        }));
      assert(errorStyle.background === 'rgb(17, 24, 39)',
        name + ': registration error remains white in dark mode');
      assert(errorStyle.text === 'rgb(248, 250, 252)',
        name + ': registration error has unreadable foreground in dark mode');
      await inspect(page, name + '-dark', 'registration-error');
      await context.close();
      reportPhase('login_and_errors', name, checkpoint);
    }
    const spoilersStarted = performance.now();
    await require('./comment_spoilers_browser.cjs')(browser, base, out);
    reportPhase('comment_spoilers', 'all', spoilersStarted);
    // The mail and support suites use distinct accounts, browser contexts and
    // screenshot paths. Run the complete journeys concurrently while keeping
    // all assertions and DB fixtures intact. Wait for both suites to settle
    // before closing their shared Chromium, even when one suite fails.
    const auxiliary = [
      ['mail_browser', './mail_browser_pg.cjs'],
      ['support_browser', './support_browser_pg.cjs'],
    ];
    const auxiliaryStarted = performance.now();
    const results = await Promise.allSettled(auxiliary.map(async ([name, modulePath]) => {
      const started = performance.now();
      try {
        await require(modulePath)(browser, base, out);
      } finally {
        reportPhase(name, 'all', started);
      }
    }));
    reportPhase('auxiliary_parallel_total', 'all', auxiliaryStarted);
    const failures = results.filter(result => result.status === 'rejected');
    if (failures.length) {
      throw new AggregateError(failures.map(result => result.reason),
        'Mail/support browser acceptance failed');
    }
    console.log('TOR PG reader+auth browser PASS: 2 viewports, localized validation, full error pages, clean profile and real DB');
  } finally {
    const closeStarted = performance.now();
    await browser.close();
    reportPhase('chromium_close', 'all', closeStarted);
    reportIoTotals();
    reportPhase('total', 'all', suiteStarted);
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
