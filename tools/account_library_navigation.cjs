'use strict';
const assert = require('node:assert/strict');
const {assertShellGeometry} = require('./shared_shell_geometry.cjs');

module.exports = async function accountLibraryNavigation(page, base, label) {
  const box = async selector => {
    const rect = await page.locator(selector).boundingBox();
    assert(rect, label + ': missing ' + selector);
    return rect;
  };
  const same = (a,b,part) => {
    assert(Math.abs(a.x-b.x)<=1 && Math.abs(a.width-b.width)<=1,
      label + ': shifted ' + part + ' ' + JSON.stringify({a,b}));
  };
  const libraryNav = page.getByRole('navigation', {name:'Разделы библиотеки', exact:true});
  const back = page.locator('.library-account-back[href="/me"]');
  const friends = page.locator('.library-tabs a[href="/library/shared"]');
  const toggle = page.locator('label[for="library-workspace-nav-toggle"]');
  const mobile = page.viewportSize().width<=800;
  const openMenu = async () => {
    if (mobile && !await libraryNav.isVisible()) await toggle.click();
    assert(await libraryNav.isVisible(),label+': library navigation missing');
  };
  const start = await assertShellGeometry(page,label+'/library','.library-shell');
  const side = await box('.library-v10__sidebar'), main = await box('.library-v10__main');
  assert(await back.isVisible(),label+': account return hidden');
  if (mobile) {
    assert(!await libraryNav.isVisible(),label+': mobile nav must start collapsed');
    await openMenu();
    assert(await friends.isVisible(),label+': friend tab hidden after expansion');
    await toggle.click();
    assert(!await libraryNav.isVisible(),label+': mobile nav did not collapse');
    assert(await back.isVisible(),label+': mobile return hidden when collapsed');
  }
  await openMenu();
  assert.equal(await libraryNav.getByRole('link').count(),7);
  assert.equal(await libraryNav.locator('a[href*="shelf_state="], a[href*="shelf_favorite="]').count(),0);
  const saved = libraryNav.getByRole('link',{name:'Сохранённые книги',exact:true});
  await saved.click();
  await page.waitForURL('**/me/library?view=saved');
  const filter = page.getByRole('form',{name:'Фильтры сохранённых книг'});
  const disclosure = page.locator('.library-v10__filter-panel');
  if (!await disclosure.getAttribute('open') && !await filter.isVisible()) {
    await disclosure.locator('summary').click();
  }
  const state = filter.locator('select[name="shelf_state"]');
  const favorite = filter.locator('input[name="shelf_favorite"]');
  assert.deepEqual(await state.locator('option').evaluateAll(nodes=>nodes.map(node=>node.value)),
    ['', 'reading','planned','read','paused','dropped']);
  await state.selectOption('planned');
  await favorite.check();
  await filter.getByRole('button',{name:'Найти',exact:true}).click();
  await page.waitForURL(url=>url.searchParams.get('view')==='saved' &&
    url.searchParams.get('shelf_state')==='planned' && url.searchParams.get('shelf_favorite')==='1');
  assert.equal(await state.inputValue(),'planned');
  assert.equal(await favorite.isChecked(),true);
  await openMenu();
  assert.equal(await saved.getAttribute('aria-current'),'page');
  assert.equal(await libraryNav.locator('[aria-current="page"]').count(),1);
  assert.equal(await libraryNav.locator('a[href*="shelf_state="], a[href*="shelf_favorite="]').count(),0);
  await filter.getByRole('link',{name:'Сбросить',exact:true}).click();
  await page.waitForURL('**/me/library?view=saved');
  assert.equal(await state.inputValue(),'');
  assert.equal(await favorite.isChecked(),false);
  await openMenu();
  await friends.click();
  await page.waitForURL('**/library/shared');
  await assertShellGeometry(page,label+'/friends','.library-shell',start);
  same(side,await box('.library-v10__sidebar'),'friends sidebar');
  same(main,await box('.library-v10__main'),'friends content');
  assert.equal(await friends.getAttribute('aria-current'),'page');
  assert(await page.getByRole('heading',{name:'Рекомендаций пока нет',exact:true}).isVisible(),
    label+': shared empty state missing');
  assert(await back.isVisible(),label+': friend inbox return missing');
  await page.locator('.library-top-actions a[href="/me/library"]').click();
  await page.waitForURL('**/me/library');
  const packages=page.locator('.library-quick-links a[href="/me/library/layers"]');
  if (await packages.count()) {
    await openMenu();
    await packages.click();
    await page.waitForURL('**/me/library/layers');
    await assertShellGeometry(page,label+'/packages','.library-shell',start);
    same(side,await box('.library-v10__sidebar'),'packages sidebar');
    same(main,await box('.library-v10__main'),'packages content');
    assert.equal(await packages.getAttribute('aria-current'),'page');
    assert(await back.isVisible(),label+': packages return missing');
    assert(await page.locator('.library-v10__results').isVisible(),label+': packages content missing');
    await page.locator('.library-top-actions a[href="/me/library"]').click();
    await page.waitForURL('**/me/library');
  }
  await back.click();
  await page.waitForURL('**/me');
  await assertShellGeometry(page,label+'/account','.account-layout',start);
  same(side,await box('.account-sidebar'),'account sidebar');
  same(main,await box('.account-main'),'account content');
  // Return from a directly loaded private tab, not browser history.
  const response=await page.goto(base+'/library/shared');
  assert.equal(response.status(),200);
  assert(await back.isVisible(),label+': direct friend route lacks return');
  await back.click();
  await page.waitForURL('**/me');
  await page.goto(base+'/me/library');
  console.log('TOR_ACCOUNT_LIBRARY_NAVIGATION_OK',label,page.viewportSize().width);
};
