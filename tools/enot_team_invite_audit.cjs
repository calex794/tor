'use strict';
// Existing synthetic owner and recipient; capture receipt and pending invite.
// Never accept an invite or publish a credential, URL or bearer in the log.
const assert=require('node:assert/strict');
const observed=require('./enot_observed_audit.cjs');
const {assertStyledPostForms}=require('./enot_form_roles.cjs');
module.exports=async function teamInviteAudit(owner,recipient,base,out,teamPath,email){
  const capture=process.env.GITHUB_ACTIONS==='true';
  assert.equal(base,'http://127.0.0.1:3098');
  assert.match(teamPath,/^\/me\/teams\/[1-9][0-9]*$/);
  assert.match(email,/^b-browser-[a-zA-Z0-9_.-]+@example\.invalid$/);
  const a=await owner.newPage(),b=await recipient.newPage();
  a.setDefaultTimeout(5000);b.setDefaultTimeout(5000);
  a.setDefaultNavigationTimeout(6000);b.setDefaultNavigationTimeout(6000);
  try{
    assert.equal((await a.goto(base+teamPath)).status(),200);
    const form=a.locator('form[action="'+teamPath+'/invites"]');
    await form.locator('[name=recipient_email]').fill(email);
    const response=a.waitForResponse(r=>r.url()===base+teamPath+'/invites'&&r.request().method()==='POST');
    await form.getByRole('button',{name:'Создать приглашение',exact:true}).click();
    const receipt=await response;
    assert.equal(receipt.status(),200);
    await a.waitForURL(base+teamPath+'/invites');
    assert.equal(await a.locator('.site-header a[href="/login"]').count(),0);
    assert.equal(await a.locator('.site-header .site-account-menu__trigger').count(),1);
    assert.equal(await a.locator('main .book-section-card #team-invite-title').count(),1);
    const optional=a.getByText('Дополнительная ссылка приглашения',{exact:true});
    await optional.click();
    const link=a.getByRole('link',{name:'Ссылка приглашения',exact:true});
    const href=await link.getAttribute('href');
    assert.ok(/^\/me\/teams\/invites\/[A-Za-z0-9_-]{43}$/.test(href||''));
    await optional.click();
    assert.equal((await b.goto(base+'/me/teams')).status(),200);
    const inbox=b.locator('#team-invites');
    assert(await inbox.isVisible());
    assert.equal(await inbox.locator('form[action^="/me/teams/invites/inbox-"][action$="/accept"]').count(),1);
    assert.equal(await inbox.locator('form[action^="/me/teams/invites/inbox-"][action$="/decline"]').count(),1);
    assert.equal(await inbox.locator('a[href="'+href+'"]').count(),0);
    for(const width of [390,1440]){
      await b.setViewportSize({width,height:900});
      assert(await b.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
    }
    const invite=await b.goto(base+href);
    assert.equal(invite.status(),200);
    if(capture) {
      for(const [name,width,height] of [['desktop',1440,900],['mobile',390,844]]){
        await observed(a,receipt,'POST /me/teams/{id}/invites',out,name,width,height);
        await observed(b,invite,'GET /me/teams/invites/{token}',out,name,width,height);
        assert.equal(await b.locator('main form[method="post"][action*="/me/teams/invites/"]').count(),2);
        await assertStyledPostForms(b,'main form[method="post"][action*="/me/teams/invites/"]','team-invite-'+width);
      }
    }
    // Return the proof in memory only, after auditing the pending invitation.
    // The calling TEAM-05 scenario, not this audit, may accept it.
    return href;
  }catch(error){
    console.log('ENOT_UI_FIXTURE '+JSON.stringify({fixture:'team-invite',result:'fixture_error',error_type:error.name}));
    throw new Error('Required team invitation fixture or shared control contract failed');
  }finally{await a.close();await b.close();}
};
