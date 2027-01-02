'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const {contract,validateShape,validateWorkspaceGeometry}=require('./ui_shell_contract.cjs');
const general={documentMain:1,siteHeader:1,siteFooter:1,account:0,library:0,admin:0};
const account={...general,account:1,accountSidebar:1,accountMain:1,accountNav:1,
  accountCurrent:1,accountParentCurrent:true,accountAdminLinks:0,accountBack:true,
  accountToggle:true,workspaceColumns:true};
const library={...general,library:1,librarySidebar:1,libraryMain:1,libraryNav:1,
  libraryResults:1,libraryCurrent:1,libraryParentCurrent:true,libraryBack:true,
  libraryToggle:true,workspaceColumns:true};
test('registered private pages cannot pass with only outer geometry',()=>{
  for(const screen of ['GET /me','GET /collections','GET /mail','GET /notifications','GET /library/shared','GET /me/library']) {
    assert(validateShape(contract().get(screen),general,1440).some(i=>i.endsWith('-shell')),screen);
  }
});
test('account active section, admin links, duplicate shell and mobile disclosure are enforced',()=>{
  const spec=contract().get('GET /mail');
  assert.deepEqual(validateShape(spec,account,390),[]);
  assert(validateShape(spec,{...account,accountParentCurrent:false},390).includes('account-active-section'));
  assert(validateShape(spec,{...account,accountAdminLinks:1},1440).includes('account-admin-navigation'));
  assert(validateShape(spec,{...account,account:2},1440).includes('account-shell'));
  assert(validateShape(spec,{...account,accountToggle:false},390).includes('account-mobile-menu'));
  assert(validateShape(spec,{...account,workspaceColumns:false},1440).includes('account-workspace-columns'));
});
test('library and friends require one common shell and always visible return',()=>{
  for(const screen of ['GET /me/library','GET /library/shared']){
    const spec=contract().get(screen);
    assert.deepEqual(validateShape(spec,library,390),[]);
    assert(validateShape(spec,{...library,libraryBack:false},390).includes('library-account-return'));
    assert(validateShape(spec,{...library,libraryParentCurrent:false},1440).includes('library-active-section'));
  }
});
test('new screen has no implicit public disposition',()=>{
  assert.equal(contract().get('GET /fixture/new-page'),undefined);
  assert.throws(()=>validateShape({family:'missing'},general,1440),/Unknown shell family/);
});
test('standalone reader may omit site chrome but not its reader or isolation',()=>{
  const spec=contract().get('GET /read/paid/{chapter_id}');
  const reader={...general,siteHeader:0,siteFooter:0,standalone:true,readerMarker:true};
  assert.deepEqual(validateShape(spec,reader,390),[]);
  assert(validateShape(spec,{...reader,siteHeader:1},390).includes('standalone-reader-site-shell'));
  assert(validateShape(spec,{...reader,readerMarker:false},390).includes('standalone-reader-shell'));
});

test('workspace vertical contract detects legacy ranking and author offsets',()=>{
  const desktop={top:32,bottomPadding:56,contentTop:0,sidebarTop:0,atTop:true};
  const mobile={top:20,bottomPadding:56,sidebarTop:0,mobileGap:16,atTop:true};
  for (const family of ['account','library','admin']) {
    assert.deepEqual(validateWorkspaceGeometry(family,desktop,1440),[]);
    assert.deepEqual(validateWorkspaceGeometry(family,mobile,800),[]);
    assert.deepEqual(validateWorkspaceGeometry(family,desktop,801),[]);
    for (const top of [12,60]) assert(validateWorkspaceGeometry(family,{...desktop,top},1440).includes('workspace-top'));
    assert(validateWorkspaceGeometry(family,{...desktop,bottomPadding:28},1440).includes('workspace-bottom-padding'));
    assert(validateWorkspaceGeometry(family,{...desktop,contentTop:28},1440).includes('workspace-content-top'));
    assert(validateWorkspaceGeometry(family,{...desktop,sidebarTop:28},1440).includes('workspace-sidebar-top'));
    assert(validateWorkspaceGeometry(family,{...mobile,mobileGap:24},390).includes('workspace-mobile-gap'));
    assert.deepEqual(validateWorkspaceGeometry(family,{...desktop,atTop:false,sidebarTop:100},1440),[]);
    assert.deepEqual(validateWorkspaceGeometry(family,null,390),['workspace-vertical-missing']);
  }
  assert.deepEqual(validateWorkspaceGeometry('reader-standalone',null,390),[]);
});

const ownerSelection = require('../crates/web/assets/owner-book-selection.js');
test('owner selection survives pagination and keeps bigint IDs exact', () => {
  const token = 'first';
  let selected = ownerSelection.selection(105);
  selected.set('9007199254740993', true);
  selected.set('9007199254740994', true);
  const saved = {token, total:105, selection:selected.save()};
  selected = ownerSelection.restore(105, token, saved);
  assert.equal(selected.count(), 2);
  assert(selected.has('9007199254740993'));
  assert(selected.has('9007199254740994'));
  selected.set('9007199254740993', false);
  assert.equal(selected.count(), 1);
  assert.equal(ownerSelection.restore(105, 'new-order', saved).count(), 0);
});
test('all frozen results use exclusions, not a loaded-page count', () => {
  const selected = ownerSelection.selection(105);
  selected.selectAll();
  selected.set('1', false);
  selected.set('27', false);
  assert.equal(selected.count(), 103);
  const restored = ownerSelection.selection(105, selected.save());
  assert(!restored.has('1'));
  assert(!restored.has('27'));
  assert(restored.has('90'));
  restored.set('1', true);
  assert.equal(restored.count(), 104);
  restored.clear();
  assert.equal(restored.count(), 0);
});
test('shift range follows actual page order and rejects unknown anchors', () => {
  const ids = ['99', '7', '80', '1'];
  assert.deepEqual(ownerSelection.range(ids,'80','99'), ['99','7','80']);
  assert.deepEqual(ownerSelection.range(ids,'elsewhere','1'), ['1']);
  assert.deepEqual(ownerSelection.range(ids,'7','elsewhere'), []);
});
test('malformed or over-budget stored selection resets safely', () => {
  for (const ids of [['0'], ['1','1'], ['9223372036854775808'], [1]]) {
    assert.equal(ownerSelection.selection(2, {all:true,ids}).count(), 0);
  }
  assert.throws(() => ownerSelection.selection(16385), RangeError);
  const state = ownerSelection.selection(1);
  state.set('1', true);
  state.set('2', true);
  assert.equal(state.count(), 1);
});

test('canonical owner-list history validates tokens and exact pages', () => {
  const token = 'a'.repeat(43);
  assert.equal(ownerSelection.listPath(token, 2), '/me/books?snapshot='+token+'&page=2');
  for (const page of [0, -1, 1.5, Infinity, NaN]) assert.equal(ownerSelection.listPath(token,page),null);
  assert.equal(ownerSelection.listPath('bad&refresh=1',1),null);
  assert.equal(ownerSelection.savedScroll({token,page:2,y:123},token,2),123);
  assert.equal(ownerSelection.savedScroll({token,page:2,y:123},token,1),null);
  assert.equal(ownerSelection.savedScroll({token,page:2,y:123},'b'.repeat(43),2),null);
  for (const y of [-1, NaN, Infinity, '3']) assert.equal(ownerSelection.savedScroll({token,page:2,y},token,2),null);
});

test('legacy settings audit accepts only the corresponding canonical tab', () => {
  const {matchesScreenRoute}=require('./ui_shell_audit.cjs');
  const url=path=>new URL('http://localhost'+path);
  for (const [old,tab] of [
    ['/me/settings/password','security'], ['/me/security/sessions','security'],
    ['/me/notification-settings','notifications'], ['/me/recommendations','recommendations']
  ]) {
    assert.equal(contract().get('GET '+old).parent,'/me/settings');
    assert(matchesScreenRoute(old,url('/me/settings?tab='+tab)));
    assert(!matchesScreenRoute(old,url('/me/settings')));
    assert(!matchesScreenRoute(old,url('/me/settings?tab=profile')));
    assert(!matchesScreenRoute(old,url('/me/settings?tab='+tab+'&tab=profile')));
    assert(!matchesScreenRoute(old,url(old)));
  }
  assert(matchesScreenRoute('/me/books/{id}',url('/me/books/42')));
});
