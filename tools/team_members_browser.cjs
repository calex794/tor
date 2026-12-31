// TEAM-06: native owner visibility actions and participant withdrawal.
'use strict';
const assert=require('node:assert/strict');

module.exports=async function teamMembers(owner,member,guest,base,canonical,legacy) {
  const roster=base+canonical+'?tab=members';
  const guestPage=await guest.newPage();
  try {
    await owner.goto(base+legacy+'/books');
    const publish=owner.locator('form[action="'+legacy+'/publication"]').filter({has:owner.locator('[name=action][value=team_public]')});
    await Promise.all([owner.waitForNavigation(),publish.locator('button').click()]);
    await owner.goto(roster);
    assert.equal(await owner.locator('[data-managed-member]').count(),2);
    const participant=owner.locator('[data-managed-member]').filter({has:owner.locator('form[action$="/remove"]')});
    assert.equal(await participant.count(),1);
    const id=await participant.getAttribute('data-managed-member');
    const switcher=participant.getByRole('switch');
    const submit=async control=>{
      const [response]=await Promise.all([
        owner.waitForResponse(r=>r.request().method()==='POST'&&r.url()===base+legacy+'/publication'),
        owner.waitForNavigation(),
        control.click(),
      ]);
      assert.equal(response.status(),303);
    };
    await submit(owner.getByRole('button',{name:'Скрыть всех',exact:true}));
    assert.equal(await switcher.getAttribute('aria-checked'),'false');
    await guestPage.goto(roster);
    assert.equal(await guestPage.locator('[data-team-member]').count(),0);
    assert.equal(await guestPage.locator('[data-managed-member]').count(),0);
    await submit(switcher);
    assert.equal(await switcher.getAttribute('aria-checked'),'true');
    await guestPage.reload();
    assert.equal(await guestPage.locator('[data-team-member="'+id+'"]').count(),1);
    await submit(owner.getByRole('button',{name:'Показать всех',exact:true}));
    await guestPage.reload();
    assert.equal(await guestPage.locator('[data-team-member]').count(),2);
    for(const width of [390,1440]){
      await owner.setViewportSize({width,height:900});
      assert(await owner.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
    }
    await member.goto(roster);
    assert.equal(await member.locator('[data-managed-member]').count(),0);
    assert.equal(await member.getByRole('switch').count(),0);
    await member.locator('.team-roster__leave summary').click();
    await Promise.all([
      member.waitForURL(base+'/me/teams'),
      member.getByRole('button',{name:'Подтвердить выход',exact:true}).click(),
    ]);
    await owner.reload();
    assert.equal(await owner.locator('[data-managed-member="'+id+'"]').count(),0);
    await guestPage.reload();
    assert.equal(await guestPage.locator('[data-team-member="'+id+'"]').count(),0);
    assert.equal((await member.context().request.get(base+canonical+'?pick=true')).status(),404);
    await owner.goto(base+legacy+'/books');
    const unpublish=owner.locator('form[action="'+legacy+'/publication"]').filter({has:owner.locator('[name=action][value=team_private]')});
    await Promise.all([owner.waitForNavigation(),unpublish.locator('button').click()]);
    console.log('TEAM_MEMBERS_BROWSER_OK visibility, guest privacy, native leave');
  } finally {await guestPage.close();}
};
