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
