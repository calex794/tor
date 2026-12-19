'use strict';
// Actual Rust HTTP and private MinIO through the existing purchased reader.
// Use the established browser fixture's authenticated page; no route mocks.
const assert=require('node:assert/strict');
const {attachPageProbe}=require('./client_perf_metrics.cjs');
const SITE='http://127.0.0.1:3098';
const COUNT=10,SIDE=2048,PIXELS=32*1024*1024,BYTES=16*1024*1024;
async function verifyScale(page,fixture,viewport){
  assert.equal(fixture.scale_assets.length,COUNT);
  const assets=fixture.scale_assets;
  assert.equal(new Set(assets).size,COUNT);
  assert(assets.every(id=>/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(id)));
  assert.match(fixture.purchase,/^[1-9]\d*$/);
  const verified=new Map(), prefix='/api/v1/reader/chapters/'+fixture.chapter+'/assets/';
  let external=0,bad=0;
  page.on('request',req=>{
    if(new URL(req.url()).origin!==SITE)external++;
  });
  page.on('response',reply=>{
    const url=new URL(reply.url());
    if(!url.pathname.startsWith(prefix)||!url.pathname.endsWith('/delivery-grants'))return;
    const id=url.pathname.split('/').at(-2),headers=reply.headers();
    if(!assets.includes(id)||reply.status()!==200||
       headers['content-type']!=='image/png'||headers['cache-control']!=='private, no-store'||
       headers['cross-origin-resource-policy']!=='same-origin'||
       headers['x-tor-paid-object-id']!==id||headers['x-tor-paid-version-id']!==fixture.version){
      bad++;
      return;
    }
    verified.set(id,(verified.get(id)||0)+1);
  });
  const probe=await attachPageProbe(page);
  await page.addInitScript(pixelCount=>{
    const create=URL.createObjectURL.bind(URL),revoke=URL.revokeObjectURL.bind(URL);
    const live=new Map();
    let created=0,revoked=0,bytes=0,peakCount=0,peakBytes=0,peakPixels=0;
    URL.createObjectURL=object=>{
      const url=create(object);
      if(object instanceof Blob&&object.type.startsWith('image/')){
        live.set(url,object.size);created++;bytes+=object.size;
        peakCount=Math.max(peakCount,live.size);
        peakPixels=Math.max(peakPixels,live.size*pixelCount);
        peakBytes=Math.max(peakBytes,bytes);
      }
      return url;
    };
    URL.revokeObjectURL=url=>{
      if(live.has(url)){bytes-=live.get(url);live.delete(url);revoked++;}
      return revoke(url);
    };
    window.__clientPerfRealMedia=()=>({count:live.size,created,revoked,bytes,
      peakCount,peakBytes,peakPixels});
  },SIDE*SIDE);
  const response=await page.goto(SITE+'/read/paid/'+fixture.chapter+'?purchase_id='+fixture.purchase);
  assert.equal(response.status(),200);
  assert(!(await response.text()).includes('CLIENT-PERF-REAL-PAID'),'paid shell exposes body');
  const selector='[data-paid-content] .reader-content__image-frame';
  await page.waitForFunction(({selector,count})=>document.querySelectorAll(selector).length===count,
    {selector,count:COUNT},{timeout:30000});
  await require('./client_perf_real_paid_toc.cjs').verifyToc(page,fixture,viewport);
  const frames=page.locator(selector);
  const stats=()=>page.evaluate(()=>window.__clientPerfRealMedia());
  async function visit(index){
    await frames.nth(index).scrollIntoViewIfNeeded();
    await page.waitForFunction(({selector,index,side})=>{
      const frame=document.querySelectorAll(selector)[index],image=frame?.querySelector('img');
      return frame?.classList.contains('is-loaded')&&image?.complete&&
        image.naturalWidth===side&&image.naturalHeight===side&&image.src.startsWith('blob:');
    },{selector,index,side:SIDE},{timeout:30000});
    assert.equal(await frames.nth(index).locator('img').getAttribute('alt'),'Image '+(index+1));
    const s=await stats();
    assert(s.peakCount<=8&&s.peakPixels<=PIXELS&&s.peakBytes<=BYTES,'real raster budget');
  }
  for(let i=0;i<COUNT;i++)await visit(i);
  assert.equal(verified.size,COUNT,'not all real S3-backed raster responses witnessed');
  const traversed=await stats();
  assert(traversed.revoked>0,'pixel budget never exercised');
  assert.equal(await frames.first().locator('img').count(),0,'old raster not evicted');
  const first=verified.get(assets[0]);
  await visit(0);
  assert(verified.get(assets[0])>first,'real evicted asset not fetched again');
  const before=await probe.snapshot('real-paid-traversed');
  // Explicit handler witness, not a claim that Chromium restored BFCache.
  await page.evaluate(()=>window.dispatchEvent(new Event('pagehide')));
  const after=await stats();
  assert.equal(after.count,0);assert.equal(after.bytes,0);
  assert.equal(after.created,after.revoked,'real raster URL cleanup');
  assert(after.peakPixels<=PIXELS&&after.peakBytes<=BYTES);
  await page.waitForTimeout(100);
  assert.equal((await stats()).created,after.created,'new image after dismissal');
  assert.equal(bad,0);assert.equal(external,0,'verified reader made external requests');
  const final=await probe.snapshot('real-paid-pagehide',{gc:true});
  console.log('TOR_CLIENT_PERF_REAL_PAID_MEDIA '+JSON.stringify({
    device:viewport.width<500?'mobile':'desktop',count:COUNT,width:SIDE,height:SIDE,
    verifiedImages:verified.size,verifiedResponses:[...verified.values()].reduce((a,b)=>a+b,0),
    peakCount:after.peakCount,peakPixels:after.peakPixels,peakBytes:after.peakBytes,
    created:after.created,revoked:after.revoked,liveAfterHide:after.count,
    heapBeforeHide:before.heap.usedSize,heapAfterHide:final.heap.usedSize,
    domBeforeHide:before.dom.nodes,domAfterHide:final.dom.nodes,
  }));
}
module.exports={verifyScale};
