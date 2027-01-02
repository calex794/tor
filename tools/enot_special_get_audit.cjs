'use strict';
const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// Visual evidence only, from real disposable PG HTTP fixtures.
// Credentials remain in the child process; no URLs, cookie values, or HTML in logs.
const assert=require('node:assert/strict');
const fs=require('node:fs/promises');
const path=require('node:path');
const {assertStyledPostForms}=require('./enot_form_roles.cjs');
const origin='http://127.0.0.1:3098';
const allowed=new Set([
  '/odmen/storage/g09', '/odmen/storage/s3', '/odmen/telegram/admin-test',
  '/layers/{layer_id}', '/me/refunds/swap', '/odmen/finance/refunds/user/{id}',
  '/odmen/mail/{id}', '/odmen/mail/book-rooms/{id}', '/odmen/mail/groups/{id}',
  '/odmen/mail/users/{user_id}', '/reader/{chapter_id}/comments/{comment_id}/report',
]);

function enabled(){
  if(process.env.GITHUB_ACTIONS!=='true'||!process.env.TOR_ENOT_AUDIT_SHOTS)return false;
  const db=new URL(process.env.TEST_DATABASE_URL||'');
  assert.equal(db.hostname,'127.0.0.1');
  assert.equal(db.port,'5432');
  assert.equal(db.pathname,'/tor_ci');
  assert.equal(db.username,'tor_app');
  assert.ok(['postgresql:','postgres:'].includes(db.protocol));
  const temp=process.env.RUNNER_TEMP;
  assert.ok(temp&&path.resolve(process.env.TOR_ENOT_AUDIT_SHOTS).startsWith(path.resolve(temp)+path.sep));
  return true;
}
function validate(id,actual){
  assert.ok(allowed.has(id));
  assert.ok(actual.startsWith('/')&&!actual.startsWith('//'));
  const url=new URL(origin+actual);
  assert.equal(url.origin,origin);
  assert.equal(url.hash,'');
  if(id==='/reader/{chapter_id}/comments/{comment_id}/report')
    assert.match(url.search,/^\?version_id=[1-9][0-9]*$/);
  else assert.equal(url.search,'');
  const template=id.split('/'), segments=url.pathname.split('/');
  assert.equal(template.length,segments.length);
  assert.ok(template.every((s,i)=>/^\{[^}]+\}$/.test(s)?/^[1-9][0-9]*$/.test(segments[i]):s===segments[i]));
}
async function capturePage(page,id,actual,width,height){
  if(!enabled())return;
  validate(id,actual);
  assert.equal(page.url(),origin+actual);
  assert.ok([1440,390].includes(width));
  await page.setViewportSize({width,height});
  await page.emulateMedia({colorScheme:'light'});
  await page.evaluate(()=>window.scrollTo(0,0));
  if(id==='/odmen/storage/g09'){
    await assertStyledPostForms(page,'main form[method="post"][action^="/odmen/storage/g09/"]','g09-'+width);
  }
  const out=process.env.TOR_ENOT_AUDIT_SHOTS;
  await fs.mkdir(out,{recursive:true});
  const slug=id.replace(/[^a-z0-9]+/g,'-').replace(/^-|-$/g,'');
  const filename='enot-special-'+(width===1440?'desktop':'mobile')+'-'+slug+'.png';
  await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, filename, console.error);
  if (manualVisualReviewEnabled()) await page.screenshot({path:path.join(out,filename),fullPage:false,
    mask:[page.locator('input[type=password]')],animations:'disabled',timeout:5000});
  // stderr: the S037 test consumes stdout as the exact confirmation form.
  console.error('ENOT_UI_SPECIAL '+JSON.stringify({screen_id:'GET '+id,width,height,...(manualVisualReviewEnabled()?{filename}:{}),result:manualVisualReviewEnabled()?'captured':'layout_checked'}));
}
async function assertSharedStyles(page){
  const found=await page.evaluate(()=>{
    const links=[...document.querySelectorAll('link[rel=stylesheet]')];
    const loaded=links.filter(link=>link.sheet!==null).map(link=>new URL(link.href).pathname);
    return links.length===loaded.length
      && ['/assets/site.css','/assets/site-ui.css'].every(path=>loaded.includes(path));
  });
  assert.equal(found,true,'audit requires the loaded shared stylesheets');
}
async function assertReportLayout(page){
  const card=page.locator('.auth-card');
  const select=card.getByLabel('Причина',{exact:true});
  const details=card.getByLabel('Обоснование (необязательно)',{exact:true});
  const submit=card.getByRole('button',{name:'Отправить жалобу'});
  assert.equal(await select.count(),1);
  assert.equal(await details.count(),1);
  assert.equal(await submit.count(),1);
  for(const scheme of ['light','dark']){
    await page.emulateMedia({colorScheme:scheme});
    for(const width of [320,390,768,1440]){
      await page.setViewportSize({width,height:900});
      const geometry=await card.evaluate(node=>{
        const bounds=node.getBoundingClientRect(), style=getComputedStyle(node);
        const left=bounds.left+parseFloat(style.borderLeftWidth)+parseFloat(style.paddingLeft);
        const right=bounds.right-parseFloat(style.borderRightWidth)-parseFloat(style.paddingRight);
        const controls=[node.querySelector('#report-reason'),node.querySelector('#report-details'),
          node.querySelector('button[type=submit]')];
        return {
          fits:controls.every(control=>{
            const rect=control.getBoundingClientRect();
            return rect.width>0&&rect.height>=40&&rect.left>=left-1&&rect.right<=right+1;
          }),
          vertical:controls.every((control,i)=>i===0||
            control.getBoundingClientRect().top>=controls[i-1].getBoundingClientRect().bottom),
          font:parseFloat(getComputedStyle(controls[0]).fontSize),
          overflow:document.documentElement.scrollWidth>document.documentElement.clientWidth+1
        };
      });
      assert.ok(geometry.fits&&geometry.vertical&&!geometry.overflow,'report layout '+scheme+' '+width);
      assert.equal(geometry.font,16);
    }
  }
  await select.focus();
  assert.ok(await select.evaluate(node=>document.activeElement===node));
  await page.emulateMedia({colorScheme:'light'});
}
module.exports=capturePage;
module.exports.enabled=enabled;
module.exports.assertSharedStyles=assertSharedStyles;

async function main(){
  if(!enabled())return;
  const targets=JSON.parse(process.env.ENOT_UI_SPECIAL_TARGETS||'[]');
  assert.ok(Array.isArray(targets)&&targets.length>0&&targets.length<=4);
  for(const [id,actual] of targets)validate(id,actual);
  const cookie=process.env.ENOT_UI_SPECIAL_COOKIE||'';
  const cookies=cookie.split('; ').map(pair=>{
    const i=pair.indexOf('='),name=pair.slice(0,i),value=pair.slice(i+1);
    assert.ok(['tor-dev-session','tor-dev-csrf'].includes(name));
    assert.match(value,/^[A-Za-z0-9_-]+$/);
    return {name,value,url:origin};
  });
  assert.ok(cookies.some(c=>c.name==='tor-dev-session'));
  const {chromium}=require('playwright');
  const browser=await chromium.launch({headless:true});
  try{
    const context=await browser.newContext({viewport:{width:1440,height:900}});
    if(targets.every(([id])=>id.startsWith('/odmen/storage/')||id==='/odmen/telegram/admin-test')){
      await context.route('**/*',route=>{
        const request=route.request(), url=new URL(request.url());
        return request.method()==='GET'&&url.origin===origin
          ?route.continue():route.abort();
      });
    }
    await context.addCookies(cookies);
    for(const [id,actual] of targets){
      const page=await context.newPage();
      try{
        const response=await page.goto(origin+actual,{waitUntil:'load',timeout:10000});
        assert.equal(response.status(),200);
        assert.ok(response.headers()['content-type']?.includes('text/html'));
        assert.equal(page.url(),origin+actual);
        if(id.startsWith('/odmen/storage/')){
          assert.match(response.headers()['cache-control']||'',/\bno-store\b/);
          assert.equal(await page.locator('h1').count(),1);
          if(id.endsWith('/g09')){
            assert.match(await page.locator('h1').innerText(),/G-09/);
            assert.equal(await page.locator('.site-header a[href="/login"]').count(),0);
            assert.equal(await page.locator('.site-header .site-account-menu__trigger').count(),1);
          }else assert.equal(await page.locator('input[type=password][name=access_key_id]').count(),1);
          await assertSharedStyles(page);
        }
        if(id==='/odmen/telegram/admin-test'){
          assert.match(response.headers()['cache-control']||'',/\bno-store\b/);
          assert.equal(await page.locator('h1').count(),1);
          assert.equal(await page.locator('[data-testid="panda-test-status"]').innerText(),'Ожидает отправки');
          assert.equal(await page.locator('form[method="post"][action="/odmen/telegram/admin-test"] button[value="enqueue"]').count(),1);
          await assertSharedStyles(page);
        }
        if(id==='/reader/{chapter_id}/comments/{comment_id}/report'){
          await assertSharedStyles(page);
          await assertReportLayout(page);
        }
        // One authenticated GET per route. Resize the same response, so
        // immutable administrative access audits advance exactly once.
        await capturePage(page,id,actual,1440,900);
        await capturePage(page,id,actual,390,844);
      }finally{await page.close();}
    }
  }finally{await browser.close();}
}
if(require.main===module)main().catch(error=>{
  console.error('ENOT special capture failed: '+error.name);process.exitCode=1;
});
