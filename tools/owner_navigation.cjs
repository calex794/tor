'use strict';
// H-01 / S019. The authenticated PG fixture already owns an approved book.
// Follow user-facing GET links only. Keep the existing cover upload journey separate.
const assert=require('node:assert/strict');
const {openAccountNavigation}=require('./workspace_navigation.cjs');
const {assertShellGeometry}=require('./shared_shell_geometry.cjs');

module.exports=async function ownerNavigation(page,base,bookId,scheme) {
  const width=page.viewportSize().width;
  const label='owner navigation '+width+'/'+scheme;
  let previous, anchor;
  async function checkAccount(active) {
    previous=await assertShellGeometry(page,label,'.account-layout',previous);
    const current=page.locator('.account-sidebar .dashboard-nav a[aria-current]');
    assert.equal(await current.count(),1,label+' active section count');
    assert.equal(await current.getAttribute('href'),active,label+' active section');
    const positions=await page.evaluate(()=>{
      const box=selector=>document.querySelector(selector).getBoundingClientRect();
      const main=box('main'), side=box('.account-sidebar'), content=box('.account-main');
      return [side.x,side.width,side.y-main.y,content.x,content.width,content.y-main.y];
    });
    if (!anchor) anchor=positions;
    // The height of the collapsed mobile menu can vary with its current label.
    positions.forEach((v,i)=>{
      if (width>800||i!==5) assert(Math.abs(v-anchor[i])<=1,label+' shifted workspace coordinate '+i);
    });
  }
  async function follow(link,path) {
    assert.equal(await link.count(),1,label+' missing or duplicate destination');
    assert(await link.isVisible(),label+' hidden destination');
    await Promise.all([page.waitForURL(base+path,{waitUntil:'load'}),link.click()]);
  }
  async function section(path) {
    const nav=await openAccountNavigation(page);
    const link=nav.locator('a[href="'+path+'"]');
    const group=nav.locator('details').filter({has:page.locator('a[href="'+path+'"]')});
    if (await group.count() && !await group.evaluate(el=>el.open)) {
      await group.locator('summary').click();
    }
    await follow(link,path);
    await checkAccount(path);
  }

  const start=await page.goto(base+'/me');
  assert.equal(start.status(),200);
  await checkAccount('/me');
  await section('/me/referrals');
  await section('/me/rankings');
  await section('/me/books');
  const book='/books/'+bookId, settings='/me'+book+'/settings';
  await follow(page.locator('.author-book-link[href="'+book+'"]'),book);
  await assertShellGeometry(page,label,'.book-detail-page__container',previous);
  assert.equal(await page.locator('.account-layout').count(),0,label+' duplicate workspace on BOOK-V14');
  await follow(page.locator('.book-owner-actions a[href="'+settings+'"]'),settings);
  await checkAccount('/me/books');
  assert.equal(await page.locator('.bp-index').count(),0,label+' secondary navigation');
  assert.equal(await page.locator('.bp-tabs').count(),1,label+' property tab bar');
  assert.equal(await page.locator('.bp-tabs a').count(),6,label+' property tab count');
  assert(await page.locator('#bp-main').isVisible(),label+' default main pane');
  assert(await page.locator('#bp-cover').isVisible(),label+' cover belongs to main tab');
  await page.goto(base+settings+'#bp-cover');
  assert(await page.locator('#bp-cover label.ui-file-art-trigger').isVisible(),label+' embedded cover picker missing');
  await require('./ui_file_controls.cjs').assertFileControls(page,label+' embedded cover');
  assert(await page.locator('#bp-main').isVisible(),label+' cover anchor must keep main tab');
  const legacy=await page.goto(base+settings+'/covers');
  assert.equal(legacy.status(),200,label+' legacy owner cover URL');
  await checkAccount('/me/books');
  assert.equal(await page.locator('#bp-main').count(),1,label+' legacy URL lost full properties');
  assert(await page.locator('#bp-main').isVisible(),label+' legacy URL must select main with cover');
  assert(await page.locator('#bp-cover label.ui-file-art-trigger').isVisible(),label+' legacy URL lost cover picker');
  await require('./ui_file_controls.cjs').assertFileControls(page,label+' legacy cover');
  await section('/me');
  console.log('TOR_OWNER_NAVIGATION_OK',width,scheme);
};
