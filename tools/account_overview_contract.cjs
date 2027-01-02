'use strict';
const assert = require('node:assert/strict');

// Run against the rendered DOM, not CSS class names of the old tiles.
// Scope: /me overview. Other account pages may legitimately link to related
// sections as part of their workflows. Never log names, book titles or IDs.
function collectOverviewViolations() {
  const issues = [];
  const side = document.querySelector('.account-sidebar');
  const main = document.querySelector('.account-main');
  if (!side || !main) return ['missing-account-workspace'];
  if (document.querySelectorAll('.account-sidebar').length !== 1 ||
      document.querySelectorAll('.account-main').length !== 1 ||
      side.querySelectorAll('nav.dashboard-nav').length !== 1 ||
      main.querySelector('nav.dashboard-nav')) issues.push('duplicate-workspace');

  const normalize = value => value.normalize('NFKC').toLowerCase()
    .replace(/\s+/g, ' ').trim().replace(/[:.!]+$/, '');
  const origin = new URL(document.baseURI).origin;
  const urlOf = a => {
    try {
      const url = new URL(a.getAttribute('href'), document.baseURI);
      return url.origin === origin && /^https?:$/.test(url.protocol) ? url : null;
    } catch { return null; }
  };
  const pathOf = url => url.pathname.replace(/\/+$/, '') || '/';
  const visible = node => {
    for (let ancestor = node; ancestor; ancestor = ancestor.parentElement) {
      const style = getComputedStyle(ancestor);
      if (ancestor.hidden || style.display === 'none' || style.visibility === 'hidden' ||
          style.visibility === 'collapse') return false;
      if (ancestor.matches('details:not([open])') &&
          node !== ancestor && !ancestor.querySelector(':scope > summary')?.contains(node)) return false;
    }
    return node.getClientRects().length > 0;
  };
  const navigationPaths = new Set();
  for (const link of side.querySelectorAll('nav a[href]')) {
    const url = urlOf(link);
    if (!url) continue;
    const path = pathOf(url);
    if (navigationPaths.has(path)) issues.push('duplicate-menu-route');
    navigationPaths.add(path);
  }
  // Catalogue already has a site-wide navigation entry.
  navigationPaths.add('/catalog');

  const resume = main.querySelector('.me-home-resume');
  const updates = main.querySelector('.me-home-updates');
  const replies = main.querySelector('.me-home-replies');
  const hasResume = Boolean(resume?.querySelector('[data-ret-resume-book],[data-ret-purchased-book]'));
  const hasReply = Boolean(replies && [...replies.querySelectorAll('a[href]')].some(a => {
    const u = urlOf(a);
    return u && /^\/books\/\d+\/comments$/.test(pathOf(u)) && /^#comment-\d+$/.test(u.hash);
  }));
  const seenContexts = new Set();
  const allowContext = key => {
    if (seenContexts.has(key)) return false;
    seenContexts.add(key);
    return true;
  };
  for (const link of main.querySelectorAll('a[href]')) {
    if (!visible(link)) continue;
    const url = urlOf(link);
    if (!url || !navigationPaths.has(pathOf(url))) continue;
    const path = pathOf(url);
    // Only meaningful activity may link into an existing section. The
    // exceptions are bounded by destination, evidence, placement and count.
    if (path === '/me/library' && !url.search && !url.hash &&
        resume?.contains(link) && !hasResume && allowContext('resume-fallback')) continue;
    if (path === '/me/library' && updates?.contains(link) &&
        /^(?:Новые главы подписок|Обновились главы): (?:[1-9]\d*|99\+)$/.test(link.getAttribute('aria-label') || '')) {
      if (!url.search && url.hash === '#new-chapters' && allowContext('new-chapters')) continue;
      if (url.search === '?view=updates' && url.hash === '#updated-chapters' &&
          allowContext('updated-chapters')) continue;
    }
    if (path === '/me/books' && !url.hash && link.closest('.me-home-work') &&
        /^[1-9]\d*$/.test(link.dataset.workCount || '')) {
      const expected = {
        waiting: '?schedule=enabled&refresh=1',
        reserve: '?reserve=lt3&sort=reserve&direction=asc&refresh=1',
        moderation: '?status=moderation&refresh=1',
      }[link.dataset.workMetric];
      if (expected && url.search === expected && allowContext('work-'+link.dataset.workMetric)) continue;
    }
    if (path === '/me/inbox' && !url.search && !url.hash && replies?.contains(link) &&
        hasReply && allowContext('reply-inbox')) continue;
    issues.push('duplicate-section-route');
  }

  const forbidden = new Set(['личный кабинет','кабинет','мои разделы','основное',
    'сейчас','чтение','работа с книгами','вы вошли как','учётная запись активна',
    'чтение, библиотека и работа с книгами — в одном месте']);
  const headings = new Set();
  const headingSelector = 'h1,h2,h3,h4,h5,h6,[role="heading"]';
  const h1 = [...main.querySelectorAll('h1')].filter(visible);
  if (h1.length !== 1) issues.push('overview-heading-count');
  for (const node of main.querySelectorAll(headingSelector)) {
    if (!visible(node) || node.matches('h1')) continue;
    const label = normalize(node.textContent);
    if (!label) issues.push('empty-heading');
    if (headings.has(label)) issues.push('duplicate-heading');
    headings.add(label);
  }
  // Detect redundant headings/kickers regardless of whether they are divs,
  // paragraphs, spans, strong elements or semantic headings.
  for (const root of [side, main]) {
    for (const node of root.querySelectorAll(headingSelector + ',p,span,strong,div')) {
      if (!visible(node) || node.matches('h1') || node.closest('h1') ||
          node.closest('nav, .workspace-nav-toggle__label') || node.children.length) continue;
      if (forbidden.has(normalize(node.textContent))) issues.push('redundant-label');
    }
  }

  for (const section of main.querySelectorAll('section,[role="region"]')) {
    if (!visible(section)) continue;
    const heading = section.querySelector(headingSelector);
    if (!heading || !visible(heading)) continue;
    const actions = [...section.querySelectorAll('a[href],button,input,select,textarea,progress,summary')]
      .filter(visible);
    const onlyHeading = normalize(section.innerText) === normalize(heading.innerText);
    const emptyActivity = /^(?:ответов пока нет|новых глав (?:пока )?нет|нет новых глав|нет ответов|нет обновлений|обновлений пока нет|ничего нет)/i;
    const hasEmptyCopy = [...section.querySelectorAll('p,span,div')].some(node =>
      !node.children.length && visible(node) && emptyActivity.test(normalize(node.textContent)));
    if (onlyHeading || (hasEmptyCopy && !actions.some(action => {
      if (!action.matches('a[href]')) return true;
      const url = urlOf(action);
      return url && !navigationPaths.has(pathOf(url));
    }))) issues.push('empty-activity-section');
  }
  if (updates && visible(updates) && ![...updates.querySelectorAll('a[href]')].some(visible)) {
    issues.push('empty-activity-section');
  }
  if (replies && visible(replies) && !hasReply) issues.push('empty-activity-section');

  // A row of compact metrics is legal; separate vertically stacked label
  // and number boxes for simple counters are not. Check actual geometry,
  // not a particular metric-card class or hardcoded zero values.
  const metricLabel = /^(?:книг(?:и| в библиотеке)?|прочитано глав|прочитанные главы|главы|новых глав|новые главы|обновления|уведомлений|уведомления|достижения)$/;
  const metricNumber = /^\d+(?:[.,]\d+)?(?:\s*\/\s*\d+)?\+?$/;
  let stackedMetrics = 0;
  for (const node of main.querySelectorAll('div,article,li,section,span')) {
    if (!visible(node) || node.children.length !== 2) continue;
    const [label, value] = node.children;
    if (!visible(label) || !visible(value) || !metricLabel.test(normalize(label.textContent)) ||
        !metricNumber.test(normalize(value.textContent))) continue;
    if (value.getBoundingClientRect().top >= label.getBoundingClientRect().bottom - 1) stackedMetrics++;
  }
  if (stackedMetrics >= 2) issues.push('separate-counter-cards');
  return [...new Set(issues)];
}

async function assertAccountOverview(page) {
  const issues = await page.evaluate(collectOverviewViolations);
  assert.deepEqual(issues, [], 'PROFILE-V5 overview contract (no duplicate navigation, empty sections or counter cards)');
}

// Negative and positive controls on an isolated local DOM. A green check
// must demonstrate that a regression is detected, including renamed markup.
async function verifyAccountOverviewDetector(context) {
  const page = await context.newPage();
  const render = async (extra = '', sideExtra = '', resume = '<a href="/me/library">Открыть библиотеку</a>') => {
    await page.setContent('<!doctype html><html lang="ru"><head><base href="http://127.0.0.1:3098/me"></head><body>' +
      '<aside class="account-sidebar"><nav class="dashboard-nav">' +
      '<a href="/me/library">Библиотека</a><a href="/me/books">Мои книги</a>' +
      '<a href="/me/inbox">Обсуждения</a><a href="/notifications">Уведомления</a>' +
      sideExtra + '</nav></aside><main class="account-main"><h1>Reader</h1>' +
      '<section class="me-home-resume"><h2>Продолжить чтение</h2>' + resume + '</section>' +
      extra + '</main></body></html>');
    return page.evaluate(collectOverviewViolations);
  };
  try {
    assert.deepEqual(await render(), [], 'legitimate library fallback');
    const realResume = '<a data-ret-resume-book="1" href="/read/10">Книга</a>';
    assert.deepEqual(await render('', '', realResume), [], 'actual reading destination');
    assert.deepEqual(await render(
      '<div><span>Книг <b>0</b></span> / <span>Главы <b>12</b></span></div>' +
      '<section class="me-home-updates"><h2>Новые главы</h2>' +
      '<a href="/me/library#new-chapters" aria-label="Новые главы подписок: 2">2</a>' +
      '<a href="/me/library?view=updates#updated-chapters" aria-label="Обновились главы: 1">1</a></section>' +
      '<section class="me-home-replies"><h2>Последние ответы вам</h2>' +
      '<a href="/me/inbox">Все обсуждения</a><a href="/books/1/comments?after=2#comment-1">Ответ</a></section>'
    ), [], 'compact inline counters and real contextual actions');
    assert.deepEqual(await render('<section hidden><h2>Новые главы</h2></section>'), [], 'hidden empty section');
    assert.deepEqual(await render(
      '<section class="me-home-work"><h2>Публикации и исправления</h2>' +
      '<a data-work-metric="waiting" data-work-count="7" href="/me/books?schedule=enabled&amp;refresh=1">Очередь: 7</a>' +
      '<a data-work-metric="reserve" data-work-count="2" href="/me/books?reserve=lt3&amp;sort=reserve&amp;direction=asc&amp;refresh=1">Малый запас: 2</a>' +
      '<a data-work-metric="moderation" data-work-count="1" href="/me/books?status=moderation&amp;refresh=1">Модерация: 1</a></section>'
    ), [], 'positive work counts link to distinct filtered tasks');
    const failures = [
      ['duplicate-section-route', '<section class="me-home-work"><a data-work-metric="waiting" data-work-count="0" href="/me/books?schedule=enabled&amp;refresh=1">0</a></section>'],
      ['duplicate-section-route', '<section class="me-home-work"><a data-work-metric="waiting" data-work-count="7" href="/me/books">7</a></section>'],
      ['duplicate-section-route', '<section class="me-home-work"><a data-work-metric="waiting" data-work-count="7" href="/me/books?schedule=enabled&amp;refresh=1">7</a><a data-work-metric="waiting" data-work-count="7" href="/me/books?schedule=enabled&amp;refresh=1">7</a></section>'],
      ['duplicate-section-route', '<article class="new-component"><a href="/me/books">Управление публикациями</a></article>'],
      ['duplicate-section-route', '<div><a href="/notifications/?from=overview#top">Входящие</a></div>'],
      ['duplicate-section-route', '<a href="/me/library">Ещё одна библиотека</a>'],
      ['duplicate-section-route', '<section class="me-home-updates"><h2>Новые главы</h2><a href="/me/library#new-chapters" aria-label="Новые главы подписок: 0">0</a></section>'],
      ['duplicate-section-route', '<section class="me-home-replies"><h2>Ответы</h2><a href="/me/inbox">Все обсуждения</a></section>'],
      ['duplicate-heading', '<h2>Продолжить чтение:</h2>'],
      ['redundant-label', '<div>Личный кабинет</div><h2>Сейчас</h2>'],
      ['overview-heading-count', '<h1>Обзор</h1>'],
      ['empty-activity-section', '<section><h2>Последние ответы вам</h2><p>Ответов пока нет.</p></section>'],
      ['empty-activity-section', '<section><h2>Обновления</h2></section>'],
      ['separate-counter-cards', '<div class="renamed-grid"><article><div>Книг в библиотеке</div><div>0</div></article>' +
        '<article><div>Прочитано глав</div><div>12</div></article></div>'],
    ];
    for (const [expected, markup] of failures) {
      assert((await render(markup)).includes(expected), 'detector missed ' + expected);
    }
    assert((await render('', '<a href="/me/library?from=menu">Другая библиотека</a>'))
      .includes('duplicate-menu-route'), 'duplicate menu destinations');
    assert((await render('', '', realResume + '<a href="/me/library">Лишняя кнопка</a>'))
      .includes('duplicate-section-route'), 'fallback alongside a real resume');
  } finally { await page.close(); }
}

module.exports = { assertAccountOverview, verifyAccountOverviewDetector };
