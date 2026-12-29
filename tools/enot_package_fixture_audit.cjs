'use strict';
// Disposable unpublished synthetic package only; no offer or access grant.
const assert=require('node:assert/strict');
const capture=require('./enot_reader_audit.cjs');
module.exports=async function packageAudit(context,base,out,name,width,height){
  if(process.env.GITHUB_ACTIONS!=='true')return;
  assert.equal(base,'http://127.0.0.1:3098');
  await capture(context,base,out,name,width,height,[
    ['/me/layers','/me/layers'],['/me/layers/new','/me/layers/new'],
  ],'existing-author');
  const page=await context.newPage();
  page.setDefaultTimeout(5000);
  page.setDefaultNavigationTimeout(6000);
  // Record only bounded phase/status diagnostics; do not retry a create POST.
  let phase='open-form', formHttp=null, submitHttp=null, clickDone=false, redirectDone=false;
  page.on('response',response=>{
    if(response.url()===base+'/me/layers/new' && response.request().method()==='POST')
      submitHttp=response.status();
  });
  try{
    formHttp=(await page.goto(base+'/me/layers/new')).status();
    assert.equal(formHttp,200);
    phase='fill-title';
    const form=page.locator('form[action="/me/layers/new"]');
    await form.locator('[name=title]').fill('Черновик пакета для осмотра '+name);
    phase='submit-and-redirect';
    await Promise.all([page.waitForURL(/\/me\/layers\/[1-9][0-9]*\/books$/).then(()=>{redirectDone=true;}),
      form.locator('button[type=submit]').click().then(()=>{clickDone=true;})]);
    phase='verify-target';
    const target=new URL(page.url()).pathname;
    assert.match(target,/^\/me\/layers\/[1-9][0-9]*\/books$/);
    phase='capture-created-package';
    await capture(context,base,out,name,width,height,[
      ['/me/layers/{layer_id}/books',target],
      ['/me/layers/{layer_id}/sales',target.replace(/\/books$/,'/sales')],
    ],'existing-author');
    return;
  }catch(error){
    for(const id of ['/me/layers/{layer_id}/books','/me/layers/{layer_id}/sales'])
      console.log('ENOT_UI_CAPTURE '+JSON.stringify({screen_id:'GET '+id,width,
        fixture:'existing-author',result:'fixture_error',error_type:error.name,
        phase,form_http:formHttp,submit_http:submitHttp,click_done:clickDone,redirect_done:redirectDone}));
  }finally{await page.close();}
  throw new Error('Required package fixture or sales layout failed');
};
