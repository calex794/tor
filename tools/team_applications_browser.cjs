// TEAM-07B: native recruitment, withdrawal and owner decision.
'use strict';
const assert=require('node:assert/strict');

module.exports=async function teamApplications(owner,applicant,guest,base,canonical,legacy) {
  const roster=base+canonical+'?tab=members';
  const command=base+legacy+'/applications';
  const guestPage=await guest.newPage();
  const submit=async(page,control)=>{
    const [response]=await Promise.all([
      page.waitForResponse(r=>r.request().method()==='POST'&&r.url()===command),
      page.waitForNavigation(),
      control.click(),
    ]);
    assert.equal(response.status(),303);
  };
  try {
    await owner.goto(base+legacy+'/books');
    const publish=owner.locator('form[action="'+legacy+'/publication"]').filter({has:owner.locator('[name=action][value=team_public]')});
    await Promise.all([owner.waitForNavigation(),publish.locator('button').click()]);
    await owner.goto(roster);
    await submit(owner,owner.getByRole('button',{name:'Открыть приём',exact:true}));
    await guestPage.goto(base+canonical);
    assert(await guestPage.getByRole('link',{name:'Войти, чтобы вступить'}).isVisible());
    assert.equal(await guestPage.locator('form[action$="/applications"]').count(),0);
    await applicant.goto(base+canonical);
    await submit(applicant,applicant.getByRole('button',{name:'Подать заявку',exact:true}));
    assert.equal(await applicant.locator('[data-own-application]').filter({hasText:'На рассмотрении'}).count(),1);
    await owner.goto(roster);
    assert.equal(await owner.locator('[data-team-application]').count(),1);
    for(const width of [390,1440]){
      await owner.setViewportSize({width,height:900});
      assert(await owner.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
    }
    await submit(applicant,applicant.getByRole('button',{name:'Отозвать заявку',exact:true}));
    await owner.reload();
    assert.equal(await owner.locator('[data-team-application]').count(),0);
    await applicant.goto(base+canonical);
    await submit(applicant,applicant.getByRole('button',{name:'Подать заявку',exact:true}));
    await owner.reload();
    await submit(owner,owner.getByRole('button',{name:'Закрыть приём',exact:true}));
    assert.equal(await owner.locator('[data-team-application]').count(),1);
    await submit(owner,owner.locator('[data-team-application]').getByRole('button',{name:'Принять',exact:true}));
    assert.equal(await owner.locator('[data-team-application]').count(),0);
    assert.equal(await owner.locator('[data-managed-member]').count(),2);
    await applicant.goto(base+'/me/teams');
    assert.equal(await applicant.locator('[data-own-application]').filter({hasText:'Принята'}).count(),1);
    assert.equal((await applicant.context().request.get(base+canonical+'?pick=true')).status(),200);
    await owner.goto(base+legacy+'/books');
    const unpublish=owner.locator('form[action="'+legacy+'/publication"]').filter({has:owner.locator('[name=action][value=team_private]')});
    await Promise.all([owner.waitForNavigation(),unpublish.locator('button').click()]);
    console.log('TEAM_APPLICATIONS_BROWSER_OK native apply, withdraw, close recruitment, approve');
  } finally {await guestPage.close();}
};
