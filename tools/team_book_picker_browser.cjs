// TEAM-05: real browser → own draft creation → team modal → Book settings.
const assert=require('node:assert/strict');

module.exports=async function teamBookPicker(page,member,guest,base,canonical,legacy,nonce) {
  const teamId=legacy.split('/').pop();
  const title='Team picker '+nonce;
  const ids=[];
  for(const suffix of ['A','B']) {
    await page.goto(base+'/me/books/new');
    await page.locator('#book-title').fill(title+' '+suffix);
    await Promise.all([
      page.waitForURL(url => /^\/books\/[1-9]\d*$/.test(url.pathname)),
      page.getByRole('button',{name:'Создать книгу',exact:true}).click(),
    ]);
    ids.push(new URL(page.url()).pathname.split('/').pop());
  }
  await page.goto(base+canonical);
  await page.getByRole('link',{name:'Выбрать свои книги',exact:true}).click();
  const dialog=page.locator('dialog[data-team-book-picker]');
  const waitModal=async()=> {
    await page.locator('dialog[data-team-book-picker]:modal').waitFor({state:'visible'});
    assert(await dialog.evaluate(el=>el.matches(':modal')));
  };
  await waitModal();
  const search=dialog.locator('[name=pick_search]');
  await search.fill(title);
  await Promise.all([page.waitForNavigation(),dialog.getByRole('button',{name:'Найти',exact:true}).click()]);
  await waitModal();
  assert.equal(await dialog.locator('.team-book-picker__row').count(),2);
  for(const width of [390,1440]) {
    await page.setViewportSize({width,height:900});
    assert(await dialog.evaluate(el=>el.getBoundingClientRect().right<=innerWidth+1 && el.scrollWidth<=el.clientWidth+1));
  }
  for(const id of ids) await dialog.locator('input[name=selected][value="'+id+'"]').check();
  await Promise.all([
    page.waitForURL(base+canonical),
    dialog.getByRole('button',{name:'Сохранить',exact:true}).click(),
  ]);
  assert.equal(await dialog.count(),0);
  await page.getByRole('link',{name:'Выбрать свои книги',exact:true}).click();
  await waitModal();
  for(const id of ids) assert(await dialog.locator('input[name=selected][value="'+id+'"]').isChecked());
  const memberDraft=await member.newPage();
  let memberBookId;
  try {
    assert.equal((await memberDraft.goto(base+'/me/books/new')).status(),200);
    await memberDraft.locator('#book-title').fill(title+' member');
    await Promise.all([
      memberDraft.waitForURL(url => /^\/books\/[1-9]\d*$/.test(url.pathname)),
      memberDraft.getByRole('button',{name:'Создать книгу',exact:true}).click(),
    ]);
    memberBookId=new URL(memberDraft.url()).pathname.split('/').pop();
  } finally {await memberDraft.close();}
  const memberPage=await member.request.get(base+canonical+'?pick=true');
  assert.equal(memberPage.status(),200,'accepted member can open the picker');
  const memberHtml=await memberPage.text();
  assert(memberHtml.includes('name="shown" value="'+memberBookId+':0"'),'member sees own unassigned draft');
  for(const id of ids) assert(!memberHtml.includes('name="shown" value="'+id+':'),'member cannot see owner drafts');
  assert.equal((await guest.request.get(base+canonical+'?pick=true')).status(),404);
  await page.keyboard.press('Escape');
  await page.waitForURL(base+canonical);
  assert.equal(await dialog.count(),0);
  const settings=base+'/me/books/'+ids[0]+'/settings?tab=team';
  await page.goto(settings);
  const form=page.locator('form[action="/me/books/'+ids[0]+'/settings/team"]');
  assert.equal(await form.locator('select[name=target_team_id]').inputValue(),teamId);
  await form.locator('select[name=target_team_id]').selectOption('0');
  const [saved]=await Promise.all([
    page.waitForResponse(r=>r.request().method()==='POST' && r.url().endsWith('/settings/team')),
    page.waitForNavigation(),
    form.getByRole('button',{name:'Сохранить',exact:true}).click(),
  ]);
  assert.equal(saved.status(),303);
  assert.equal(await form.locator('select[name=target_team_id]').inputValue(),'0');
  await page.goto(base+canonical+'?pick=true');
  await waitModal();
  assert(!await dialog.locator('input[name=selected][value="'+ids[0]+'"]').isChecked());
  assert(await dialog.locator('input[name=selected][value="'+ids[1]+'"]').isChecked());
  // The same server-rendered picker remains usable when JavaScript is disabled.
  const fallback=await page.context().browser().newContext({
    javaScriptEnabled:false,storageState:await page.context().storageState(),
    viewport:{width:390,height:900},
  });
  try {
    const native=await fallback.newPage();
    assert.equal((await native.goto(base+canonical+'?pick=true')).status(),200);
    const inline=native.locator('dialog[data-team-book-picker][open]');
    assert(await inline.isVisible());
    assert(!await inline.evaluate(el=>el.matches(':modal')));
    assert(!await inline.locator('input[name=selected][value="'+ids[0]+'"]').isChecked());
    assert(await inline.locator('input[name=selected][value="'+ids[1]+'"]').isChecked());
    await Promise.all([
      native.waitForURL(base+canonical),
      inline.getByRole('link',{name:'Закрыть',exact:true}).click(),
    ]);
    assert.equal(await inline.count(),0);
  } finally {await fallback.close();}
  await dialog.getByRole('link',{name:'Закрыть',exact:true}).click();
  console.log('TEAM_PICKER_BROWSER_OK own books, native modal, batch, member isolation, properties');
};
