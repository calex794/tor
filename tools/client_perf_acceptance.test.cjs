'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const {SCHEMAS,validateReports}=require('./client_perf_acceptance.cjs');
const SHA='a'.repeat(40), PIXELS=32*1024*1024, BYTES=16*1024*1024;
const options={sha:SHA,headed:false,privateCount:1000,idleMs:5000};
const devices=['desktop','mobile'],routes=['home','catalog','book','free','paywall','comments'];
const sample=(label='sample',gc=false)=>({label,forcedGc:gc,heap:{usedSize:100},
  dom:{nodes:10},page:{elements:9,navigation:{},webVitalsDiagnostic:{}},network:{cdpEncodedBytes:0}});
const samples=(count)=>Array.from({length:count},()=>sample('sample',true));
const renderer={count:1,measured:1,pssBytes:100,rssBytes:200};
function fixture(){
  const out=Object.fromEntries(Object.entries(SCHEMAS).map(([name,schema])=>[
    name,{schema,sha:SHA,complete:true,chromium:'test-version'}]));
  Object.assign(out['baseline.json'],{profile:'ci',
    routes:devices.flatMap(device=>routes.flatMap(route=>[0,1].map(iteration=>({
      device,route,iteration,cold:sample(),warm:sample()})))),
    lifecycle:samples(4),tabs:[1,5,1].map((count,i)=>({count,afterClosing:i===2,activeSample:sample()}))});
  Object.assign(out['assets-ab.json'],{original:{raw:100,gzip:30,brotli:20},candidate:{raw:90,gzip:29,brotli:19},
    pairs:devices.flatMap(device=>['light','dark'].flatMap(scheme=>routes.map(route=>{
      const labels=['initial',...(route==='home'?['auth-dialog']:route==='free'?['toc-open']:[])];
      const arm={states:labels.map(label=>({label})),css:[{}],js:[]};
      return {device,scheme,route,original:arm,candidate:structuredClone(arm),
        parity:labels.map(label=>({label,elementsMatch:true,stylesMatch:true,viewportMatch:false}))};
    })))});
  Object.assign(out['scale.json'],{maxRows:339,results:[
    ['desktop',100,1000],['desktop',1000,10000],['desktop',5000,25000],['desktop',10000,50000],
    ['mobile',1000,10000],['mobile',10000,50000]].map(([device,chapters,sourceChars])=>({
      device,chapters,sourceChars,visited:chapters,peakRows:Math.min(chapters,339),snapshots:samples(5)}))});
  Object.assign(out['private-toc.json'],{results:['paid','archive'].flatMap(mode=>devices.map(device=>({
    mode,device,count:1000,visited:1000,peakRows:340,paidEnabled:device==='desktop',samples:samples(3)})))});
  Object.assign(out['media.json'],{limits:{pixels:PIXELS,bytes:BYTES,count:12},results:[
    ['one','verified',1,512,512],['pixel-budget','verified',12,2048,2048],
    ['byte-budget','verified',6,2048,2048],['count-budget','verified',64,512,512],
    ['encrypted-pixel-budget','s3',12,2048,2048]].map(([name,transport,count,width,height])=>({
      name,transport,count,width,height,requests:count,s3Gets:transport==='s3'?count:0,
      afterHide:{peakCount:1,peakPixels:width*height,peakBytes:100,created:count,revoked:count,count:0,bytes:0},
      snapshots:samples(3)}))});
  Object.assign(out['free-media.json'],{limits:{count:12,pixels:PIXELS},results:[
    ['open',1,512,512,'mobile',false],['restricted',12,2048,2048,'desktop',false],
    ['saved',64,512,512,'mobile',false],['restricted',2,512,512,'desktop',true]]
    .map(([mode,count,width,height,device,denyOnce])=>({mode,count,width,height,device,denyOnce,
      peakActive:1,peakCount:1,peakPixels:width*height,requests:count+1,sourceGets:1,srcAfterHide:0,
      denied:denyOnce?1:0,snapshots:samples(3)}))});
  Object.assign(out['session-scale.json'],{fixture:{publicBooks:1000,publicChapters:1099,longChapters:100},
    headed:false,idleMs:5000,catalogue:devices.map(device=>({device,home:[0,1].map(()=>({
      cards:{cards:10,uniqueCards:10,fixtureCards:5,coverImages:0},performance:sample()})),
      catalogueFixtureLinks:3,catalogue:sample()})),
    lifecycle:{distinctChapters:100,sourceCharsPerChapter:20000,
      checkpoints:[1,10,20,30,40,50,60,70,80,90,100].map(number=>({number,sample:sample('gc',true)})),
      history:[{action:'back',number:99,bfcacheRestored:false,sample:sample('back',true)},
        {action:'forward',number:100,bfcacheRestored:false,sample:sample('forward',true)}]},
    tabs:{scale:[1,5,10,20].map(count=>({count,processes:{renderer},visibility:{visible:count},sample:sample()})),
      idle:[{elapsedMs:5000,intervalMs:5000,processes:{renderer},cpu:{started:0,exited:0,groups:{renderer:{matched:1,cpuSeconds:0}}}}],
      resumed:sample(),afterClose:{remaining:1,sample:sample('close',true)}}});
  for(const device of ['desktop','mobile','tampered'])Object.assign(out['paid-'+device+'.json'],{
    device,fixture:'paid-webcrypto-mocked-grant-s3',
    sample:sample(device==='tampered'?'tamper-denied':'decrypted-and-rendered')});
  return out;
}
test('complete evidence accepted; screenshot mismatch is valid negative experiment',()=>{
  const result=validateReports(fixture(),options);
  assert.equal(result.reports,10);
  assert.equal(result.assets.checkpoints,32);
  assert.equal(result.assets.viewportMatches,0);
  assert.equal(result.session.chapters,100);
});
for(const [name,mutate] of [
  ['missing report',r=>delete r['scale.json']],
  ['mixed SHA',r=>r['media.json'].sha='b'.repeat(40)],
  ['incomplete report',r=>r['session-scale.json'].complete=false],
  ['missing fixture',r=>r['private-toc.json'].results.pop()],
  ['duplicate fixture',r=>r['scale.json'].results[1]=r['scale.json'].results[0]],
  ['free TOC overflow',r=>r['scale.json'].results[3].peakRows=340],
  ['private TOC overflow',r=>r['private-toc.json'].results[0].peakRows=341],
  ['lost chapter',r=>r['private-toc.json'].results[0].visited=999],
  ['paid pixels overflow',r=>r['media.json'].results[1].afterHide.peakPixels=PIXELS+1],
  ['paid URL leak',r=>r['media.json'].results[0].afterHide.revoked=0],
  ['free queue overflow',r=>r['free-media.json'].results[1].peakActive=3],
  ['free source leak',r=>r['free-media.json'].results[1].srcAfterHide=1],
  ['short session',r=>r['session-scale.json'].lifecycle.distinctChapters=99],
  ['missing tab step',r=>r['session-scale.json'].tabs.scale.pop()],
  ['missing PSS',r=>r['session-scale.json'].tabs.scale[0].processes={renderer:{count:1,measured:0,pssBytes:null}}],
  ['short idle',r=>r['session-scale.json'].tabs.idle[0].elapsedMs=4999],
  ['lost GC witness',r=>r['session-scale.json'].lifecycle.checkpoints[0].sample.forcedGc=false],
  ['lost tamper witness',r=>r['paid-tampered.json'].sample.label='decrypted-and-rendered'],
]){
  test('reject '+name,()=>{const r=fixture();mutate(r);assert.throws(()=>validateReports(r,options));});
}
test('headed profile requires observed hidden tabs',()=>{
  const r=fixture(),headed={...options,headed:true};
  r['session-scale.json'].headed=true;
  assert.throws(()=>validateReports(r,headed));
  r['session-scale.json'].tabs.visibilityBeforeIdle={visible:1,hidden:19};
  r['session-scale.json'].tabs.visibilityAfterIdle={visible:1,hidden:19};
  assert.equal(validateReports(r,headed).session.headed,true);
});
