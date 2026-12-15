'use strict';
// H-05/H-11: actual served paid module, synthetic verified-image transport.
// Real PG/MinIO authorization and tamper tests remain separate requirements.
const assert = require('node:assert/strict');
const { createHash, createCipheriv } = require('node:crypto');
const { deflateSync } = require('node:zlib');
const { execFileSync } = require('node:child_process');
const { chromium } = require('playwright');
const { attachPageProbe, processSnapshot, writeReport } = require('./client_perf_metrics.cjs');
const SITE = 'http://127.0.0.1:3098', S3 = 'http://127.0.0.1:9000';
const fixtureURL = SITE + '/__client-perf-media';
const CHAPTER = '103', VERSION = '201', PURCHASE = '501', CSRF = 'c'.repeat(43);
const MAX_PIXELS = 32 * 1024 * 1024, MAX_BYTES = 16 * 1024 * 1024, MAX_COUNT = 12;
const sha = data => createHash('sha256').update(data).digest('hex');
const crcTable = Uint32Array.from({ length:256 }, (_, value) => {
  for (let i=0;i<8;i++) value = (value >>> 1) ^ ((value & 1) ? 0xedb88320 : 0);
  return value >>> 0;
});
function chunk(name, data) {
  const body = Buffer.concat([Buffer.from(name,'ascii'),data]);
  let crc = 0xffffffff;
  for (const value of body) crc = (crc >>> 8) ^ crcTable[(crc ^ value) & 255];
  const size=Buffer.alloc(4), tail=Buffer.alloc(4);
  size.writeUInt32BE(data.length); tail.writeUInt32BE((crc ^ 0xffffffff) >>> 0);
  return Buffer.concat([size,body,tail]);
}
function png(width,height,index,level) {
  // Synthetic grayscale raster with distinct pixels per asset; compression
  // level zero exercises compressed-byte admission separately from pixel count.
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width,0);header.writeUInt32BE(height,4);
  header[8]=8;header[9]=0;
  const rows=Buffer.alloc((width+1)*height);
  rows[1]=index;
  return Buffer.concat([Buffer.from('89504e470d0a1a0a','hex'),chunk('IHDR',header),
    chunk('IDAT',deflateSync(rows,{level})),chunk('IEND',Buffer.alloc(0))]);
}
function asset(caseInfo,index) {
  const id='00000000-0000-4000-8000-'+String(index).padStart(12,'0');
  const bytes=png(caseInfo.width,caseInfo.height,index,caseInfo.level);
  const digest=sha(bytes);
  const result={id,bytes,digest};
  if(caseInfo.transport==='s3'){
    // Test-only key, distinct nonce per asset, never written into reports.
    const key=Buffer.alloc(32,47),nonce=Buffer.alloc(12);
    nonce.writeUInt32BE(index,8);
    const aad=Buffer.from('tor.encrypted.asset.v1\n'+CHAPTER+'\n'+VERSION+'\n'+id+'\n'+digest+'\n');
    const cipher=createCipheriv('aes-256-gcm',key,nonce);
    cipher.setAAD(aad);
    result.ciphertext=Buffer.concat([cipher.update(bytes),cipher.final(),cipher.getAuthTag()]);
    result.content={ciphertext_url:S3+'/tor-private-chapter-ci/private/chapter-assets/'+id+
      '.enc?X-Amz-Signature='+'a'.repeat(64),object_sha256:sha(result.ciphertext),
      cipher:'AES-256-GCM',codec:'none',nonce_b64u:nonce.toString('base64url'),
      aad_b64u:aad.toString('base64url'),dek_b64u:key.toString('base64url')};
  }
  return result;
}
const fixtures=[
  {name:'one',transport:'verified',count:1,width:512,height:512,level:1,device:'mobile'},
  {name:'pixel-budget',transport:'verified',count:12,width:2048,height:2048,level:1,device:'desktop'},
  {name:'byte-budget',transport:'verified',count:6,width:2048,height:2048,level:0,device:'mobile'},
  {name:'count-budget',transport:'verified',count:64,width:512,height:512,level:1,device:'desktop'},
  {name:'encrypted-pixel-budget',transport:'s3',count:12,width:2048,height:2048,level:1,device:'mobile'},
];
const markup='<!doctype html><html lang="ru"><head><meta charset="utf-8">'+
  '<meta name="viewport" content="width=device-width, initial-scale=1">'+
  '<link rel="stylesheet" href="/assets/site.css"><link rel="stylesheet" href="/assets/newboo.css">'+
  '<style>body{margin:0} #media-root{max-width:760px;margin:auto} '+
  '#media-root .reader-paid__image-block{margin-block:900px}</style></head>'+
  '<body><main id="media-root" class="reader-paid"><article id="media-article"></article></main></body></html>';

async function scenario(browser,session,f) {
  const viewport=f.device==='mobile'?{width:390,height:844}:{width:1440,height:900};
  const items=Array.from({length:f.count},(_,i)=>asset(f,i+1));
  const byId=new Map(items.map(item=>[item.id,item]));
  const requests=new Map();
  let s3Gets=0;
  const context=await browser.newContext({viewport,deviceScaleFactor:1,serviceWorkers:'block'});
  try {
    const page=await context.newPage();
    const probe=await attachPageProbe(page);
    await page.addInitScript(pixels=>{
      const create=URL.createObjectURL.bind(URL),revoke=URL.revokeObjectURL.bind(URL);
      const live=new Map();let bytes=0,created=0,revoked=0,peakCount=0,peakBytes=0,peakPixels=0;
      URL.createObjectURL=object=>{
        const url=create(object);
        if(object instanceof Blob && object.type.startsWith('image/')){
          live.set(url,object.size);bytes+=object.size;created++;
          peakCount=Math.max(peakCount,live.size);peakBytes=Math.max(peakBytes,bytes);
          peakPixels=Math.max(peakPixels,live.size*pixels);
        }
        return url;
      };
      URL.revokeObjectURL=url=>{
        if(live.has(url)){bytes-=live.get(url);live.delete(url);revoked++;}
        return revoke(url);
      };
      window.__clientMediaStats=()=>({count:live.size,bytes,pixels:live.size*pixels,
        created,revoked,peakCount,peakBytes,peakPixels});
    },f.width*f.height);
    await page.route(fixtureURL,route=>route.fulfill({status:200,contentType:'text/html; charset=utf-8',
      headers:{'cache-control':'no-store','content-security-policy':"default-src 'none'; script-src 'self'; "+
        "style-src 'self' 'unsafe-inline'; img-src 'self' blob:; connect-src 'self' "+S3+"; base-uri 'none'"},
      body:markup}));
    await page.route(SITE+'/api/v1/reader/chapters/103/assets/*/delivery-grants',async route=>{
      const req=route.request(),id=new URL(req.url()).pathname.split('/').at(-2),item=byId.get(id);
      assert(item,'unexpected fixture asset');assert.equal(req.method(),'POST');
      assert.equal(req.headers()['x-csrf-token'],CSRF);
      assert.deepEqual(req.postDataJSON(),{purchase_id:PURCHASE});
      requests.set(id,(requests.get(id)||0)+1);
      if(f.transport==='verified'){
        assert.equal(req.headers()['x-tor-paid-version-id'],VERSION);
        return route.fulfill({status:200,contentType:'image/png',body:item.bytes,
          headers:{'cache-control':'private, no-store','cross-origin-resource-policy':'same-origin',
            'x-tor-paid-chapter-id':CHAPTER,'x-tor-paid-version-id':VERSION,'x-tor-paid-object-id':id,
            'x-tor-paid-asset-size':String(item.bytes.length),'x-tor-paid-asset-sha256':item.digest}});
      }
      return route.fulfill({status:200,contentType:'application/json',
        body:JSON.stringify({schema:'tor.paid_asset_delivery.v1',chapter_id:CHAPTER,
          version_id:VERSION,object_id:id,expires_at:new Date(Date.now()+90000).toISOString(),
          content:item.content})});
    });
    await page.route(S3+'/**',route=>{
      assert.equal(f.transport,'s3');
      const req=route.request(),id=new URL(req.url()).pathname.split('/').at(-1).replace(/\.enc$/,'');
      const item=byId.get(id);assert(item);
      assert.equal(req.method(),'GET');assert.equal(req.headers().referer,undefined);s3Gets++;
      return route.fulfill({status:200,contentType:'application/octet-stream',body:item.ciphertext,
        headers:{'access-control-allow-origin':SITE,'content-length':String(item.ciphertext.length)}});
    });
    const response=await page.goto(fixtureURL,{waitUntil:'load'});
    assert.equal(response.status(),200);
    const initial=await probe.snapshot('before-images');
    await page.evaluate(async ({ids,transport,chapter,version,purchase,csrf,s3})=>{
      const module=await import('/assets/newboo-paid-reader.mjs');
      const root=document.querySelector('#media-root');
      if(transport==='verified')root.dataset.paidVerifiedAssets='same-origin-v1';
      const load=module.privateImageLoader(root,chapter,version,purchase,csrf,s3);
      module.renderPaidBlocks(document.querySelector('#media-article'),
        ids.map((id,i)=>'![Illustration '+(i+1)+'](asset:'+id+')').join('\n\n'),null,load);
    },{ids:items.map(x=>x.id),transport:f.transport,chapter:CHAPTER,version:VERSION,purchase:PURCHASE,csrf:CSRF,s3:S3});
    const frames=page.locator('.reader-content__image-frame');
    assert.equal(await frames.count(),f.count);
    const stats=()=>page.evaluate(()=>window.__clientMediaStats());
    const verify=async index=>{
      await frames.nth(index).scrollIntoViewIfNeeded();
      await page.waitForFunction(({index,width,height})=>{
        const frame=document.querySelectorAll('.reader-content__image-frame')[index];
        const image=frame?.querySelector('img');
        return frame?.classList.contains('is-loaded') && image?.complete &&
          image.naturalWidth===width && image.naturalHeight===height;
      },{index,width:f.width,height:f.height},{timeout:20000});
      const result=await stats();
      assert(result.peakCount<=MAX_COUNT,'live URL count exceeded');
      assert(result.peakPixels<=MAX_PIXELS,'verified raster pixel budget exceeded');
      assert(result.peakBytes<=MAX_BYTES,'compressed Blob byte budget exceeded');
      return result;
    };
    let firstHeight;
    for(let i=0;i<f.count;i++){
      await verify(i);
      if(i===0)firstHeight=await frames.nth(0).evaluate(el=>el.getBoundingClientRect().height);
    }
    assert.equal(requests.size,f.count,'all images must be loaded at least once');
    const loaded=await stats();
    const loadedSample=await probe.snapshot('all-images-traversed');
    const loadedProcesses=await processSnapshot(session);
    const pressure=f.count>MAX_COUNT || f.count*f.width*f.height>MAX_PIXELS ||
      items.reduce((sum,item)=>sum+item.bytes.length,0)>MAX_BYTES;
    if(pressure){
      assert(loaded.revoked>0,'expected eviction pressure');
      assert.equal(await frames.nth(0).locator('img').count(),0,'old image not evicted');
      const evictedHeight=await frames.nth(0).evaluate(el=>el.getBoundingClientRect().height);
      assert(Math.abs(evictedHeight-firstHeight)<=2,'eviction changed measured frame height');
      const firstRequests=requests.get(items[0].id);
      await verify(0);
      assert(requests.get(items[0].id)>firstRequests,'evicted image not fetched again');
    }
    const beforeHide=await stats();
    await page.evaluate(()=>window.dispatchEvent(new Event('pagehide')));
    const afterHide=await stats();
    assert.equal(afterHide.count,0);assert.equal(afterHide.bytes,0);
    assert.equal(afterHide.created,afterHide.revoked,'Blob URL cleanup');
    await page.waitForTimeout(300);
    assert.equal((await stats()).created,beforeHide.created,'new image after dismissal');
    const final=await probe.snapshot('after-pagehide',{gc:true});
    const finalProcesses=await processSnapshot(session);
    if(f.transport==='verified')assert.equal(s3Gets,0);
    else assert(s3Gets>=f.count,'encrypted fixture did not exercise S3');
    return {...f,sourceBytes:items.reduce((sum,item)=>sum+item.bytes.length,0),
      requests:[...requests.values()].reduce((a,b)=>a+b,0),s3Gets,loaded,afterHide,
      snapshots:[initial,loadedSample,final],loadedProcesses,finalProcesses};
  }finally{await context.close();}
}
async function main(){
  const browser=await chromium.launch({headless:true});
  const report={schema:'tor.client-perf-media.v1',
    sha:execFileSync('git',['rev-parse','HEAD'],{encoding:'utf8'}).trim(),
    chromium:browser.version(),fixture:'actual module, synthetic verified HTTP and encrypted S3',
    limits:{pixels:MAX_PIXELS,bytes:MAX_BYTES,count:MAX_COUNT},results:[]};
  try{
    const session=await browser.newBrowserCDPSession();
    for(const f of fixtures){
      console.log('TOR_CLIENT_PERF_MEDIA_CASE '+f.name);
      report.results.push(await scenario(browser,session,f));
    }
    report.complete=true;
    console.log('TOR_CLIENT_PERF_MEDIA '+JSON.stringify(report.results.map(r=>({
      name:r.name,count:r.count,width:r.width,height:r.height,sourceBytes:r.sourceBytes,
      requests:r.requests,s3Gets:r.s3Gets,peakCount:r.afterHide.peakCount,
      peakPixels:r.afterHide.peakPixels,peakBytes:r.afterHide.peakBytes,
      revoked:r.afterHide.revoked,liveAfterHide:r.afterHide.count
    }))));
  }finally{
    writeReport(process.env.TOR_CLIENT_PERF_DIR||'client-perf-report','media.json',report);
    await browser.close();
  }
}
main().catch(error=>{console.error(error.message);process.exitCode=1;});
