'use strict';
// Exact route dispositions. No prefix fallback for a newly registered screen.
const fs = require('node:fs');
const path = require('node:path');
let registry;
function contract() {
  if (!registry) {
    registry = new Map();
    const lines=fs.readFileSync(path.join(__dirname,'../docs/ui/inventory/shell-contract.tsv'),'utf8').trimEnd().split(/\r?\n/);
    if (lines.shift()!=='screen_id\tfamily\tparent\treason') throw Error('Invalid shell contract header');
    for (const line of lines) {
      const [screen,family,parent,reason,...extra]=line.split('\t');
      if (!screen || !family || !parent || !reason || extra.length || registry.has(screen)) throw Error('Invalid shell contract row: '+screen);
      registry.set(screen,{family,parent});
    }
  }
  return registry;
}
// Pure validator. Browser receipts contain only counts, booleans and geometry.
function validateShape(spec,d,width) {
  const issues=[];
  const need=(condition,code)=>{if(!condition) issues.push(code);};
  const one=(key)=>d[key]===1;
  const noWorkspace=()=>d.account===0&&d.library===0&&d.admin===0;
  const site=()=>need(one('siteHeader')&&one('siteFooter'),'document-site-shell');
  const account=()=>{
    need(one('account')&&one('accountSidebar')&&one('accountMain')&&one('accountNav'),'account-shell');
    need(d.library===0&&d.admin===0,'account-foreign-shell');
    need(d.accountCurrent===1&&d.accountParentCurrent,'account-active-section');
    need(d.accountAdminLinks===0,'account-admin-navigation');
    need(d.accountBack,'account-parent-link');
    if(width<=800) need(d.accountToggle,'account-mobile-menu');
    need(d.workspaceColumns,'account-workspace-columns');
  };
  const library=()=>{
    need(one('library')&&one('librarySidebar')&&one('libraryMain')&&one('libraryNav')&&one('libraryResults'),'library-shell');
    need(d.account===0&&d.admin===0,'library-foreign-shell');
    need(d.libraryCurrent===1&&d.libraryParentCurrent,'library-active-section');
    need(d.libraryBack,'library-account-return');
    if(width<=800) need(d.libraryToggle,'library-mobile-menu');
    need(d.workspaceColumns,'library-workspace-columns');
  };
  const admin=()=>{
    need(one('admin')&&one('adminNav')&&one('adminMain'),'admin-shell');
    need(d.account===0&&d.library===0,'admin-foreign-shell');
    need(d.adminCurrent===1&&d.adminBack,'admin-navigation');
    if(width<=800) need(d.adminToggle,'admin-mobile-menu');
  };
  need(one('documentMain'),'document-main-count');
  switch(spec.family) {
    case 'account': site(); account(); break;
    case 'library': site(); library(); break;
    case 'admin': site(); admin(); break;
    case 'moderation':
      site();
      if(d.admin) admin();
      else {
        need(one('moderation')&&d.moderationNav>=1,'moderation-shell');
        need(noWorkspace(),'moderation-foreign-shell');
      }
      break;
    case 'reader':
      site();need(d.readerMarker&&noWorkspace(),'reader-shell');break;
    case 'reader-standalone':
      need(d.standalone&&d.readerMarker&&noWorkspace(),'standalone-reader-shell');
      need(d.siteHeader===0&&d.siteFooter===0,'standalone-reader-site-shell');break;
    case 'confirmation':
      need(d.siteHeader===0&&d.siteFooter===0&&d.authCard===1&&noWorkspace(),'confirmation-shell');break;
    case 'operator':
      need(d.operator&&d.siteHeader===0&&d.siteFooter===0&&noWorkspace(),'operator-shell');break;
    case 'auth':
      site();need(one('authCard')&&noWorkspace(),'auth-card');break;
    case 'task':
      site();need(d.contextReturn,'task-context-return');
      need(d.admin===0,'task-admin-shell');break;
    case 'home':
      site();need(d.homeMarker&&noWorkspace(),'home-shell');break;
    case 'public':
      site();need(noWorkspace(),'public-foreign-shell');break;
    default: throw Error('Unknown shell family: '+spec.family);
  }
  return issues;
}
// Coordinates are relative to the main landmark, not scroll position.
// Account, library and admin share one vertical anchor at every viewport.
function validateWorkspaceGeometry(family, geometry, width) {
  if (!['account','library','admin'].includes(family)) return [];
  const issues=[];
  if (!geometry) return ['workspace-vertical-missing'];
  const near=(a,b)=>Number.isFinite(a)&&Number.isFinite(b)&&Math.abs(a-b)<=1;
  const top=width<=800?20:32;
  if (!near(geometry.top,top)) issues.push('workspace-top');
  if (!near(geometry.bottomPadding,56)) issues.push('workspace-bottom-padding');
  if (width>800) {
    if (!near(geometry.contentTop,0)) issues.push('workspace-content-top');
    // On a scrolled page the sticky sidebar is allowed to be displaced.
    if (geometry.atTop && !near(geometry.sidebarTop,0)) issues.push('workspace-sidebar-top');
  } else {
    if (!near(geometry.sidebarTop,0)) issues.push('workspace-mobile-nav-top');
    if (!near(geometry.mobileGap,16)) issues.push('workspace-mobile-gap');
  }
  return issues;
}
module.exports={contract,validateShape,validateWorkspaceGeometry};
