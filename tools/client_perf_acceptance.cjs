'use strict';
// H-02/H-05/H-11: deterministic acceptance of the integrated browser evidence.
// No machine-dependent heap, RSS, CPU, timing or screenshot thresholds.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const os=require('node:os');
const path=require('node:path');
const {execFileSync}=require('node:child_process');
const {writeReport}=require('./client_perf_metrics.cjs');
const DEVICES=['desktop','mobile'];
const ROUTES=['home','catalog','book','free','paywall','comments'];
const SCHEMAS={
  'baseline.json':'tor.client-perf.v1',
  'assets-ab.json':'tor.client-perf-assets.v1',
  'scale.json':'tor.client-perf-scale.v1',
  'private-toc.json':'tor.client-perf-private-toc.v1',
  'media.json':'tor.client-perf-media.v1',
  'free-media.json':'tor.client-perf-free-media.v1',
  'session-scale.json':'tor.client-perf-session.v1',
  'paid-desktop.json':'tor.client-perf-paid-smoke.v1',
  'paid-mobile.json':'tor.client-perf-paid-smoke.v1',
  'paid-tampered.json':'tor.client-perf-paid-smoke.v1',
};
const PIXELS=32*1024*1024, BYTES=16*1024*1024, IMAGES=12;
function integer(value,min,max=Number.MAX_SAFE_INTEGER,label='integer evidence'){
  assert(Number.isSafeInteger(value)&&value>=min&&value<=max,label);
}
function numeric(value,min,label){
  assert(Number.isFinite(value)&&value>=min,label);
}
function exactKeys(values,expected,label){
  assert.deepEqual([...values].sort(),[...expected].sort(),label);
}
function sample(s,gc=false){
  assert(s&&typeof s.label==='string','missing sample');
  integer(s.heap?.usedSize,1,Number.MAX_SAFE_INTEGER,'JS heap evidence');
  integer(s.dom?.nodes,1,Number.MAX_SAFE_INTEGER,'DOM evidence');
  integer(s.page?.elements,1,Number.MAX_SAFE_INTEGER,'document element evidence');
  integer(s.network?.cdpEncodedBytes,0,Number.MAX_SAFE_INTEGER,'network evidence');
  assert(s.page.navigation&&s.page.webVitalsDiagnostic,'navigation/observer evidence');
  if(gc)assert.equal(s.forcedGc,true,'missing forced-GC witness');
}
function sampleList(samples,length){
  assert.equal(samples.length,length,'sample count');
  samples.forEach(s=>sample(s));
}

function validateBaseline(report){
  assert.equal(report.profile,'ci','mandatory baseline profile');
  const expected=DEVICES.flatMap(d=>ROUTES.flatMap(r=>[0,1].map(i=>d+':'+r+':'+i)));
  exactKeys(report.routes.map(r=>r.device+':'+r.route+':'+r.iteration),expected,'baseline route matrix');
  for(const r of report.routes){sample(r.cold);sample(r.warm);}
  assert(report.lifecycle.length>=4,'missing lifecycle baseline');
  report.lifecycle.forEach(s=>sample(s));
  assert.deepEqual(report.tabs.map(x=>x.count),[1,5,1],'baseline tab steps');
  assert.equal(report.tabs.at(-1).afterClosing,true);
  report.tabs.forEach(x=>sample(x.activeSample));
}
function validateAssets(report){
  exactKeys(report.pairs.map(r=>r.device+':'+r.scheme+':'+r.route),
    DEVICES.flatMap(d=>['light','dark'].flatMap(s=>ROUTES.map(r=>d+':'+s+':'+r))),
    'asset A/B matrix');
  let checkpoints=0,styleMatches=0,viewportMatches=0;
  for(const p of report.pairs){
    const labels=['initial',...(p.route==='home'?['auth-dialog']:p.route==='free'?['toc-open']:[])];
    assert.deepEqual(p.parity.map(x=>x.label),labels);
    for(const arm of ['original','candidate']){
      assert.deepEqual(p[arm].states.map(x=>x.label),labels);
      assert(Array.isArray(p[arm].css)&&p[arm].css.length>0&&Array.isArray(p[arm].js),'source coverage');
    }
    for(const x of p.parity){
      checkpoints++;
      for(const field of ['elementsMatch','stylesMatch','viewportMatch'])assert.equal(typeof x[field],'boolean');
      if(x.stylesMatch)styleMatches++;
      if(x.viewportMatch)viewportMatches++;
    }
  }
  for(const key of ['raw','gzip','brotli']){
    integer(report.original[key],1);
    integer(report.candidate[key],1);
  }
  // An unsuccessful A/B optimization is valid research, not a regression.
  return {checkpoints,styleMatches,viewportMatches};
}
function validateScale(report){
  assert.equal(report.maxRows,339);
  const expected=['desktop:100:1000','desktop:1000:10000','desktop:5000:25000',
    'desktop:10000:50000','mobile:1000:10000','mobile:10000:50000'];
  exactKeys(report.results.map(r=>r.device+':'+r.chapters+':'+r.sourceChars),expected,'real PG scale matrix');
  for(const r of report.results){
    assert.equal(r.visited,r.chapters,'missing public chapter');
    integer(r.peakRows,1,Math.min(339,r.chapters),'free TOC cap');
    sampleList(r.snapshots,5);
    assert.equal(r.snapshots[3].forcedGc,true);
    assert.equal(r.snapshots[4].forcedGc,true);
  }
}
function validatePrivate(report,count){
  exactKeys(report.results.map(r=>r.mode+':'+r.device),
    ['paid','archive'].flatMap(m=>DEVICES.map(d=>m+':'+d)),'private TOC matrix');
  for(const r of report.results){
    assert.equal(r.count,count,'private TOC fixture count');
    assert.equal(r.visited,count,'private TOC completeness');
    assert.equal(r.paidEnabled,r.device==='desktop','private fixture access modes');
    integer(r.peakRows,1,340,'private TOC cap');
    sampleList(r.samples,3);
  }
}
function validatePaidMedia(report){
  const expected=['one:verified:1:512:512','pixel-budget:verified:12:2048:2048',
    'byte-budget:verified:6:2048:2048','count-budget:verified:64:512:512',
    'encrypted-pixel-budget:s3:12:2048:2048'];
  exactKeys(report.results.map(r=>[r.name,r.transport,r.count,r.width,r.height].join(':')),
    expected,'paid raster matrix');
  assert.deepEqual(report.limits,{pixels:PIXELS,bytes:BYTES,count:IMAGES});
  for(const r of report.results){
    const x=r.afterHide;
    integer(x.peakCount,1,IMAGES,'paid raster count cap');
    integer(x.peakPixels,1,PIXELS,'paid raster pixel cap');
    integer(x.peakBytes,1,BYTES,'paid Blob byte cap');
    integer(x.created,r.count);
    assert.equal(x.revoked,x.created,'paid URL cleanup');
    assert.equal(x.count,0);assert.equal(x.bytes,0);
    integer(r.requests,r.count);
    if(r.transport==='s3')integer(r.s3Gets,r.count);
    else assert.equal(r.s3Gets,0);
    sampleList(r.snapshots,3);
  }
}
function validateFreeMedia(report){
  const expected=['open:1:512:512:mobile:false','restricted:12:2048:2048:desktop:false',
    'saved:64:512:512:mobile:false','restricted:2:512:512:desktop:true'];
  exactKeys(report.results.map(r=>[r.mode,r.count,r.width,r.height,r.device,Boolean(r.denyOnce)].join(':')),
    expected,'free raster matrix');
  assert.deepEqual(report.limits,{count:IMAGES,pixels:PIXELS});
  for(const r of report.results){
    integer(r.peakActive,1,2,'free source concurrency');
    integer(r.peakCount,1,IMAGES,'free settled raster count');
    integer(r.peakPixels,1,PIXELS,'free settled raster pixels');
    integer(r.requests,r.count+1);
    assert.equal(r.sourceGets,1);assert.equal(r.srcAfterHide,0);
    assert.equal(r.denied,r.denyOnce?1:0,'free denial/reentry witness');
    sampleList(r.snapshots,3);
  }
}
function renderer(processes){
  const r=processes?.renderer;
  integer(r?.count,1,Number.MAX_SAFE_INTEGER,'renderer process evidence');
  assert.equal(r.measured,r.count,'incomplete renderer PSS coverage');
  integer(r.pssBytes,1,Number.MAX_SAFE_INTEGER,'renderer PSS evidence');
  integer(r.rssBytes,r.pssBytes,Number.MAX_SAFE_INTEGER,'renderer RSS evidence');
  return r;
}
function validateSession(report,options){
  assert.deepEqual(report.fixture,{publicBooks:1000,publicChapters:1099,longChapters:100});
  assert.equal(report.headed,options.headed);
  assert.equal(report.idleMs,options.idleMs);
  exactKeys(report.catalogue.map(r=>r.device),DEVICES,'catalogue device matrix');
  for(const row of report.catalogue){
    assert.equal(row.home.length,2);
    for(const h of row.home){
      integer(h.cards.cards,1);integer(h.cards.uniqueCards,1,h.cards.cards);
      integer(h.cards.fixtureCards,0,h.cards.cards);
      integer(h.cards.coverImages,0);
      sample(h.performance);
    }
    integer(row.catalogueFixtureLinks,1);sample(row.catalogue);
  }
  const life=report.lifecycle;
  assert.equal(life.distinctChapters,100);
  assert.equal(life.sourceCharsPerChapter,20000);
  assert.deepEqual(life.checkpoints.map(x=>x.number),[1,10,20,30,40,50,60,70,80,90,100]);
  life.checkpoints.forEach(x=>sample(x.sample,true));
  assert.deepEqual(life.history.map(x=>[x.action,x.number]),[['back',99],['forward',100]]);
  for(const h of life.history){assert.equal(typeof h.bfcacheRestored,'boolean');sample(h.sample,true);}
  const tabs=report.tabs;
  assert.deepEqual(tabs.scale.map(x=>x.count),[1,5,10,20]);
  for(const t of tabs.scale){
    renderer(t.processes);sample(t.sample);
    assert.equal(Object.values(t.visibility).reduce((a,b)=>a+b,0),t.count);
  }
  assert(tabs.idle.length>0,'missing idle evidence');
  numeric(tabs.idle.at(-1).elapsedMs,options.idleMs,'incomplete idle duration');
  for(const i of tabs.idle){
    numeric(i.intervalMs,1,'idle interval');
    renderer(i.processes);
    integer(i.cpu.started,0);integer(i.cpu.exited,0);
    for(const g of Object.values(i.cpu.groups)){
      integer(g.matched,1);numeric(g.cpuSeconds,0,'idle CPU delta');
    }
  }
  if(options.headed){
    integer(tabs.visibilityBeforeIdle.hidden,1,19,'missing headed background witness');
    integer(tabs.visibilityAfterIdle.hidden,1,19,'background witness lost');
  }
  sample(tabs.resumed);assert.equal(tabs.afterClose.remaining,1);
  sample(tabs.afterClose.sample,true);
  return {chapters:life.distinctChapters,heapFirst:life.checkpoints[0].sample.heap.usedSize,
    heapLast:life.checkpoints.at(-1).sample.heap.usedSize,
    rendererPss:tabs.scale.map(t=>({tabs:t.count,bytes:renderer(t.processes).pssBytes})),
    rendererPssAfterIdle:renderer(tabs.idle.at(-1).processes).pssBytes,
    bfcache:life.history.map(x=>x.bfcacheRestored),headed:report.headed,idleMs:report.idleMs};
}

function validateReports(reports,options){
  assert(/^[a-f0-9]{40}$/.test(options.sha),'candidate commit identity');
  assert([1000,10000].includes(options.privateCount),'private fixture option');
  integer(options.idleMs,1000,3600000);
  assert.equal(typeof options.headed,'boolean');
  const versions=new Set();
  for(const [name,schema] of Object.entries(SCHEMAS)){
    const r=reports[name];
    assert(r,name+' missing');
    assert.equal(r.schema,schema,name+' schema');
    assert.equal(r.sha,options.sha,name+' stale or mixed commit');
    assert.equal(r.complete,true,name+' incomplete');
    assert(typeof r.chromium==='string'&&r.chromium.length>0,name+' browser version');
    versions.add(r.chromium);
  }
  // Headed Chromium may expose a version different from headless-shell.
  if(!options.headed)assert.equal(versions.size,1,'mixed Chromium versions');
  validateBaseline(reports['baseline.json']);
  const assets=validateAssets(reports['assets-ab.json']);
  validateScale(reports['scale.json']);
  validatePrivate(reports['private-toc.json'],options.privateCount);
  validatePaidMedia(reports['media.json']);
  validateFreeMedia(reports['free-media.json']);
  for(const name of ['desktop','mobile','tampered']){
    const r=reports['paid-'+name+'.json'];
    assert.equal(r.device,name);
    assert.equal(r.fixture,'paid-webcrypto-mocked-grant-s3');
    assert.equal(r.sample.label,name==='tampered'?'tamper-denied':'decrypted-and-rendered');
    sample(r.sample);
  }
  const session=validateSession(reports['session-scale.json'],options);
  return {reports:Object.keys(SCHEMAS).length,assets,session,chromium:[...versions]};
}

function main(){
  const dir=process.env.TOR_CLIENT_PERF_DIR||'client-perf-report';
  const options={sha:execFileSync('git',['rev-parse','HEAD'],{encoding:'utf8'}).trim(),
    headed:process.env.TOR_CLIENT_PERF_HEADED==='1',
    privateCount:Number(process.env.TOR_CLIENT_PERF_EXPECT_PRIVATE_COUNT||1000),
    idleMs:Number(process.env.TOR_CLIENT_PERF_IDLE_MS||5000)};
  const summary={schema:'tor.client-perf-acceptance.v1',...options,complete:false,
    runner:{image:process.env.ImageOS||null,imageVersion:process.env.ImageVersion||null,
      arch:process.arch,platform:process.platform,kernel:os.release(),cpus:os.cpus().length,
      memoryBytes:os.totalmem()}};
  try{
    const reports=Object.fromEntries(Object.keys(SCHEMAS).map(name=>[
      name,JSON.parse(fs.readFileSync(path.join(dir,name),'utf8'))]));
    Object.assign(summary,validateReports(reports,options),{complete:true});
    console.log('TOR_CLIENT_PERF_ACCEPTANCE '+JSON.stringify(summary));
  }finally{writeReport(dir,'acceptance.json',summary);}
}
if(require.main===module){
  try{main();}catch(e){console.error(e.message);process.exitCode=1;}
}
module.exports={SCHEMAS,validateReports};
