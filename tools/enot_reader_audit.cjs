'use strict';
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// ENOT-00 diagnostic capture only: reuse the already authenticated disposable
// reader-browser fixture. No forms, credentials, role changes or production URLs.
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const { reviewPrivateMatrix } = require('./ui_private_matrix.cjs');
const { assertStyledPostForms } = require('./enot_form_roles.cjs');
const readerTargets = [
  [
    "/collections",
    "/collections"
  ],
  [
    "/personal-books",
    "/personal-books"
  ],
  [
    "/personal-books/new",
    "/personal-books/new"
  ],
  [
    "/me/finance",
    "/me/finance"
  ],
  [
    "/me/comment-appeals",
    "/me/comment-appeals"
  ],
  [
    "/me/free-comment-appeals",
    "/me/free-comment-appeals"
  ],
  [
    "/me/paid-comment-appeals",
    "/me/paid-comment-appeals"
  ],
  [
    "/me/stats/continuations",
    "/me/stats/continuations"
  ],
  [
    "/mail",
    "/mail"
  ],
  [
    "/mail/groups",
    "/mail/groups"
  ],
  [
    "/mail/group-invitations",
    "/mail/group-invitations"
  ],
  [
    "/mail/group-transfers",
    "/mail/group-transfers"
  ],
  [
    "/me/notification-settings",
    "/me/notification-settings"
  ],
  [
    "/me/settings/password",
    "/me/settings/password"
  ],
  [
    "/me/layers",
    "/me/layers"
  ],
  [
    "/me/layers/new",
    "/me/layers/new"
  ],
  [
    "/me/library/layers",
    "/me/library/layers"
  ],
  [
    "/me/purchases",
    "/me/purchases"
  ],
  [
    "/me/refunds/swap",
    "/me/refunds/swap"
  ],
  [
    "/library/shared",
    "/library/shared"
  ],
  [
    "/me/library/add/{id}",
    "/me/library/add/1"
  ],
  [
    "/me/library/{id}/saved",
    "/me/library/1/saved"
  ]
];

// All seven implemented personal-book routes already use this disposable
// fixture. Extend their current captures in place, not via a second journey.
const personalMatrices = new Map([
  ['/personal-books', 'list'],
  ['/personal-books/new', 'new-book'],
  ['/personal-books/{id}', 'detail'],
  ['/personal-books/{id}/edit', 'edit-book'],
  ['/personal-books/{id}/chapters/new', 'new-chapter'],
  ['/personal-books/{id}/chapters/{chapter_id}', 'read-chapter'],
  ['/personal-books/{id}/chapters/{chapter_id}/edit', 'edit-chapter'],
]);

const requiredLayouts = new Map([
  ['private-reader-fixture /personal-books/{id}/chapters/{chapter_id}', 'chapter'],
  ['existing-author /me/books/{id}/recommendations', 'recommendations'],
  ['existing-author /me/books/{id}/settings/titles', 'book-titles'],
  ['existing-author /me/books/{id}/preview', 'mail-preview'],
  ['existing-author /me/layers/{layer_id}/sales', 'layer-sales'],
  ['existing-reader /me/stats/continuations', 'continuations'],
  ['existing-author /books/{id}/stats', 'stats'],
  ['existing-author /me/teams/{id}/analytics', 'analytics'],
  ['existing-admin /odmen/system-mail', 'system-mail'],
  ['existing-reader /me/notification-settings', 'notification-settings'],
  ['existing-reader /books/{id}/report', 'book-report'],
  ['existing-reader /mail/groups/{id}/invite', 'group-invite'],
  ['existing-author /me/books/{id}/settings/related', 'related-books'],
  ['existing-reader /me/comment-appeals', 'review-queue'],
  ['existing-reader /me/free-comment-appeals', 'review-queue'],
  ['existing-reader /me/paid-comment-appeals', 'review-queue'],
  ['existing-admin /odmen/book-reports', 'review-queue'],
  ['existing-admin /odmen/book-comment-appeals', 'review-queue'],
  ['existing-admin /odmen/free-comment-reports', 'review-queue'],
  ['existing-admin /odmen/free-comment-appeals', 'review-queue'],
  ['existing-admin /odmen/paid-comment-reports', 'review-queue'],
  ['existing-admin /odmen/paid-comment-appeals', 'review-queue'],
  ['existing-admin /odmen/recommendation-reports', 'review-queue'],
  ['existing-moderator /moderation/books/control', 'moderation-control'],
  ['existing-moderator /moderation/books/reviews', 'moderation-reviews'],
  ['existing-moderator /moderation/books/{id}/cover-history', 'moderation-cover-history'],
  ['existing-reader /mail/group-invitations', 'group-invitations'],
  ['existing-reader /mail/group-transfers', 'group-transfers'],
]);

async function checkNotificationChoices(page, label) {
  const form = page.locator('main form[action="/me/notification-settings"]');
  assert.equal(await form.count(), 1, label + ': delivery preference form');
  assert.equal(await form.locator('input[type="hidden"][name="csrf_token"]').count(), 1);
  const choices = form.locator('.notification-delivery-choices > label');
  assert.equal(await choices.count(), 4);
  const geometry = await choices.evaluateAll(labels => {
    const fieldset = labels[0].parentElement.getBoundingClientRect();
    const rows = labels.map(label => {
      const radio = label.querySelector('input[type="radio"]');
      const text = label.querySelector('span');
      if (!radio || !text) return false;
      const l = label.getBoundingClientRect(), r = radio.getBoundingClientRect();
      const t = text.getBoundingClientRect();
      return l.height >= 44 && r.width >= 16 && r.width <= 22 &&
        r.height >= 16 && r.height <= 22 && r.left >= l.left - 1 &&
        r.right + 4 <= t.left && t.right <= l.right + 1 &&
        Math.abs((r.top + r.bottom) / 2 - (t.top + t.bottom) / 2) <= 2 &&
        l.left >= fieldset.left - 1 && l.right <= fieldset.right + 1;
    });
    return { fitted: rows.every(Boolean), height: fieldset.height };
  });
  assert.ok(geometry.fitted && geometry.height <= 270,
    label + ': native choice geometry ' + JSON.stringify(geometry));
  const radios = form.locator('input[type="radio"][name="delivery_mode"]');
  assert.deepEqual(await radios.evaluateAll(nodes => nodes.map(n => n.value)),
    ['immediate', 'smart_time', 'daily_digest', 'disabled']);
  assert.equal(await form.locator('input[type="radio"]:checked').count(), 1);
}

async function checkLayout(page, kind, layout, width) {
  assert.equal(layout.viewport, width, kind + ': unexpected viewport');
  assert.ok(layout.scroll_width <= layout.viewport + 1,
    kind + ': page overflows ' + JSON.stringify(layout));
  const sharedForms = {
    'book-report': 'main form[method="post"][action$="/report"]',
    'group-invite': 'main form[method="post"][action*="/invite"]',
    'related-books': 'main form[method="post"][action*="/settings/related/"]',
  };
  if (Object.hasOwn(sharedForms, kind)) {
    await assertStyledPostForms(page, sharedForms[kind], kind + '-' + width);
    if (kind === 'group-invite') {
      assert.equal(await page.locator('main h1.ui-page-header__title').count(), 1);
      assert.equal(await page.locator('main .book-section-card form[action$="/invite"]').count(), 1);
    }
  } else if (kind === 'group-invitations' || kind === 'group-transfers') {
    assert.equal(await page.locator('main h1.ui-page-header__title').count(), 1);
    assert.equal(await page.locator('main .ui-page-header__actions a[href="/mail/groups"].ui-button').count(), 1);
    if (kind === 'group-invitations') {
      assert.ok(await page.locator('main .review-queue__empty, main .me-now-card').count() > 0);
    } else {
      const sections = page.locator('main .group-transfer-section');
      assert.equal(await sections.count(), 2);
      for (const section of await sections.all())
        assert.ok(await section.locator('.ui-empty-state, .me-now-card').count() > 0);
    }
  } else if (kind === 'moderation-reviews') {
    const active = page.locator('main .moderation-workspace :is(.moderation-queues,.mod-tools) a[aria-current="page"]');
    assert.equal(await active.count(), 1);
    assert.equal(await active.getAttribute('href'), '/moderation/books/reviews');
    assert.ok(await active.isVisible());
    assert.ok(await active.evaluate(link =>
      Boolean(link.compareDocumentPosition(document.querySelector('main .admin-report-filters')) &
        Node.DOCUMENT_POSITION_FOLLOWING)), 'review navigation must precede filters');
  } else if (kind === 'moderation-cover-history') {
    const form = page.locator('main .moderation-cover-withdraw');
    if (await form.count()) {
      const confirm = form.locator('input[type="checkbox"][name="confirmed"]');
      assert.equal(await confirm.count(), 1);
      assert.equal(await confirm.getAttribute('value'), 'yes');
      assert.notEqual(await confirm.getAttribute('required'), null);
      assert.ok(await confirm.evaluate(input => {
        const label = input.parentElement;
        const r = input.getBoundingClientRect();
        const text = label.querySelector('span').getBoundingClientRect();
        const box = label.getBoundingClientRect();
        return r.width >= 16 && r.width <= 22 && r.height >= 16 && r.height <= 22 &&
          r.right + 4 <= text.left && text.right <= box.right + 1 &&
          Math.abs((r.top + r.bottom) / 2 - (text.top + text.bottom) / 2) <= 2;
      }), 'native confirmation must sit next to its caption');
    } else {
      assert.ok(await page.getByText('Действующая обложка отсутствует.', {exact:true}).isVisible());
    }
  } else if (kind === 'review-queue') {
    const queue = page.locator('main .review-queue');
    assert.equal(await queue.count(), 1, 'shared review queue');
    assert.equal(await queue.locator('h1.ui-page-header__title').count(), 1);
    const entries = queue.locator('.review-queue__record, .review-queue__empty');
    assert.ok(await entries.count() > 0, 'review list or real empty state');
    assert.ok(await entries.evaluateAll(nodes => nodes.every(node => {
      const r = node.getBoundingClientRect();
      return r.width > 0 && r.left >= 0 && r.right <= document.documentElement.clientWidth + 1;
    })), 'review entries overflow');
    const forms = queue.locator('.review-queue__form');
    if (await forms.count()) await assertStyledPostForms(page, 'main .review-queue__form', kind + '-' + width);
    if (new URL(page.url()).pathname.startsWith('/me/')) {
      assert.equal(await queue.locator('nav[aria-label="Виды апелляций"] a').count(), 3);
      assert.equal(await queue.locator('nav[aria-label="Виды апелляций"] a[aria-current="page"]').count(), 1);
    }
  } else if (kind === 'moderation-control') {
    const records = page.locator('.moderation-control__record');
    if (await records.count()) {
      await assertStyledPostForms(page, '.moderation-control__record form', kind + '-' + width);
      assert.ok(await records.locator('.moderation-control__confirm input').evaluateAll(nodes =>
        nodes.every(node => {
          const r = node.getBoundingClientRect(), l = node.parentElement.getBoundingClientRect();
          return r.width >= 16 && r.width <= 22 && r.left >= l.left - 1 && r.right <= l.right + 1;
        })));
    }
  } else if (kind === 'chapter') {
    const wrap = await page.locator('pre.reader-piece__text').evaluate(node => {
      const style = getComputedStyle(node);
      return [style.whiteSpace, style.overflowWrap];
    });
    assert.deepEqual(wrap, ['pre-wrap', 'anywhere']);
  } else if (kind === 'book-titles') {
    const panel = page.locator('main .author-editor__panel');
    assert.match(await panel.locator('.author-editor__hint').innerText(), /независимо от языка перевода/);
    const form = panel.locator('form[method="post"][action$="/settings/titles"]');
    for (const field of ['title','original_title','alt_title_1','alt_title_2','alt_title_3',
      'csrf_token','expected_revision']) {
      assert.equal(await form.locator('input[name="' + field + '"]').count(), 1);
    }
    const back = page.getByRole('link', {name:'Свойства книги', exact:true});
    assert.equal(await back.getAttribute('href'), new URL(page.url()).pathname.replace(/\/titles$/, ''));
  } else if (kind === 'mail-preview') {
    const card = page.locator('main .mail-title-preview');
    assert.equal(await page.locator('main .mail-book-preview').count(), 0);
    assert.ok(await card.evaluate(node => {
      const rect = node.getBoundingClientRect();
      const bounds = node.parentElement.getBoundingClientRect();
      return rect.width <= 48 * parseFloat(getComputedStyle(document.documentElement).fontSize) + 1 &&
        Math.abs(rect.left + rect.right - bounds.left - bounds.right) <= 2;
    }), 'private title preview must stay centered within its own column');
    assert.equal(await card.locator('h1.ui-page-header__title').count(), 1);
    assert.equal(await card.locator('a.ui-button[href="/mail"]').count(), 1);
    assert.equal(await page.locator('main form, main a[href*="/chapters/"]').count(), 0);
  } else if (kind === 'illustrated') {
    const form = page.locator('main form[action$="/chapters/illustrated"]');
    assert.equal(await form.getAttribute('enctype'), 'multipart/form-data');
    assert.equal(await form.locator('input').first().getAttribute('name'), 'csrf_token');
    assert.equal(await form.locator('input[name="command_key"]').count(), 1);
    assert.equal(await form.locator('textarea[name="body"]').getAttribute('maxlength'), '49500');
    assert.equal(await form.locator('input[type="file"][name="illustration"][required]').count(), 1);
    assert.ok(await form.locator('button[type="submit"].ui-button').isVisible());
  } else if (kind === 'layer-sales') {
    assert.equal(await page.locator('main .ui-page-header--stackable a[href$="/books"]').count(), 1);
    assert.ok(await page.locator('main .ui-empty-state, main .package-sale__book').count() > 0);
  } else if (kind === 'continuations') {
    const report = page.locator('main .account-main.flow-reading-report');
    assert.equal(await report.locator('[data-metric]').count(), 4);
    if (await report.locator('table').count()) {
      const region = report.locator('.admin-table-scroll[role="region"][tabindex="0"]');
      assert.equal(await region.locator('th[scope="col"]').count(), 5);
      assert.ok(await region.locator('tbody tr').count() > 0);
      assert.equal(await region.evaluate(node => getComputedStyle(node).overflowX), 'auto');
    } else {
      assert.equal(await report.locator('.ui-empty-state').count(), 1);
      assert.equal(await report.locator('thead, .admin-table-scroll').count(), 0);
    }
  } else if (kind === 'recommendations') {
    assert.equal(await page.locator('main .author-editor__panel form[action$="/recommendations"]').count(), 1);
    const controls = page.locator('#rec-audience, #rec-related');
    assert.equal(await controls.count(), 2);
    for (const control of await controls.all()) {
      const rect = await control.boundingBox();
      assert.ok(rect && rect.width > 0 && rect.x >= 0 && rect.x + rect.width <= width + 1);
    }
  } else if (kind === 'notification-settings') {
    await checkNotificationChoices(page, kind + '-' + width);
    // Browser-local selection only: no form submission, mail or setting write.
    const radios = page.locator('main form[action="/me/notification-settings"] input[type="radio"]');
    const before = await radios.evaluateAll(nodes => nodes.findIndex(n => n.checked));
    assert.ok(before >= 0);
    await radios.nth(before).focus();
    await page.keyboard.press('ArrowDown');
    assert.ok(await radios.nth((before + 1) % 4).isChecked());
    await page.keyboard.press('ArrowUp');
    assert.ok(await radios.nth(before).isChecked());
    await radios.nth(before).evaluate(node => node.blur());
  } else if (kind === 'system-mail') {
    const forms = page.locator('main form[action^="/odmen/system-mail"]');
    assert.ok(await forms.count() >= 2, 'missing mail operator forms');
    for (const form of await forms.all()) {
      assert.equal(await form.locator('input[name="csrf_token"][type="hidden"]').count(), 1);
      const geometry = await form.evaluate(node => {
        const box = node.getBoundingClientRect();
        const controls = [...node.querySelectorAll('input:not([type="hidden"]):not([type="checkbox"]),button[type="submit"]')];
        return {
          grid: getComputedStyle(node).display === 'grid',
          controls: controls.length,
          fitted: controls.every(control => {
            const rect = control.getBoundingClientRect();
            const style = control.matches('button') ? 'ui-button' : 'ui-input';
            return control.classList.contains(style) && rect.height >= 36 &&
              rect.width > 0 && rect.left >= box.left - 1 && rect.right <= box.right + 1;
          }),
        };
      });
      assert.ok(geometry.grid && geometry.controls > 0 && geometry.fitted,
        'system mail form geometry: ' + JSON.stringify(geometry));
    }
  } else {
    const regions = page.locator('.audience-hours-scroll[role="region"][tabindex="0"][aria-label]');
    assert.equal(await regions.count(), kind === 'stats' ? 2 : 1);
    if (kind === 'analytics') {
      assert.deepEqual(await page.locator('select[name="period"] option').allTextContents(),
        ['7 дней', '30 дней', '90 дней']);
    }
    for (const region of await regions.all()) {
      if (width === 390) assert.ok(await page.locator('#report-scroll-help').isVisible());
      assert.ok(await region.evaluate(node => {
        node.focus({preventScroll:true});
        if (document.activeElement !== node || !node.querySelector('table th[scope="col"]')) return false;
        const label = node.querySelector('tbody th[scope="row"]');
        if (!label || getComputedStyle(label).position !== 'sticky') return false;
        if (node.scrollWidth <= node.clientWidth) return true;
        const left = label.getBoundingClientRect().left;
        node.scrollLeft = node.scrollWidth;
        const pinned = label.getBoundingClientRect();
        const final = label.parentElement.lastElementChild.getBoundingClientRect();
        const accessible = node.scrollLeft > 0 && getComputedStyle(node).overflowX === 'auto' &&
          Math.abs(pinned.left - left) <= 1 && final.left >= pinned.right - 1 &&
          final.right <= node.getBoundingClientRect().right + 1;
        node.scrollLeft = 0;
        return accessible;
      }), kind + ': inaccessible table');
    }
  }
  console.log('ENOT00_LAYOUT_OK', kind, width, layout.scroll_width);
}

// Both viewports share the router's single FLOW report permit. Serialize
// only the report GETs for the layout audit. Never retry a 503 or turn a
// failed navigation into success. Screenshots and other requests stay parallel.
let reportReady = Promise.resolve();
function navigateForLayout(page, url, kind) {
  const open = () => page.goto(url, {waitUntil:'load',timeout:4000});
  if (!['stats', 'analytics', 'continuations'].includes(kind)) return open();
  const response = reportReady.then(open);
  reportReady = response.then(() => undefined, () => undefined);
  return response;
}

module.exports = async function captureAudit(context, base, out, name, width, height,
    targets = readerTargets, fixture = 'existing-reader') {
  if (process.env.GITHUB_ACTIONS !== 'true') return;
  assert.ok(['http://127.0.0.1:3098','http://127.0.0.1:3108','http://127.0.0.1:3097'].includes(base));
  if (base === 'http://127.0.0.1:3097') assert.equal(fixture, 'existing-admin');
  assert.ok(['existing-reader','existing-author','existing-moderator','existing-admin',
    'existing-guest','private-reader-fixture'].includes(fixture));
  assert.match(name, /^(desktop|mobile)$/);
  assert.ok([390,1440].includes(width));
  const inventory = (await fs.readFile(path.join(__dirname,
    '../docs/ui/inventory/screens.tsv'), 'utf8')).split('\n').slice(1);
  const known = new Set(inventory.map(line => line.split('\t')[0]));
  assert.equal(new Set(targets.map(([id]) => id)).size, targets.length);
  assert.ok(targets.length <= 25);
  for (const [id, route] of targets) {
    assert.ok(known.has('GET ' + id), 'unknown UI screen: ' + id);
    assert.ok(route.startsWith('/') && !route.startsWith('//') && !/[?#]/.test(route));
    const template = id.split('/'), actual = route.split('/');
    assert.equal(template.length, actual.length);
    assert.ok(template.every((segment,i) => {
      if (segment === '{display_name}' && id === '/users/{display_name}')
        return actual[i] === encodeURIComponent('Updated A reader');
      return /^\{[^}]+\}$/.test(segment) ? /^[1-9][0-9]*$/.test(actual[i]) : segment === actual[i];
    }), 'fixture path does not match screen: ' + id);
  }

  await fs.mkdir(out,{recursive:true});
  const page = await context.newPage();
  // The seven personal matrices add captures, not network journeys.
  const deadline = Date.now() + (fixture === 'private-reader-fixture' &&
    targets.some(([id]) => personalMatrices.has(id)) ? 120000 : 75000);
  try {
    await page.setViewportSize({width,height});
    await page.emulateMedia({colorScheme:'light'});
    for (const [id, route] of targets) {
      // The unconfigured reader server deliberately has no paid author routes.
      // S048 supplies this exact screen on the isolated paid server.
      const paidEditor = fixture === 'existing-author' && out === process.env.TOR_PAID_READER_SHOTS &&
        id === '/me/books/{id}/chapters/illustrated';
      const required = paidEditor ? 'illustrated' : requiredLayouts.get(fixture + ' ' + id);
      const personal = fixture === 'private-reader-fixture' && personalMatrices.get(id);
      const record = {screen_id:'GET ' + id, width, height,
        fixture, preferred_theme:'light'};
      if (Date.now() > deadline) {
        console.log('ENOT_UI_CAPTURE ' + JSON.stringify({...record,result:'budget_exhausted'}));
        if (required || personal) assert.fail('Required layout timed out: ' + id);
        continue;
      }
      try {
        const response = await navigateForLayout(page, base + route, required);
        const http = response?.status() ?? 0;
        const exact = page.url() === base + route && !response?.request().redirectedFrom();
        if (http !== 200 || !exact || !response.headers()['content-type']?.includes('text/html')) {
          console.log('ENOT_UI_CAPTURE ' + JSON.stringify({...record,http,result:exact?'not_html_200':'redirected'}));
          if (required || personal) assert.fail('Required layout unavailable: ' + id);
          continue;
        }
        await page.evaluate(() => window.scrollTo(0,0));
        const layout = await page.evaluate(() => ({
          scroll_width:document.documentElement.scrollWidth,
          viewport:document.documentElement.clientWidth,
          page_height:document.documentElement.scrollHeight,
          headings:document.querySelectorAll('h1').length,
          account_shell:!!document.querySelector('.account-sidebar'),
          theme:document.documentElement.getAttribute('data-tor-theme')
        }));
        const slug = id.replace(/[^a-z0-9]+/g,'-').replace(/^-|-$/g,'');
        const filename = 'enot-' + fixture.replace(/^existing-/, '') + '-audit-' + name + '-' + slug + '.png';
        await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, filename);
        if (manualVisualReviewEnabled()) await page.screenshot({path:path.join(out,filename),fullPage:false,
          animations:'disabled',timeout:5000});
        console.log('ENOT_UI_CAPTURE ' + JSON.stringify({...record,http,result:manualVisualReviewEnabled()?'captured':'layout_checked',...(manualVisualReviewEnabled()?{filename}:{}),...layout}));
        if (required) await checkLayout(page, required, layout, width);
        if (required === 'notification-settings') {
          await reviewPrivateMatrix(page, {
            surface:'notification-settings',variant:'delivery',width,out,
            check:label => checkNotificationChoices(page, label)
          });
        }
        if (personal) {
          const headers = response.headers();
          assert.ok((headers['cache-control'] || '').includes('no-store'),
            personal + ': private page cache weakened');
          if (personal === 'read-chapter') {
            assert.ok((headers['content-security-policy'] || '').includes("script-src 'none'"),
              personal + ': private reader CSP weakened');
            assert.equal(await page.locator('body[data-tor-global-ui]').count(), 0,
              personal + ': private reader must not mount the global shell');
          } else {
            require('./site_theme_navigation.cjs').assertPrivateShellCsp(headers, personal);
          }
          await reviewPrivateMatrix(page, {
            surface:'personal-books',variant:personal,width,out,
            check:async label => {
              if (personal.startsWith('new-') || personal.startsWith('edit-')) {
                const form=page.locator('main form.tor-personal-form');
                assert.equal(await form.count(),1,label+': private editor missing');
                assert.equal(await form.locator('input[name="csrf_token"]').count(),1,
                  label+': protected editor missing CSRF');
                for (const control of [form.locator('input[name="title"]'),
                  form.locator('textarea'),form.locator('button[type="submit"]')]) {
                  const box=await control.boundingBox();
                  assert.ok(box && box.width>0 && box.height>0 && box.x>=-1 &&
                    box.x+box.width<=page.viewportSize().width+1,
                    label+': editor control is missing or clipped');
                }
              }
              if (personal==='read-chapter') {
                await require('./enot_stackable_header.cjs').assertStackableHeader(
                  page, '.tor-personal-reader article', label);
                assert.equal(await page.locator('.tor-personal-reader .ui-page-header__actions a').count(), 2);
                assert.ok(await page.locator('.tor-personal-reader article').evaluate(panel => {
                  const bounds = panel.getBoundingClientRect();
                  const text = panel.querySelector('pre').getBoundingClientRect();
                  return bounds.left >= 10 && bounds.right <= document.documentElement.clientWidth - 10 &&
                    text.left - bounds.left >= 10 && bounds.right - text.right >= 10;
                }), label + ': private chapter needs page and text gutters');
                const wrap=await page.locator('pre.reader-piece__text').evaluate(node=>{
                  const css=getComputedStyle(node);
                  return [css.whiteSpace,css.overflowWrap];
                });
                assert.deepEqual(wrap,['pre-wrap','anywhere'],label+': chapter wrapping');
              }
            }
          });
        }
      } catch (error) {
        console.log('ENOT_UI_CAPTURE ' + JSON.stringify({...record,result:'browser_error',error_type:error.name}));
        if (required || personal) throw error;
      }
    }
  } finally { await page.close(); }
};
