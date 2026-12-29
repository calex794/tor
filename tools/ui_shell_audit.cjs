'use strict';
// Measurements only: existing fixture pages, no navigation, no screenshots,
// no private content or concrete IDs in logs. The manifest binds measurements
// to the same registered screen/viewport pairs used for visual review.
const fs = require('node:fs');
const path = require('node:path');
const {contract,validateShape,validateWorkspaceGeometry}=require('./ui_shell_contract.cjs');
// Probe real representative pages around the same CSS breakpoints. Keep
// the registered 390/1440 receipts and do not duplicate navigation or POST.
const breakpointScreens=new Set(['GET /me','GET /me/rankings','GET /me/referrals',
  'GET /me/books','GET /me/library','GET /me/books/{id}/settings','GET /mail','GET /notifications']);
const breakpointWidths=[320,768,800,801,1024,1100,1101];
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
function aligned(actual, expected) {
  return actual && expected && Math.abs(actual.x - expected.x) <= 1 &&
    Math.abs(actual.width - expected.width) <= 1;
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
  if (!matchesRoute(template, url.pathname)) return;
  const viewport = page.viewportSize();
  if (!viewport || viewport.width !== target.width) return;
  const spec = contract().get(target.screen);
  if (!spec) throw Error('No shell contract: '+target.screen);
  const measure = width => page.evaluate(({spec,screen,width}) => {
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
    const sidebar=q('.account-layout > .account-sidebar, .library-v10__layout > .library-v10__sidebar');
    const content=q('.account-layout > .account-main, .library-v10__layout > .library-v10__main');
    const sr=rect(sidebar), cr=rect(content);
    const workspaceNode=q('.account-layout, .library-v10__layout');
    const workspace=rect(workspaceNode);
    const vertical=(()=>{
      if (!workspaceNode || !sidebar || !content || !main) return null;
      const w=workspaceNode.getBoundingClientRect(), s=sidebar.getBoundingClientRect();
      const c=content.getBoundingClientRect(), m=main.getBoundingClientRect();
      const outer=workspaceNode.closest('.me-page,.library-v2') || workspaceNode.parentElement;
      return {top:w.top-m.top, bottomPadding:parseFloat(getComputedStyle(outer).paddingBottom),
        sidebarTop:s.top-w.top, contentTop:c.top-w.top, mobileGap:c.top-s.bottom,
        atTop:Math.abs(window.scrollY)<=1};
    })();
    const columns = Boolean(sr&&cr&&workspace&&(width<=800
      ? Math.abs(sr.x-cr.x)<=1&&Math.abs(sr.width-cr.width)<=1
      : Math.abs(sr.width-(width<=1100?215:238))<=1&&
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
    return {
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
  }, {spec, screen: target.screen, width});
  const data=await measure(target.width);
  const issues = validateShape(spec,data.shape,target.width);
  issues.push(...validateWorkspaceGeometry(spec.family,data.vertical,target.width));
  if (!data.body) issues.push('document-body');
  if (data.scrollbarGutter !== 'stable') issues.push('scrollbar-gutter');
  if (data.scrollWidth > data.clientWidth + 1) issues.push('horizontal-overflow');
  if (!data.mainPresent) issues.push('main');
  const width = Math.min(1344, data.body.width - 2 * data.gutter);
  const expected = {x: data.body.x + (data.body.width - width) / 2, width};
  const centeredWithin = rect => rect && rect.width > 0 && rect.width <= data.body.width + 1 &&
    Math.abs(rect.x + rect.width / 2 - data.body.x - data.body.width / 2) <= 1;
  const standaloneConfirmation = spec.family === 'confirmation';
  if (standaloneConfirmation) {
    // The proof page deliberately omits the general shell and its scripts.
    if (data.header || data.footer) issues.push('unexpected-confirmation-shell');
    if (!centeredWithin(data.authCard)) issues.push('confirmation-card');
  } else if (target.screen === 'GET /ops/overview' || target.screen === 'GET /ops/traces') {
    // Operator pages deliberately retain their independent authentication,
    // CSP and inline assets, but their actual main/header/footer must align.
    if (!data.operator || data.header || data.footer) issues.push('operator-isolation');
    if (!aligned(data.operatorMain, expected)) issues.push('operator-main');
    if (!aligned(data.operatorHeader, expected)) issues.push('operator-header');
    if (!aligned(data.operatorFooter, expected)) issues.push('operator-footer');
  } else if (data.standaloneReader) {
    if (data.header || data.footer) issues.push('unexpected-reader-shell');
  } else {
    if (!aligned(data.header, expected)) issues.push('header');
    if (!aligned(data.footer, expected)) issues.push('footer');
  }
  for (let i = 0; i < data.shells.length; i++) {
    if (!aligned(data.shells[i], expected)) issues.push('outer-content-' + i);
  }
  for (let i = 0; i < data.readers.length; i++) {
    if (!centeredWithin(data.readers[i])) issues.push('reader-content-' + i);
  }
  if (target.width===1440 && breakpointScreens.has(target.screen)) {
    const original=page.viewportSize();
    const scroll=await page.evaluate(()=>({x:window.scrollX,y:window.scrollY}));
    data.breakpoints=[];
    try {
      for (const width of breakpointWidths) {
        await page.setViewportSize({width,height:original.height});
        await page.evaluate(()=>window.scrollTo({top:0,left:0,behavior:'instant'}));
        const sample=await measure(width);
        const failures=[
          ...validateShape(spec,sample.shape,width),
          ...validateWorkspaceGeometry(spec.family,sample.vertical,width),
        ];
        if (sample.scrollWidth>sample.clientWidth+1) failures.push('horizontal-overflow');
        data.breakpoints.push({width,vertical:sample.vertical,issues:failures});
        issues.push(...failures.map(issue=>'viewport-'+width+'-'+issue));
      }
    } finally {
      await page.setViewportSize(original);
      await page.evaluate(({x,y})=>window.scrollTo({left:x,top:y,behavior:'instant'}),scroll);
    }
  }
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
module.exports = {measureRegisteredCapture, measureRegisteredScreen, matchesRoute, aligned, registeredCaptures};
