'use strict';
// Measurements only: existing fixture pages, no navigation, no screenshots,
// no private content or concrete IDs in logs. The manifest binds measurements
// to the same registered screen/viewport pairs used for visual review.
const fs = require('node:fs');
const path = require('node:path');
const {contract}=require('./ui_shell_contract.cjs');
const {aligned,checkReceipt,breakpointFamily,breakpointWidths}=require('./ui_shell_measurements.cjs');
let registry;
function registeredCaptures() {
  if (!registry) {
    registry = new Map();
    const rows = fs.readFileSync(path.join(__dirname, '../docs/ui/inventory/viewport-captures.tsv'), 'utf8').trimEnd().split(/\r?\n/).slice(1);
    for (const row of rows) {
      const [screen, desktop, mobile] = row.split('\t');
      for (const [file, width] of [[desktop, 1440], [mobile, 390]]) {
        if (registry.has(file)) throw new Error('Duplicate viewport capture: ' + file);
        registry.set(file, {screen, width});
      }
    }
  }
  return registry;
}
function matchesRoute(template, actual) {
  const parts = template.split('/');
  const seen = actual.split('/');
  return parts.length === seen.length && parts.every((part, i) =>
    /^\{[a-z_]+\}$/.test(part) ? Boolean(seen[i]) : part === seen[i]);
}
// Registered legacy screens still require their exact canonical destination;
// never count a different tab or an arbitrary redirect as coverage.
function matchesScreenRoute(template, url) {
  const aliases = {
    '/me/settings/password': 'security',
    '/me/security/sessions': 'security',
    '/me/notification-settings': 'notifications',
    '/me/recommendations': 'recommendations',
  };
  if (Object.prototype.hasOwnProperty.call(aliases, template)) {
    return url.pathname === '/me/settings' &&
      url.searchParams.getAll('tab').length === 1 &&
      url.searchParams.get('tab') === aliases[template];
  }
  return matchesRoute(template, url.pathname);
}
async function measureRegisteredCapture(page, filename, write = console.log) {
  const target = registeredCaptures().get(filename);
  if (!target) return;
  return measureTarget(page, target, write);
}
async function measureRegisteredScreen(page, screen, write = console.log) {
  const width = page.viewportSize()?.width;
  if (![1440, 390].includes(width)) return;
  if (![...registeredCaptures().values()].some(target => target.screen === screen && target.width === width)) {
    throw new Error('Unregistered shell audit screen: ' + screen);
  }
  return measureTarget(page, {screen, width}, write);
}
async function measureTarget(page, target, write) {
  if (!page || typeof page.evaluate !== 'function') return;
  const url = new URL(page.url());
  if (!['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)) return;
  const template = target.screen.slice(target.screen.indexOf(' ') + 1);
  // A screenshot name alone cannot establish that the registered screen opened.
  if (!matchesScreenRoute(template, url)) return;
  const viewport = page.viewportSize();
  if (!viewport || viewport.width !== target.width) return;
  const spec = contract().get(target.screen);
  if (!spec) throw Error('No shell contract: '+target.screen);
  await require('./ui_file_controls.cjs').assertFileControls(page,target.screen);
  const measure = (width, resetScroll = false) => page.evaluate(({spec,screen,width,resetScroll}) => {
    if (resetScroll) {
      // Flush the resize layout before the single scroll reset, then measure
      // in the same browser task. Do not await animation frames: registered
      // fixtures include background tabs and JavaScript-disabled documents.
      document.documentElement.getBoundingClientRect();
      window.scrollTo({top:0,left:0,behavior:'instant'});
    }
    const rect = node => {
      if (!node || !node.getClientRects().length) return null;
      const {x, width, height} = node.getBoundingClientRect();
      return width > 0 && height > 0 ? {x, width} : null;
    };
    const main = document.querySelector('#main, main');
    const operator = document.body.classList.contains('operator-standalone');
    const header = rect(document.querySelector('.site-header__inner'));
    const footer = rect(document.querySelector('.site-footer > .container, .book-v14-footer__inner'));
    const shells = main ? Array.from(main.querySelectorAll(
      ':scope > .container, :scope > section > .container, :scope > div > .container, .admin-shell__layout, .book-detail-page__container, .book-settings-shell, .library-shell, .home-v10-main-grid'
    )).filter(node => !node.parentElement.closest('.container, .admin-shell__layout, .book-detail-page__container, .book-settings-shell, .library-shell, .home-v10-main-grid'))
      .filter(node => !node.matches('.reader-width')).map(rect).filter(Boolean) : [];
    const q = selector => main ? main.querySelector(selector) : null;
    const all = selector => main ? Array.from(main.querySelectorAll(selector)) : [];
    const count = selector => all(selector).length;
    const visible = selector => Boolean(rect(q(selector)));
    const linkMatches = (a, template) => {
      if(!a || !template || template==='-') return false;
      const href = new URL(a.getAttribute('href'),location.href);
      if(href.origin!==location.origin) return false;
      const expected=template.split('/'), actual=href.pathname.split('/');
      return actual.length===expected.length&&expected.every((p,i)=>
        /^\{[a-z_]+\}$/.test(p)?Boolean(actual[i]):p===actual[i]);
    };
    const hasLink = (selector,template) => all(selector).some(a=>linkMatches(a,template));
    const accountCurrent=all('.account-sidebar .dashboard-nav a[aria-current]');
    const libraryCurrent=all('.library-v10__sidebar a[aria-current]');
    const adminCurrent=all('.admin-shell__nav a[aria-current]');
    const archive=screen==='GET /me/library/{id}/saved';
    const swap=screen==='GET /me/refunds/swap';
    const libraryTarget=archive?'/me/library':swap?'/me/purchases':screen.slice(screen.indexOf(' ')+1);
    const sidebar=q('.account-layout > .account-sidebar, .library-v10__layout > .library-v10__sidebar, .admin-shell__layout > .admin-shell__navigation');
    const content=q('.account-layout > .account-main, .library-v10__layout > .library-v10__main, .admin-shell__layout > .admin-shell__content');
    const sr=rect(sidebar), cr=rect(content);
    const workspaceNode=q('.account-layout, .library-v10__layout, .admin-shell__layout');
    const workspace=rect(workspaceNode);
    const vertical=(()=>{
      if (!workspaceNode || !sidebar || !content || !main) return null;
      const w=workspaceNode.getBoundingClientRect(), s=sidebar.getBoundingClientRect();
      const c=content.getBoundingClientRect(), m=main.getBoundingClientRect();
      const outer=workspaceNode.closest('.me-page,.library-v2,.admin-shell') || workspaceNode.parentElement;
      const title=content.querySelector(':scope > .ui-page-header h1.ui-page-header__title');
      const headingTop=rect(title)&&content.querySelectorAll('h1').length===1
        ? title.getBoundingClientRect().top-c.top : null;
      const back=content.querySelectorAll(':scope > .ui-page-header .ui-page-header__actions a');
      const inline=content.querySelector(':scope > .author-editor__panel > h1:first-child');
      const inlineTop=rect(inline)&&content.querySelectorAll('h1').length===1
        ? inline.getBoundingClientRect().top-c.top : null;
      const returnsToSettings=links=>links.length===1&&Boolean(rect(links[0]))&&
        links[0].getAttribute('href')===location.pathname.replace(/\/[^/]+$/, '');
      // Promo is a sixth tab of the unified properties editor, not a legacy subpage.
      // Its header returns to the book workspace; all five sibling tabs must
      // return to their exact panes in the properties editor for this same book.
      const promoSettingsReturn=()=>{
        const settings=location.pathname.replace(/\/related$/, '');
        const book=settings.replace(/\/settings$/, '');
        const tabs=content.querySelectorAll('.bp-tabs a[data-bp-tab]');
        const current=content.querySelectorAll('.bp-tabs a[aria-current="page"]');
        const panes=['main','origin','access','release','team'];
        const bookTitle=content.querySelectorAll(':scope > .book-settings-header h1 > a.bp-book-title');
        return bookTitle.length===1&&Boolean(rect(bookTitle[0]))&&bookTitle[0].getAttribute('href')===book&&
          tabs.length===6&&current.length===1&&current[0].dataset.bpTab==='promo'&&
          current[0].getAttribute('href')===location.pathname&&Boolean(rect(current[0]))&&
          panes.every(pane=>{
            const links=Array.from(tabs).filter(a=>a.dataset.bpTab===pane);
            return links.length===1&&Boolean(rect(links[0]))&&
              links[0].getAttribute('href')===settings+'?tab='+pane;
          });
      };
      const settingsReturn=screen==='GET /me/books/{id}/settings/related'
        ? promoSettingsReturn() : returnsToSettings(back);
      const footerReturn=returnsToSettings(content.querySelectorAll(
        ':scope > .author-editor__panel > p:last-child > a'));
      const nestedFrames=content.querySelectorAll(
        '.library-v10__results .library-onboarding, .group-transfer-section > .ui-empty-state, .tor-public-panel > .ui-empty-state');
      const framedEmptyStates=Array.from(nestedFrames).filter(node=>{
        const style=getComputedStyle(node);
        return ['Top','Right','Bottom','Left'].some(side=>parseFloat(style['border'+side+'Width'])>0);
      }).length;
      return {headingTop, inlineTop, settingsReturn, footerReturn, framedEmptyStates,
        top:w.top-m.top, bottomPadding:parseFloat(getComputedStyle(outer).paddingBottom),
        sidebarTop:s.top-w.top, contentTop:c.top-w.top, mobileGap:c.top-s.bottom,
        atTop:Math.abs(window.scrollY)<=1};
    })();
    const columns = Boolean(sr&&cr&&workspace&&(width<=800
      ? Math.abs(sr.x-cr.x)<=1&&Math.abs(sr.width-cr.width)<=1
      : Math.abs(sr.width-(width<=1100?272:288))<=1&&
        Math.abs(sr.x-workspace.x)<=1&&Math.abs(cr.x+cr.width-workspace.x-workspace.width)<=1&&
        Math.abs(cr.x-sr.x-sr.width-(width<=1100?16:24))<=1));
    const shape={
      documentMain:document.querySelectorAll('main').length,
      siteHeader:document.querySelectorAll('.site-header').length,
      siteFooter:document.querySelectorAll('.site-footer,.book-v14-footer').length,
      account:count('.account-layout'),accountSidebar:count('.account-sidebar'),
      accountMain:count('.account-main'),accountNav:count('.account-sidebar .dashboard-nav'),
      accountCurrent:accountCurrent.length,accountParentCurrent:accountCurrent.some(a=>linkMatches(a,spec.parent)),
      accountBack:hasLink('.account-sidebar a[href]','/me'),
      accountAdminLinks:all('.account-sidebar a[href]').filter(a=>/^\/(?:odmen|moderation)(?:\/|$)/.test(new URL(a.getAttribute('href'),location.href).pathname)).length,
      accountToggle:visible('label[for="account-workspace-nav-toggle"]'),
      library:count('.library-v10__layout'),librarySidebar:count('.library-v10__sidebar'),
      libraryMain:count('.library-v10__main'),libraryNav:count('.library-v10__sidebar .library-tabs'),
      libraryResults:count('.library-v10__results'),libraryCurrent:libraryCurrent.length,
      libraryParentCurrent:libraryCurrent.some(a=>linkMatches(a,libraryTarget) &&
        (!archive || (new URL(a.getAttribute('href'),location.href).searchParams.get('view')==='saved' &&
          a.getAttribute('aria-current')==='location')) &&
        (!swap || a.getAttribute('aria-current')==='location')),
      libraryBack:visible('.library-account-back[href="/me"]'),
      libraryToggle:visible('label[for="library-workspace-nav-toggle"]'),
      admin:count('.admin-shell__layout'),adminNav:count('.admin-shell__nav'),
      adminMain:count('.admin-shell__content'),adminCurrent:adminCurrent.length,
      adminBack:hasLink('.admin-shell__nav a[href]','/odmen'),
      adminToggle:visible('label[for="admin-workspace-nav-toggle"]'),
      moderation:count('.moderation-workspace'),moderationNav:count('.moderation-queues'),
      readerMarker:Boolean(q('.reader-page,.reader-width,[data-free-reader],[data-paid-reader],.reader-private,.reader-paid')),
      standalone:document.body.classList.contains('reader-standalone'),
      operator,authCard:count('.auth-card'),
      homeMarker:Boolean(q('[data-tor-home-blocks],[data-tor-home-block],.home-v10-main-grid,.home-hero')),
      contextReturn:spec.parent.split('|').some(p=>hasLink('a[href]',p)),
      workspaceColumns:columns
    };
    const profileEmptyErrors=all('.tor-profile .tor-public-panel :is(.tor-public-books,.tor-collection-list) > :is(.ui-empty-state,.tor-profile-empty)').filter(node=>{
      const style=getComputedStyle(node), box=node.getBoundingClientRect();
      const grid=node.parentElement.getBoundingClientRect();
      return !node.classList.contains('tor-profile-empty')||Math.abs(box.width-grid.width)>1||
        ['Top','Right','Bottom','Left'].some(side=>parseFloat(style['border'+side+'Width'])>0);
    }).length;
    return {
      viewportWidth:window.innerWidth, workspace, sidebar:sr, content:cr,
      scrollAtTop:Math.abs(window.scrollY)<=1, profileEmptyErrors,
      shape, vertical, body: rect(document.body), header, footer, shells,
      readers: main ? Array.from(main.querySelectorAll('.reader-width')).map(rect).filter(Boolean) : [],
      authCard: rect(main && main.querySelector('.auth-card')),
      mainPresent: Boolean(main),
      operator,
      operatorMain: operator ? rect(main) : null,
      operatorHeader: operator ? rect(main && main.querySelector(':scope > header')) : null,
      operatorFooter: operator ? rect(main && main.querySelector(':scope > footer')) : null,
      standaloneReader: document.body.classList.contains('reader-standalone'),
      gutter: matchMedia('(max-width: 640px)').matches ? 14 : 20,
      scrollbarGutter: getComputedStyle(document.documentElement).scrollbarGutter,
      scrollWidth: document.documentElement.scrollWidth,
      clientWidth: document.documentElement.clientWidth
    };
  }, {spec, screen: target.screen, width, resetScroll});
  const data=await measure(target.width);
  // Resize the same rendered document. No navigation or form resubmission.
  if (target.width===1440 && breakpointFamily(spec.family)) {
    const original=page.viewportSize();
    const scroll=await page.evaluate(()=>({x:window.scrollX,y:window.scrollY}));
    data.breakpoints=[];
    try {
      for (const width of breakpointWidths) {
        await page.setViewportSize({width,height:original.height});
        data.breakpoints.push(await measure(width, true));
      }
    } finally {
      await page.setViewportSize(original);
      await page.evaluate(({x,y}) => {
        document.documentElement.getBoundingClientRect();
        window.scrollTo({left:x,top:y,behavior:'instant'});
      }, scroll);
    }
  }
  const issues=checkReceipt(target.screen,target.width,data);
  const record = 'TOR_SHELL_AUDIT ' + JSON.stringify({
    screen: target.screen, width: target.width, family:spec.family,
    sha:process.env.GITHUB_SHA||null, run:process.env.GITHUB_RUN_ID||null,
    result: issues.length ? 'fail' : 'pass', issues, geometry: data
  });
  // Some Rust tests intentionally consume the child process's stdout/stderr.
  // Persist geometry-only receipts on the disposable runner so they survive.
  // No page URLs, credentials, HTML or rendered text enter this record.
  if (process.env.GITHUB_ACTIONS === 'true' && process.env.RUNNER_TEMP &&
      path.isAbsolute(process.env.RUNNER_TEMP)) {
    fs.appendFileSync(path.join(process.env.RUNNER_TEMP, 'tor-shell-audit.log'),
      record + '\n', {encoding:'utf8', mode:0o600});
  }
  write(record);
}
module.exports = {measureRegisteredCapture, measureRegisteredScreen, matchesRoute, matchesScreenRoute, aligned, registeredCaptures};
