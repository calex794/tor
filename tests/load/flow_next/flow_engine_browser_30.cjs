'use strict';
// Half-hour FLOW-SCALE reader stream, only for the synthetic isolated tor_ci site.
// HTTP API load runs separately. The two browsers each retain an active foreground page.
const assert=require('node:assert/strict');
const {performance}=require('node:perf_hooks');
const {createHash}=require('node:crypto');
const {chromium}=require(process.env.TOR_SCALE_PLAYWRIGHT||'playwright');
const origin=process.env.TOR_SCALE_ORIGIN||'http://127.0.0.1:3089';
const mode=process.env.TOR_SCALE_MODE||'compact';
const n=Number(process.env.TOR_SCALE_TICKS||1800);
assert.match(origin,/^http:\/\/127\.0\.0\.1:[1-9]\d{0,4}$/);
assert.equal(process.env.TOR_SCALE_FIXTURE_ACK,'synthetic-only');
assert.ok(['legacy','compact'].includes(mode));
assert.ok([6,30,60,180,1800].includes(n));
const endpoint=origin+'/api/v1/flow/observations';
const pause=ms=>new Promise(r=>setTimeout(r,Math.max(0,ms)));
const markerDigest=token=>createHash('sha256').update(Buffer.from(token,'base64url')).digest('hex');
const rows=[];
const observed={legacyRequests:0,compactRequests:0,compactAcks:0,status:Object.create(null)};
function track(page){
  page.on('request',req=>{
    if(req.url()!==endpoint)return;
    const type=req.headers()['content-type'];
    if(type==='application/octet-stream')observed.compactRequests++;
    else if(type==='application/json')observed.legacyRequests++;
  });
  page.on('response',resp=>{
    if(resp.url()!==endpoint)return;
    const type=resp.request().headers()['content-type'];
    if(type!=='application/octet-stream')return;
    if(resp.status()===204)observed.compactAcks++;
    observed.status[resp.status()]=(observed.status[resp.status()]||0)+1;
  });
}
async function lane(browser,index,start){
  const page=await browser.newPage({viewport:{width:1360,height:960}});
  track(page);
  for(let second=index;second<n;second+=2){
    const due=start+1000*second;
    await pause(due-performance.now());
    if(performance.now()-due>500){rows.push({second,status:'not_started_late'});continue;}
    const before=performance.now();
    const startedAtMs=Date.now();
    try{
      const answer=await page.goto(origin+'/',{waitUntil:'domcontentloaded',timeout:4500});
      if(!answer||answer.status()!==200){rows.push({second,startedAtMs,completedAtMs:Date.now(),status:answer?.status()||'no_response'});continue;}
      // Read the roster and its marker in one DOM turn; do not compare two snapshots
      // when a legacy rail is replaced asynchronously.
      const state=await page.evaluate(()=>{
        const markers=document.querySelectorAll('meta[name="tor-flow-page"]');
        const cards=document.querySelectorAll('[data-flow-proof]');
        const ordinals = Array.from(cards, c => c.getAttribute('data-flow-index'));
        return {count:markers.length, cards:cards.length,
          ordinalsValid: ordinals.every(i => /^(0|[1-9][0-9]*)$/.test(i ?? '') && Number(i) < ordinals.length) &&
            new Set(ordinals).size===ordinals.length,
          stated:markers.length===1?Number(markers[0].getAttribute('data-cards')):null,
          token:markers.length===1?markers[0].getAttribute('content'):null,
          foreground:document.visibilityState==='visible'};
      });
      const {count,cards,stated,token,foreground,ordinalsValid}=state;
      const markerState=count===0?'missing':count!==1?'duplicate':
        !/^[A-Za-z0-9_-]{43}$/.test(token||'')?'malformed':
          stated!==cards||cards<1||cards>128?'roster_mismatch':!ordinalsValid?'ordinal_mismatch':'signed';
      const valid=markerState==='signed';
      rows.push({second,startedAtMs,completedAtMs:Date.now(),status:200,latencyMs:Math.round(performance.now()-before),cards,stated,
        foreground,markerState,marker:valid?markerDigest(token):null,
        consistent:mode==='compact'?valid:count===0});
      if(cards>0)await page.locator('[data-flow-proof]').first().scrollIntoViewIfNeeded({timeout:750}).catch(()=>{});
      await pause(Math.max(0,1100-(performance.now()-before)));
    }catch(error){rows.push({second,startedAtMs,completedAtMs:Date.now(),status:'navigation_uncertain',kind:error.name});}
  }
}
(async()=>{
  const launches=Array.from({length:2},()=>chromium.launch({
    ...(process.env.TOR_SCALE_CHROMIUM?{executablePath:process.env.TOR_SCALE_CHROMIUM}:{}),
    headless:true,args:['--no-sandbox']
  }));
  const browsers=await Promise.all(launches);
  try{
    const start=performance.now()+2000;
    await Promise.all(browsers.map((browser,index)=>lane(browser,index,start)));
    await pause(Math.max(0,start+1000*n+1500-performance.now()));
    const seen=new Set(rows.filter(r=>r.status===200).map(r=>r.second));
    const valid=rows.filter(r=>r.status===200&&r.consistent);
    const summary={mode,planned:n,unique200:seen.size,consistent:valid.length,
      foreground:valid.filter(r=>r.foreground).length,timingMetrics:observed,
      receiptsConfirmed:false,
      samples:rows.sort((a,b)=>a.second-b.second)};
    console.log(JSON.stringify(summary));
    if(seen.size!==n||valid.length!==n||!observed.legacyRequests||
      (mode==='compact'&&!observed.compactAcks)||(mode==='legacy'&&observed.compactRequests))process.exitCode=1;
  }finally{await Promise.allSettled(browsers.map(browser=>browser.close()));}
})().catch(err=>{console.error(err.name+': '+err.message);process.exitCode=1;});
