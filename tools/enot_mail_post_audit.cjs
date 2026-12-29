'use strict';
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// Visual replay of HTML already returned by two successful loopback fixture POSTs.
// No HTML, credentials, or form values are printed or written as artifacts.
const assert=require('node:assert/strict');
const fs=require('node:fs/promises');
const path=require('node:path');
const {enabled,assertSharedStyles}=require('./enot_special_get_audit.cjs');
const routes=['/odmen/system-mail/activation/review','/odmen/system-mail/activation/confirm'];

async function main(){
  if(!enabled())return;
  const origin=process.argv[2]||'';
  assert.match(origin,/^http:\/\/127\.0\.0\.1:[1-9]\d{0,4}$/);
  const chunks=[];
  let size=0;
  for await(const chunk of process.stdin){
    size+=chunk.length;
    assert.ok(size<=1024*1024);
    chunks.push(chunk);
  }
  const pages=JSON.parse(Buffer.concat(chunks).toString('utf8'));
  assert.ok(Array.isArray(pages)&&pages.length===2);
  assert.ok(pages.every(html=>typeof html==='string'&&html.length>0));
  const out=process.env.TOR_ENOT_AUDIT_SHOTS;
  await fs.mkdir(out,{recursive:true});
  const {chromium}=require('playwright');
  const browser=await chromium.launch({headless:true});
  try{
    const context=await browser.newContext({javaScriptEnabled:false,serviceWorkers:'block',colorScheme:'light'});
    for(const [index,routePath] of routes.entries()){
      const page=await context.newPage();
      let replayed=false;
      try{
        await page.route('**/*',async route=>{
          const request=route.request(), url=new URL(request.url());
          if(request.method()!=='GET'||url.origin!==origin)return route.abort();
          if(!replayed&&request.isNavigationRequest()&&url.href===origin+routePath){
            replayed=true;
            return route.fulfill({status:200,contentType:'text/html; charset=utf-8',body:pages[index]});
          }
          if(!request.isNavigationRequest()&&url.pathname.startsWith('/assets/'))return route.continue();
          return route.abort();
        });
        const response=await page.goto(origin+routePath,{waitUntil:'load',timeout:10000});
        assert.ok(replayed);
        assert.equal(response.status(),200);
        assert.equal(page.url(),origin+routePath);
        await assertSharedStyles(page);
        assert.equal(await page.locator('.site-header a[href="/login"]').count(),0);
        assert.equal(await page.locator('.site-header .site-account-menu__trigger').count(),1);
        assert.equal(await page.locator('.site-header input[name=csrf_token]').count(),0);
        assert.equal(await page.locator('.admin-shell__content .book-section-card h1').count(),1);
        if(index===0)assert.equal(await page.locator('input[name=challenge]').count(),1);
        else assert.equal(await page.getByText('SMTP принял письмо',{exact:false}).first().isVisible(),true);
        for(const [kind,width,height] of [['desktop',1440,900],['mobile',390,844]]){
          await page.setViewportSize({width,height});
          const fits=await page.locator('.admin-shell__content').evaluate(content=>{
            const viewport=document.documentElement;
            return viewport.scrollWidth<=viewport.clientWidth+1 &&
              content.scrollWidth<=content.clientWidth+1;
          });
          assert.ok(fits,'mail activation must fit the viewport at '+width);
          const filename='enot-success-post-'+kind+routePath.replaceAll('/','-')+'.png';
          await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, filename);
          if (manualVisualReviewEnabled()) await page.screenshot({path:path.join(out,filename),fullPage:false,
            mask:[page.locator('input:not([type=hidden])')],animations:'disabled',timeout:5000});
        }
      }finally{await page.close();}
    }
  }finally{await browser.close();}
}
main().catch(error=>{
  console.error('ENOT mail visual capture failed: '+error.name);process.exitCode=1;
});
