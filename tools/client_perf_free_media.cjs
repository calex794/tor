'use strict';
// H-05/H-11: real free S3 browser script; synthetic verified source/image
// responses. Existing real PG/MinIO authorization tests remain mandatory.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const { createHash }=require('node:crypto');
const { execFileSync }=require('node:child_process');
const { chromium }=require('playwright');
const { png }=require('./client_perf_raster.cjs');
const { attachPageProbe, processSnapshot, writeReport }=require('./client_perf_metrics.cjs');
const SITE='http://127.0.0.1:3098';
const CHAPTER='103',VERSION='201';
const sourcePath='/api/v1/chapters/'+CHAPTER+'/free-grant';
const imagePath='/api/v1/chapters/'+CHAPTER+'/free-assets/';
const runtime=fs.readFileSync(path.join(__dirname,'../crates/web/assets/newboo-free-s3-reader.js'),'utf8');
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
const MAX_COUNT=12, MAX_PIXELS=32*1024*1024;
const fixtures=[
  {mode:'open',count:1,width:512,height:512,device:'mobile'},
  {mode:'restricted',count:12,width:2048,height:2048,device:'desktop'},
  {mode:'saved',count:64,width:512,height:512,device:'mobile'},
  {mode:'restricted',count:2,width:512,height:512,device:'desktop',denyOnce:true},
];

async function scenario(browser,session,f){
  const viewport=f.device==='mobile'?{width:390,height:844}:{width:1440,height:900};
  const items=Array.from({length:f.count},(_,i)=>({
    id:'00000000-0000-4000-8000-'+String(i+1).padStart(12,'0'),
    bytes:png(f.width,f.height,i+1,1),
  }));
  const byId=new Map(items.map(item=>[item.id,item]));
  const text='CLIENT-PERF-FREE-START\n\n'+items.map((item,i)=>
    '![Illustration '+(i+1)+'](asset:'+item.id+')').join('\n\n')+
    '\n\nCLIENT-PERF-FREE-END';
  const body=Buffer.from(text,'utf8');
  const html='<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">'+
    '<style>body{margin:0}article{max-width:760px;margin:auto}article p{margin:0 0 900px}'+
    'article img{display:block;max-width:100%;height:auto;min-height:32px}</style>'+
    '<article id="chapter-text" data-free-s3-chapter="'+CHAPTER+'" data-free-s3-version="'+VERSION+
    '" data-free-asset-source="1"'+(f.mode==='restricted'?' data-free-same-origin="1"':'')+
    (f.mode==='saved'?' data-free-s3-saved="1"':'')+'></article>';
  const context=await browser.newContext({viewport,deviceScaleFactor:1,serviceWorkers:'block'});
  try{
    const page=await context.newPage(),probe=await attachPageProbe(page);
    const requests=new Map();
    let sourceGets=0,external=0,active=0,peakActive=0,denied=0;
    let denialArrived;
    const denialWitness=new Promise(resolve=>{denialArrived=resolve;});
    page.on('request',req=>{if(new URL(req.url()).origin!==SITE)external++;});
    await page.route(SITE+'/__client-perf-free-media',route=>route.fulfill({
      status:200,contentType:'text/html; charset=utf-8',body:html}));
    await page.route(SITE+sourcePath+'?*',route=>{
      sourceGets++;
      const req=route.request(),q=new URL(req.url()).searchParams;
      assert.equal(req.method(),'GET');assert.equal(q.get('format'),'source');
      assert.equal(q.get('mode'),f.mode==='saved'?'saved':null);
      assert.equal(q.get('version_id'),f.mode==='saved'?VERSION:null);
      return route.fulfill({status:200,contentType:'text/plain; charset=utf-8',
        body,headers:{'cache-control':'no-store','x-tor-free-version-id':VERSION,
          'x-tor-free-size':String(body.length),'x-tor-free-sha256':sha(body)}});
    });
    await page.route(SITE+imagePath+'*?*',async route=>{
      const req=route.request(),url=new URL(req.url()),item=byId.get(url.pathname.split('/').at(-1));
      assert(item,'unexpected free image identity');assert.equal(req.method(),'GET');
      assert.equal(url.searchParams.get('version_id'),VERSION);
      assert.equal(url.searchParams.get('mode'),f.mode==='saved'?'saved':null);
      assert.equal(req.headers().referer,undefined);
      const n=(requests.get(item.id)||0)+1;requests.set(item.id,n);
      active++;peakActive=Math.max(peakActive,active);
      try{
        if(f.denyOnce&&item===items[0]&&n===1){
          denied++;
          await route.fulfill({status:404,body:''});
          denialArrived();
          return;
        }
        return await route.fulfill({status:200,contentType:'image/png',body:item.bytes,
          headers:{'cache-control':'no-store','cross-origin-resource-policy':'same-origin'}});
      }finally{active--;}
    });
    await page.goto(SITE+'/__client-perf-free-media');
    await page.addScriptTag({content:runtime});
    await page.waitForFunction(()=>document.querySelector('#chapter-text')?.textContent.includes('CLIENT-PERF-FREE-END'));
    const images=page.locator('#chapter-text img[data-free-asset-id]');
    assert.equal(await images.count(),f.count);
    const initial=await probe.snapshot('initial');
    let peakCount=0,peakPixels=0;
    async function sample(){
      const result=await images.evaluateAll(nodes=>{
        const loaded=nodes.filter(n=>n.hasAttribute('src')&&n.complete&&n.naturalWidth>0);
        return {count:loaded.length,pixels:loaded.reduce((sum,n)=>sum+n.naturalWidth*n.naturalHeight,0)};
      });
      peakCount=Math.max(peakCount,result.count);peakPixels=Math.max(peakPixels,result.pixels);
      assert(result.count<=MAX_COUNT,'settled live raster count exceeded');
      assert(result.pixels<=MAX_PIXELS,'settled live raster pixel budget exceeded');
      return result;
    }
    async function verify(index){
      const image=images.nth(index);
      await image.scrollIntoViewIfNeeded();
      await page.waitForFunction(({index,width,height})=>{
        const image=document.querySelectorAll('#chapter-text img[data-free-asset-id]')[index];
        return image?.hasAttribute('src')&&image.complete&&
          image.naturalWidth===width&&image.naturalHeight===height;
      },{index,width:f.width,height:f.height},{timeout:20000});
      // Decode promises and their accounting run before these checkpoints.
      await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
      assert.equal(await image.getAttribute('src'),imagePath+items[index].id+
        '?version_id='+VERSION+(f.mode==='saved'?'&mode=saved':''));
      assert.equal(await image.getAttribute('alt'),'Illustration '+(index+1));
      await sample();
    }
    if(f.denyOnce){
      await images.nth(0).scrollIntoViewIfNeeded();
      // Wait until the controlled denial actually arrived, not merely the
      // initial pre-load placeholder. No retry loop while still visible.
      await Promise.race([denialWitness,page.waitForTimeout(20000).then(()=>{
        throw Error('missing image denial witness');
      })]);
      await page.waitForFunction(()=>!document.querySelector('#chapter-text img')?.hasAttribute('src'));
      await page.waitForTimeout(150);
      assert.equal(requests.get(items[0].id),1);
      await verify(1);
      await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
      await verify(0);
      assert.equal(requests.get(items[0].id),2,'denied image not retried on re-entry');
    }else{
      let firstHeight;
      for(let index=0;index<f.count;index++){
        await verify(index);
        if(index===0)firstHeight=await images.nth(0).evaluate(n=>n.getBoundingClientRect().height);
      }
      if(f.count>MAX_COUNT||f.count*f.width*f.height>MAX_PIXELS){
        assert.equal(await images.nth(0).getAttribute('src'),null,'old image not evicted');
        const height=await images.nth(0).evaluate(n=>n.getBoundingClientRect().height);
        assert(Math.abs(height-firstHeight)<=2,'evicted image changed placeholder height');
        const old=requests.get(items[0].id);
        await verify(0);
        assert(requests.get(items[0].id)>old,'evicted image not re-fetched');
      }
    }
    assert.equal(requests.size,f.count,'not all source images exercised');
    assert(peakActive<=2,'free source request concurrency exceeded');
    const loaded=await probe.snapshot('traversed');
    const loadedProcesses=await processSnapshot(session);
    await page.evaluate(()=>window.dispatchEvent(new PageTransitionEvent('pagehide',{persisted:true})));
    await page.waitForFunction(()=>!document.querySelector('#chapter-text img[src]'));
    const afterHide=await probe.snapshot('after-pagehide',{gc:true});
    const hiddenProcesses=await processSnapshot(session);
    const before=[...requests.values()].reduce((sum,n)=>sum+n,0);
    await page.waitForTimeout(150);
    assert.equal([...requests.values()].reduce((sum,n)=>sum+n,0),before,'request started after pagehide');
    await page.evaluate(()=>window.dispatchEvent(new PageTransitionEvent('pageshow',{persisted:true})));
    await verify(0);
    assert([...requests.values()].reduce((sum,n)=>sum+n,0)>before,'restored page did not revalidate image source');
    assert.equal(sourceGets,1);assert.equal(external,0);
    return {...f,sourceGets,requests:[...requests.values()].reduce((sum,n)=>sum+n,0),
      peakActive,peakCount,peakPixels,denied,srcAfterHide:0,
      snapshots:[initial,loaded,afterHide],loadedProcesses,hiddenProcesses};
  }finally{await context.close();}
}
async function main(){
  const browser=await chromium.launch({headless:true});
  const report={schema:'tor.client-perf-free-media.v1',
    sha:execFileSync('git',['rev-parse','HEAD'],{encoding:'utf8'}).trim(),
    chromium:browser.version(),fixture:'actual free reader + synthetic verified source HTTP',
    limits:{count:MAX_COUNT,pixels:MAX_PIXELS},results:[]};
  try{
    const session=await browser.newBrowserCDPSession();
    for(const f of fixtures){
      console.log('TOR_CLIENT_PERF_FREE_MEDIA_CASE '+f.mode+' '+f.count+' '+f.device);
      report.results.push(await scenario(browser,session,f));
    }
    report.complete=true;
    console.log('TOR_CLIENT_PERF_FREE_MEDIA '+JSON.stringify(report.results.map(
      ({snapshots,loadedProcesses,hiddenProcesses,...r})=>r)));
  }finally{
    writeReport(process.env.TOR_CLIENT_PERF_DIR||'client-perf-report','free-media.json',report);
    await browser.close();
  }
}
main().catch(error=>{console.error(error.message);process.exitCode=1;});
