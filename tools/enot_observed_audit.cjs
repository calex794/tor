'use strict';
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// Capture a verified navigation without repeating POST, reissuing grants or
// logging bearer URLs. Only disposable runner artifacts may be written.
const assert=require('node:assert/strict');
const fs=require('node:fs/promises');
const path=require('node:path');
const allowed=new Set([
  'POST /me/teams/{id}/invites',
  'GET /me/teams/invites/{token}',
  'GET /read/layer/{chapter_id}',
  'GET /read/layer/free/{id}',
]);

module.exports=async function observed(page,response,id,out,name,width,height,mask=[]) {
  if(process.env.GITHUB_ACTIONS!=='true'||!out)return;
  const record={screen_id:id,width,height,fixture:'observed-ci-fixture'};
  try {
    assert.ok(allowed.has(id));
    assert.match(name,/^(desktop|mobile)$/);
    assert.ok([1440,390].includes(width));
    const temp=process.env.RUNNER_TEMP;
    assert.ok(temp&&path.resolve(out).startsWith(path.resolve(temp)+path.sep));
    const [method,template]=id.split(' ');
    const url=new URL(page.url());
    assert.equal(url.origin,'http://127.0.0.1:3098');
    assert.equal(response.status(),200);
    assert.equal(response.request().method(),method);
    assert.equal(response.url(),page.url());
    assert.ok(response.headers()['content-type']?.includes('text/html'));
    assert.equal(url.search,'');assert.equal(url.hash,'');
    const parts=template.split('/'),actual=url.pathname.split('/');
    assert.equal(parts.length,actual.length);
    assert.ok(parts.every((segment,i)=>segment==='{token}'?
      /^[A-Za-z0-9_-]{43}$/.test(actual[i]):
      /^\{[^}]+\}$/.test(segment)?/^[1-9][0-9]*$/.test(actual[i]):segment===actual[i]));
    const viewport=page.viewportSize();
    if(viewport?.width!==width||viewport?.height!==height)await page.setViewportSize({width,height});
    await page.emulateMedia({colorScheme:'light'});
    await page.evaluate(()=>window.scrollTo(0,0));
    const layout=await page.evaluate(()=>({
      scroll_width:document.documentElement.scrollWidth,
      viewport:document.documentElement.clientWidth,
      page_height:document.documentElement.scrollHeight,
      headings:document.querySelectorAll('h1').length,
      account_shell:!!document.querySelector('.account-sidebar'),
    }));
    const slug=id.toLowerCase().replace(/[^a-z0-9]+/g,'-').replace(/^-|-$/g,'');
    const filename='enot-observed-'+name+'-'+slug+'.png';
    await fs.mkdir(out,{recursive:true});
    await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, filename);
    if (manualVisualReviewEnabled()) await page.screenshot({path:path.join(out,filename),fullPage:false,
      mask,animations:'disabled',timeout:5000});
    console.log('ENOT_UI_CAPTURE '+JSON.stringify({...record,http:200,result:manualVisualReviewEnabled()?'captured':'layout_checked',...(manualVisualReviewEnabled()?{filename}:{}),...layout}));
  }catch(error){
    console.log('ENOT_UI_CAPTURE '+JSON.stringify({...record,result:'browser_error',error_type:error.name}));
  }
};
