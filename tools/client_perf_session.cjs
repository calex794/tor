'use strict';
// H-02/H-05/H-11: real PostgreSQL, actual pages, no mocked network.
// Report-only OS/heap/timing samples; deterministic content and scope checks.
const assert=require('node:assert/strict');
const path=require('node:path');
const {execFileSync}=require('node:child_process');
const {setTimeout:delay}=require('node:timers/promises');
const {performance}=require('node:perf_hooks');
const {chromium}=require('playwright');
const {attachPageProbe,processSnapshot,writeReport}=require('./client_perf_metrics.cjs');
const SITE='http://127.0.0.1:3098';
const OUT=process.env.TOR_CLIENT_PERF_DIR||'client-perf-report';
const headed=process.env.TOR_CLIENT_PERF_HEADED==='1';
const idleMs=Number(process.env.TOR_CLIENT_PERF_IDLE_MS||5000);
assert(Number.isInteger(idleMs)&&idleMs>=1000&&idleMs<=3600000,'idle interval');
const devices=[['desktop',1440,900],['mobile',390,844]];
const chapterId=number=>730101000+number;
const readerURL=number=>SITE+'/reader/'+chapterId(number);

function seed(){
  const url=process.env.APP_URL,db=new URL(url||'invalid:');
  assert(process.env.GITHUB_ACTIONS==='true'&&
    ['postgres:','postgresql:'].includes(db.protocol)&&db.hostname==='127.0.0.1'&&
    db.port==='5432'&&db.pathname==='/tor_ci'&&db.username==='tor_app',
    'session fixture requires disposable CI tor_ci');
  let result;
  try{
    result=execFileSync('psql',[url,'-X','-qAt','-v','ON_ERROR_STOP=1','-f',
      path.join(__dirname,'client_perf_session_fixture.sql')],
      {encoding:'utf8',stdio:['ignore','pipe','inherit'],timeout:120000});
  }catch{throw Error('session fixture seed failed');}
  assert.deepEqual(result.trim().split('\n'),['1000','100|20000|20000','1099']);
}

async function newContext(browser,device){
  return browser.newContext({viewport:{width:device[1],height:device[2]},deviceScaleFactor:1});
}
async function chapterWitness(page,number){
  const article=page.locator('#chapter-text');
  await article.waitFor({state:'visible',timeout:15000});
  const text=await article.textContent();
  assert(text.includes('CLIENT-PERF-SESSION-'+number+'-BEGIN')&&
    text.includes('CLIENT-PERF-SESSION-'+number+'-END'),'wrong or incomplete chapter');
  assert(!text.includes('PRIVATE-PERF')&&!text.includes('HIDDEN-PERF'));
  assert.equal(new URL(page.url()).pathname,'/reader/'+chapterId(number));
}
async function openChapter(page,probe,number){
  probe.resetNetwork();
  const response=await page.goto(readerURL(number),{waitUntil:'load',timeout:30000});
  assert.equal(response.status(),200);
  await chapterWitness(page,number);
}

async function homeSnapshot(page,probe,label){
  const result=await page.evaluate(()=>{
    const ids=[...document.querySelectorAll('.book-mini-card__link[href^="/books/"]')]
      .map(node=>Number(node.getAttribute('href').split('/').at(-1)));
    return {cards:ids.length,uniqueCards:new Set(ids).size,
      fixtureCards:ids.filter(id=>id>=7300001&&id<=7301000).length,
      coverImages:document.querySelectorAll('.book-mini-card__cover img').length,
      blocks:[...document.querySelectorAll('[data-tor-home-block]')]
        .filter(node=>node.getClientRects().length&&node.textContent.trim()).length};
  });
  return {cards:result,performance:await probe.snapshot(label)};
}

async function catalogue(browser,report){
  for(const device of devices){
    const context=await newContext(browser,device);
    try{
      const page=await context.newPage(),probe=await attachPageProbe(page);
      // The database count is verified independently of the page; record the
      // actually displayed guest cards, not the number of books in the DB.
      const home=[];
      for(let index=0;index<2;index++){
        probe.resetNetwork();
        const response=await page.goto(SITE+'/',{waitUntil:'load',timeout:30000});
        assert.equal(response.status(),200);
        await page.locator('[data-tor-home-block="latest"]').waitFor({state:'visible'});
        await page.waitForTimeout(250);
        home.push(await homeSnapshot(page,probe,index?'warm':'cold'));
      }
      probe.resetNetwork();
      const response=await page.goto(SITE+'/catalog?q='+encodeURIComponent('Клиентперфмасштаб'),
        {waitUntil:'load',timeout:30000});
      assert.equal(response.status(),200);
      const fixtureLinks=await page.locator('a[href^="/books/"]').evaluateAll(nodes=>
        nodes.map(n=>Number(n.getAttribute('href').split('/').at(-1)))
          .filter(id=>id>=7300001&&id<=7301000).length);
      assert(fixtureLinks>0,'seeded public catalogue not visible');
      report.catalogue.push({device:device[0],home,catalogueFixtureLinks:fixtureLinks,
        catalogue:await probe.snapshot('catalogue-search')});
    }finally{await context.close();}
  }
}
async function lifecycle(browser,session,report){
  const context=await newContext(browser,devices[0]);
  try{
    const page=await context.newPage(),probe=await attachPageProbe(page);
    await page.addInitScript(()=>{
      window.__clientPerfRestored=false;
      window.__clientPerfPageShown=false;
      window.addEventListener('pagehide',()=>{window.__clientPerfPageShown=false;});
      window.addEventListener('pageshow',event=>{
        window.__clientPerfRestored=event.persisted;
        window.__clientPerfPageShown=true;
      });
    });
    const visited=new Set(),checkpoints=[];
    for(let n=1;n<=100;n++){
      await openChapter(page,probe,n);
      visited.add(chapterId(n));
      if(n===1||n%10===0){
        const sample=await probe.snapshot('chapter-'+n,{gc:true});
        checkpoints.push({number:n,sample,processes:await processSnapshot(session)});
      }
    }
    assert.equal(visited.size,100);
    // Browser history exercises real document restoration. Do not equate
    // history success with BFCache: record its actual pageshow witness.
    const history=[];
    // Preserve completed reading evidence even when a later history check fails.
    report.lifecycle={distinctChapters:visited.size,sourceCharsPerChapter:20000,checkpoints,history};
    console.log('TOR_CLIENT_PERF_SESSION_READ '+JSON.stringify({distinctChapters:visited.size,checkpoints:checkpoints.length}));
    for(const [number,action] of [[99,'back'],[100,'forward']]){
      probe.resetNetwork();
      // A BFCache restore need not dispatch DOMContentLoaded again. Wait for
      // the actual history commit and an independently observed pageshow.
      if(action==='back')await page.goBack({waitUntil:'commit',timeout:30000});
      else await page.goForward({waitUntil:'commit',timeout:30000});
      await page.waitForFunction(expected=>
        location.pathname===expected&&window.__clientPerfPageShown===true,
        '/reader/'+chapterId(number),{timeout:30000});
      await chapterWitness(page,number);
      await page.waitForTimeout(100);
      history.push({action,number,bfcacheRestored:await page.evaluate(()=>window.__clientPerfRestored===true),
        sample:await probe.snapshot('history-'+action,{gc:true})});
    }
    assert.equal(history.length,2);
  }finally{await context.close();}
}

async function cpuPoints(session){
  const {processInfo}=await session.send('SystemInfo.getProcessInfo');
  return new Map(processInfo.map(p=>[p.id,{type:p.type,cpu:p.cpuTime}]));
}
function cpuDelta(before,after){
  const groups={};
  for(const [pid,p] of after){
    const old=before.get(pid);
    if(!old||old.type!==p.type||p.cpu<old.cpu)continue;
    const g=groups[p.type]||={matched:0,cpuSeconds:0};
    g.matched++;g.cpuSeconds+=p.cpu-old.cpu;
  }
  return {groups,started:[...after.keys()].filter(pid=>!before.has(pid)).length,
    exited:[...before.keys()].filter(pid=>!after.has(pid)).length};
}
async function visibility(pages,active=pages.length-1){
  const read=()=>Promise.all(pages.map(({page})=>page.evaluate(()=>document.visibilityState)));
  let values=await read();
  if(headed){
    const expected=pages.map((_,index)=>index===active?'visible':'hidden');
    const deadline=Date.now()+5000;
    while(values.some((value,index)=>value!==expected[index])&&Date.now()<deadline){
      await delay(100);
      values=await read();
    }
    console.log('TOR_CLIENT_PERF_TAB_VISIBILITY '+JSON.stringify({
      active,values,windowIds:pages.map(item=>item.windowId)
    }));
    assert.deepEqual(values,expected,'headed tabs must observe one real foreground tab and all other tabs hidden');
  }
  return values.reduce((counts,value)=>(counts[value]=(counts[value]||0)+1,counts),{});
}

// Test-process-only adapter for the pinned Playwright version. The driver's
// own CDP session enables focus emulation during main-frame initialization;
// setting false through a second CDP session does not undo that override.
// Preserve native Chromium visibility/throttling without changing any app code
// or the installed dependency on disk. Fail closed if its API/version changes.
function nativeFocusAdapter(){
  const root=path.dirname(require.resolve('playwright-core/package.json',{
    paths:[path.dirname(require.resolve('playwright/package.json'))]
  }));
  assert.equal(require(path.join(root,'package.json')).version,'1.56.1',
    'review native-focus adapter on Playwright upgrades');
  const {CRSession}=require(path.join(root,'lib/server/chromium/crConnection.js'));
  assert.equal(typeof CRSession?.prototype?.send,'function','missing pinned CDP transport');
  const original=CRSession.prototype.send;
  let overrides=0;
  CRSession.prototype.send=function(method,params,...rest){
    if(method==='Emulation.setFocusEmulationEnabled'&&params?.enabled===true){
      overrides++;
      params={...params,enabled:false};
    }
    return original.call(this,method,params,...rest);
  };
  return {count:()=>overrides,restore:()=>{CRSession.prototype.send=original;}};
}

async function activateTab(_session,item){
  await item.page.bringToFront();
}

async function prepareRealTab(context,session,page){
  const inspection=await context.newCDPSession(page);
  try{
    const {targetInfo}=await inspection.send('Target.getTargetInfo');
    const {windowId}=await session.send('Browser.getWindowForTarget',{targetId:targetInfo.targetId});
    return {windowId};
  }finally{await inspection.detach();}
}

async function tabs(browser,session,report){
  const context=await newContext(browser,devices[0]);
  const pages=[];
  try{
    report.tabs.emptyBrowser=await processSnapshot(session);
    for(const count of [1,5,10,20]){
      while(pages.length<count){
        const page=await context.newPage(),probe=await attachPageProbe(page);
        await openChapter(page,probe,pages.length+1);
        const native=headed?await prepareRealTab(context,session,page):{};
        pages.push({page,probe,...native});
        if(headed)assert.equal(native.windowId,pages[0].windowId,'headed workload requires tabs in one actual Chromium window');
      }
      await activateTab(session,pages.at(-1));
      report.tabs.scale.push({count,processes:await processSnapshot(session),
        visibility:await visibility(pages),sample:await pages.at(-1).probe.snapshot('last-opened')});
    }
    // No browser-side eval or synthetic timer between CPU snapshots.
    // OS process-group deltas include the browser, renderer and GPU, not
    // an inferred per-tab or physical power draw.
    await activateTab(session,pages.at(-1));
    report.tabs.visibilityBeforeIdle=await visibility(pages);
    let previous=await cpuPoints(session);
    const start=performance.now();
    let lastTime=start;
    // Process sampling can cross the deadline after the last recorded CPU
    // snapshot. Require a recorded endpoint at/after the requested duration.
    while(Math.floor(lastTime-start)<idleMs){
      await delay(Math.min(60000,Math.max(1,Math.ceil(idleMs-(performance.now()-start)))));
      const current=await cpuPoints(session),now=performance.now();
      report.tabs.idle.push({elapsedMs:Math.floor(now-start),intervalMs:Math.max(1,Math.floor(now-lastTime)),
        cpu:cpuDelta(previous,current),processes:await processSnapshot(session)});
      previous=current;lastTime=now;
    }
    report.tabs.visibilityAfterIdle=await visibility(pages);
    await activateTab(session,pages[0]);
    if(headed)report.tabs.visibilityAfterResume=await visibility(pages,0);
    await chapterWitness(pages[0].page,1);
    report.tabs.resumed=await pages[0].probe.snapshot('resumed');
    for(const item of pages.slice(1))await item.page.close();
    await delay(250);
    report.tabs.afterClose={remaining:context.pages().length,
      processes:await processSnapshot(session),sample:await pages[0].probe.snapshot('one-tab-after-close',{gc:true})};
    assert.equal(report.tabs.afterClose.remaining,1);
  }finally{await context.close();}
}

async function main(){
  seed();
  // Do not disable Chromium's background throttling in the headed profile.
  const ignored=['--disable-back-forward-cache'];
  if(headed)ignored.push('--disable-background-timer-throttling',
    '--disable-backgrounding-occluded-windows','--disable-renderer-backgrounding');
  const nativeFocus=headed?nativeFocusAdapter():null;
  const browser=await chromium.launch({headless:!headed,ignoreDefaultArgs:ignored});
  const report={schema:'tor.client-perf-session.v1',chromium:browser.version(),
    sha:execFileSync('git',['rev-parse','HEAD'],{encoding:'utf8'}).trim(),
    headed,idleMs,fixture:{publicBooks:1000,publicChapters:1099,longChapters:100},
    catalogue:[],lifecycle:null,tabs:{scale:[],idle:[]}};
  try{
    const session=await browser.newBrowserCDPSession();
    console.log('TOR_CLIENT_PERF_SESSION_CASE catalogue');
    await catalogue(browser,report);
    console.log('TOR_CLIENT_PERF_SESSION_CASE distinct-chapters');
    await lifecycle(browser,session,report);
    console.log('TOR_CLIENT_PERF_SESSION_CASE tabs');
    await tabs(browser,session,report);
    assert.equal(report.catalogue.length,2);
    assert.equal(report.lifecycle.checkpoints.length,11);
    assert.equal(report.tabs.scale.length,4);
    if(headed)assert(nativeFocus.count()>=20,'native-focus adapter did not observe the original CDP requests');
    report.nativeFocusOverrides=nativeFocus?.count()||0;
    report.complete=true;
    console.log('TOR_CLIENT_PERF_SESSION '+JSON.stringify({
      fixture:report.fixture,headed,idleMs,
      home:report.catalogue.map(x=>({device:x.device,cold:x.home[0].cards,warm:x.home[1].cards,
        heap:x.home[0].performance.heap.usedSize,dom:x.home[0].performance.dom.nodes,
        catalogueFixtureLinks:x.catalogueFixtureLinks})),
      chapters:report.lifecycle.distinctChapters,
      heap:report.lifecycle.checkpoints.map(x=>({number:x.number,bytes:x.sample.heap.usedSize,nodes:x.sample.dom.nodes})),
      history:report.lifecycle.history.map(({sample,...x})=>x),
      tabs:report.tabs.scale.map(x=>({count:x.count,visibility:x.visibility,
        renderer:x.processes.renderer||null})),
      idle:report.tabs.idle,afterClose:report.tabs.afterClose.remaining
    }));
  }finally{
    report.nativeFocusOverrides=nativeFocus?.count()||0;
    console.log('TOR_CLIENT_PERF_NATIVE_FOCUS '+JSON.stringify({headed,overrides:report.nativeFocusOverrides}));
    try{writeReport(OUT,'session-scale.json',report);await browser.close();}
    finally{nativeFocus?.restore();}
  }
}
main().catch(error=>{console.error(error.message);process.exitCode=1;});
