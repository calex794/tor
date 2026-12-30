'use strict';
// Used by Chromium and again by the coverage gate on the serialized evidence.
const {contract,validateShape,validateWorkspaceGeometry}=require('./ui_shell_contract.cjs');

const breakpointWidths=[320,768,800,801,1024,1100,1101];
const workspaceFamily=family=>['account','library','admin'].includes(family);
const breakpointFamily=family=>workspaceFamily(family)||['public','home'].includes(family);
const object=value=>value!==null&&typeof value==='object'&&!Array.isArray(value);
const positive=value=>Number.isFinite(value)&&value>0;
const near=(a,b)=>Number.isFinite(a)&&Number.isFinite(b)&&Math.abs(a-b)<=1;
const rectangle=r=>object(r)&&Number.isFinite(r.x)&&positive(r.width);
function aligned(actual,expected) {
  return rectangle(actual)&&rectangle(expected)&&near(actual.x,expected.x)&&near(actual.width,expected.width);
}

function checkWorkspace(family,data,width,expected) {
  const {workspace,sidebar,content,vertical:v}=data;
  const issues=[];
  if (![workspace,sidebar,content].every(rectangle)) return ['workspace-rectangles'];
  if (!aligned(workspace,expected)) issues.push('workspace-outer');
  if (width<=800) {
    if (!aligned(sidebar,workspace)||!aligned(content,workspace)) issues.push('workspace-stack');
  } else {
    const nav=width<=1100?215:238, gap=width<=1100?16:24;
    if (!aligned(sidebar,{x:workspace.x,width:nav})||
        !near(content.x-sidebar.x-sidebar.width,gap)||
        !near(content.x+content.width,workspace.x+workspace.width)) issues.push('workspace-grid');
  }
  if (!object(v)||typeof v.atTop!=='boolean'||
      ![v.top,v.bottomPadding,v.sidebarTop,v.contentTop,v.mobileGap].every(Number.isFinite)) {
    issues.push('workspace-vertical-missing');
  } else {
    issues.push(...validateWorkspaceGeometry(family,v,width));
  }
  return issues;
}

// These pages start with one page title. Conversation threads, book heroes and
// dashboards have their own heading hierarchy and are not ordinary form pages.
const alignedPages=new Set([
  '/mail','/mail/groups','/mail/group-invitations','/mail/group-transfers','/mail/groups/{id}/invite',
  '/me/settings','/me/settings/password','/me/security/sessions','/me/notification-settings',
  '/me/referrals','/me/rankings','/me/inbox','/notifications','/me/finance',
  '/me/comment-appeals','/me/free-comment-appeals','/me/paid-comment-appeals',
  '/personal-books','/personal-books/new','/personal-books/{id}','/personal-books/{id}/edit',
  '/personal-books/{id}/chapters/new','/personal-books/{id}/chapters/{chapter_id}/edit',
  '/me/books','/me/books/new','/me/books/{id}/settings','/me/books/{id}/settings/covers',
  '/me/books/{id}/chapters/new','/me/books/{id}/chapters/import',
  '/me/books/{id}/chapters/{chapter_id}/edit','/me/books/{id}/chapters/{chapter_id}/release',
  '/me/teams','/me/teams/{id}','/me/teams/{id}/books','/me/stats/continuations',
].map(path=>'GET '+path));

function checkMeasurement(screen,spec,data,width) {
  if (!object(data)||!object(data.shape)) return ['missing-measurement'];
  const issues=validateShape(spec,data.shape,width);
  // Do not accept strings such as "false" in place of boolean DOM observations.
  const flags=new Set(['accountParentCurrent','accountBack','accountToggle','libraryParentCurrent',
    'libraryBack','libraryToggle','adminBack','adminToggle','readerMarker','standalone','operator',
    'homeMarker','contextReturn','workspaceColumns']);
  for (const [key,value] of Object.entries(data.shape)) {
    if (flags.has(key)?typeof value!=='boolean':!Number.isSafeInteger(value)||value<0) {
      issues.push('shape-value');
      break;
    }
  }
  const {body,clientWidth,scrollWidth,gutter}=data;
  if (!rectangle(body)) return [...issues,'document-body'];
  if (data.viewportWidth!==width||!Number.isInteger(clientWidth)||!positive(clientWidth)||
      clientWidth>width||!Number.isInteger(scrollWidth)||!positive(scrollWidth)||
      body.width>clientWidth+1||!near(body.x,0)) issues.push('viewport');
  if (data.scrollbarGutter!=='stable'||gutter!==(width<=640?14:20)) issues.push('scrollbar-gutter');
  if (scrollWidth>clientWidth+1) issues.push('horizontal-overflow');
  if (data.mainPresent!==true) issues.push('main');
  if (data.standaloneReader!==(spec.family==='reader-standalone')||
      data.operator!==(spec.family==='operator')) issues.push('document-family');
  const outer=Math.min(1344,body.width-2*gutter);
  const expected={x:body.x+(body.width-outer)/2,width:outer};
  const centered=r=>rectangle(r)&&r.width<=body.width+1&&near(r.x+r.width/2,body.x+body.width/2);
  if (spec.family==='confirmation') {
    if (data.header!==null||data.footer!==null) issues.push('unexpected-confirmation-shell');
    if (!centered(data.authCard)) issues.push('confirmation-card');
  } else if (spec.family==='operator') {
    if (data.header!==null||data.footer!==null) issues.push('operator-isolation');
    if (!aligned(data.operatorMain,expected)) issues.push('operator-main');
    if (!aligned(data.operatorHeader,expected)) issues.push('operator-header');
    if (!aligned(data.operatorFooter,expected)) issues.push('operator-footer');
  } else if (spec.family==='reader-standalone') {
    if (data.header!==null||data.footer!==null) issues.push('unexpected-reader-shell');
  } else {
    if (!aligned(data.header,expected)) issues.push('header');
    if (!aligned(data.footer,expected)) issues.push('footer');
  }
  if (!Array.isArray(data.shells)||!Array.isArray(data.readers)) issues.push('content-rectangles');
  else {
    data.shells.forEach((r,i)=>{if (!aligned(r,expected)) issues.push('outer-content-'+i);});
    data.readers.forEach((r,i)=>{if (!centered(r)) issues.push('reader-content-'+i);});
  }
  if (screen==='GET /users/{display_name}'&&data.profileEmptyErrors!==0) issues.push('profile-empty-state');
  const propertyEditor=screen.startsWith('GET /me/books/{id}/settings/')&&!screen.endsWith('/covers');
  const inlineEditor=propertyEditor&&/\/(access-level|origin|ownership)$/.test(screen);
  if ((propertyEditor||alignedPages.has(screen))&&!near(inlineEditor?data.vertical?.inlineTop:data.vertical?.headingTop,0)) {
    issues.push('settings-heading-top');
  }
  if (propertyEditor&&(inlineEditor?data.vertical?.footerReturn:data.vertical?.settingsReturn)!==true) issues.push('book-settings-return');
  if (['account','library'].includes(spec.family)&&data.vertical?.framedEmptyStates!==0) issues.push('nested-empty-frame');
  if (workspaceFamily(spec.family)) issues.push(...checkWorkspace(spec.family,data,width,expected));
  else if (spec.family==='moderation'&&data.shape.admin===1) {
    issues.push(...checkWorkspace('admin',data,width,expected));
  }
  return issues;
}

function checkReceipt(screen,width,data) {
  const spec=contract().get(screen);
  if (!spec||![390,1440].includes(width)) return ['unknown-target'];
  const issues=checkMeasurement(screen,spec,data,width);
  if (width===1440&&breakpointFamily(spec.family)) {
    const samples=data?.breakpoints;
    if (!Array.isArray(samples)||samples.length!==breakpointWidths.length) {
      return [...issues,'breakpoint-coverage'];
    }
    for (const w of breakpointWidths) {
      const sample=samples.find(s=>s?.viewportWidth===w);
      const failures=checkMeasurement(screen,spec,sample,w);
      if (workspaceFamily(spec.family)) {
        if (sample?.vertical?.atTop!==true) failures.push('workspace-scroll');
      } else if (sample?.scrollAtTop!==true) failures.push('public-scroll');
      issues.push(...failures.map(code=>'viewport-'+w+'-'+code));
    }
  } else if (data?.breakpoints!==undefined) issues.push('unexpected-breakpoints');
  return issues;
}

// One Node invocation per batch. Only indices and fixed validation codes leave the process.
if (require.main===module) {
  const rows=JSON.parse(require('node:fs').readFileSync(0,'utf8'));
  const failed=[];
  rows.forEach(({screen,width,geometry},index)=>{
    const issues=checkReceipt(screen,width,geometry);
    if (issues.length) failed.push([index,issues]);
  });
  process.stdout.write(JSON.stringify(failed));
}
module.exports={aligned,checkReceipt,workspaceFamily,breakpointFamily,breakpointWidths};
