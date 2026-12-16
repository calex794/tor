'use strict';
// Disabled-by-default rehearsal: one disposable PostgreSQL, actual TOR process restart.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const {execFileSync}=require('node:child_process');
const {createHash}=require('node:crypto');
const {chromium}=require('playwright');
const db=process.env.APP_URL||'',url=new URL(db);
const base=process.env.TOR_RELEASE_BASE||'',state=process.env.TOR_RELEASE_STATE||'';
const phase=process.argv[2];
assert.equal(process.env.GITHUB_ACTIONS,'true');
assert.equal(url.protocol,'postgresql:');
assert.equal(url.hostname,'127.0.0.1');
assert.equal(url.port,'5432');
assert.equal(url.pathname,'/tor_ci');
assert.equal(url.username,'tor_app');
assert.equal(base,'http://127.0.0.1:3108');
assert.ok(state.startsWith(process.env.RUNNER_TEMP+'/') && /flow-release-drill\.json$/.test(state));
assert.ok(['prepare','freeze','verify'].includes(phase));
function sql(text){
  return execFileSync('psql',['-XAtq','-v','ON_ERROR_STOP=1','--dbname',db,'-c',text],
    {encoding:'utf8',env:{...process.env,PGOPTIONS:'-c statement_timeout=5000 -c lock_timeout=1500'}}).trim();
}
function digest(token){
  assert.match(token,/^[A-Za-z0-9_-]{43}$/);
  return createHash('sha256').update(Buffer.from(token,'base64url')).digest('hex');
}
async function waitFor(fn,why){
  for(let i=0;i<100;i++){
    if(await fn())return;
    await new Promise(resolve=>setTimeout(resolve,75));
  }
  throw Error(why);
}
function getState(){
  const data=JSON.parse(fs.readFileSync(state,'utf8'));
  assert.ok(Number.isSafeInteger(data.book)&&data.book>0);
  assert.match(data.label,/^FlowReleaseDrill[0-9]+$/);
  assert.match(data.page,/^[a-f0-9]{64}$/);
  return data;
}
function compactSnapshot(book){
  return sql("SELECT concat_ws(',',count(*),COALESCE(sum(opportunities),0),COALESCE(sum(rendered),0),COALESCE(sum(views),0),COALESCE(sum(clicks),0)) FROM flow_engine_hourly WHERE book_id="+book);
}
function confirmPage(page){
  return sql("SELECT opportunities_applied AND pending_count=0 FROM flow_engine_pages WHERE digest=decode('"+page+"','hex')")==='t';
}
async function visit(label,book,compact,onPage){
  const browser=await chromium.launch({headless:true});
  try {
    const page=await browser.newPage({viewport:{width:1440,height:900}});
    const fresh=await page.goto(base+'/catalog?q='+label,{waitUntil:'domcontentloaded'});
    assert.equal(fresh.status(),200);
    assert.equal((await fresh.allHeaders())['cache-control'],'no-store');
    const card=page.locator('.catalog-grid article[data-flow-proof]').filter({
      has:page.locator('a[data-flow-link][href="/books/'+book+'"]')
    });
    assert.equal(await card.count(),1);
    const legacy=digest(await card.getAttribute('data-flow-proof'));
    const marker=page.locator('meta[name="tor-flow-page"]');
    assert.equal(await marker.count(),compact?1:0);
    const path=compact?digest(await marker.getAttribute('content')):null;
    await card.scrollIntoViewIfNeeded();
    await waitFor(()=>sql("SELECT rendered::int||','||viewed::int FROM flow_observation_proofs WHERE digest=decode('"+legacy+"','hex')")==='1,1','legacy observer did not record actual view');
    if(onPage)await onPage(page,path,legacy);
    return path;
  }finally{await browser.close();}
}
(async()=>{
  assert.equal(sql('SELECT current_database(),current_user'),'tor_ci|tor_app');
  if(phase==='prepare'){
    const label='FlowReleaseDrill'+Date.now();
    const book=Number(sql("INSERT INTO books(source_identity,target_language,title,visibility,access_level) VALUES('ci:"+label+"','ru','"+label+"','public','basic') RETURNING id"));
    assert.ok(Number.isSafeInteger(book)&&book>0);
    const page=await visit(label,book,true,async(_,hash)=>{
      await waitFor(()=>confirmPage(hash)&&Number(compactSnapshot(book).split(',')[3])>0,'compact accepted view was not applied');
    });
    fs.writeFileSync(state,JSON.stringify({book,label,page}));
    console.log('FLOW_RELEASE_PREPARED both collectors recorded on one managed fixture');
    return;
  }
  const data=getState();
  if(phase==='freeze'){
    const stillUp=await fetch(base+'/readyz',{signal:AbortSignal.timeout(1000)}).then(()=>true,()=>false);
    assert.equal(stillUp,false,'rehearsal must stop old listener before the restart');
    assert.equal(confirmPage(data.page),true);
    const frozen=compactSnapshot(data.book);
    assert.ok(Number(frozen.split(',')[3])>0);
    fs.writeFileSync(state,JSON.stringify({...data,frozen}));
    console.log('FLOW_RELEASE_FROZEN managed stop retained prior evidence');
    return;
  }
  assert.match(data.frozen,/^\d+(,\d+){4}$/);
  await visit(data.label,data.book,false,async(page,_,legacy)=>{
    const status=await page.evaluate(async ()=>(await fetch('/api/v1/flow/observations',{
      method:'POST',headers:{'Content-Type':'application/octet-stream','X-Tor-Observation':'1'},
      body:new Uint8Array([0]),
    })).status);
    assert.equal(status,415);
    assert.equal(sql("SELECT count(*) FROM flow_engine_shadow_links WHERE legacy_digest=decode('"+legacy+"','hex')"),'0');
  });
  assert.equal(compactSnapshot(data.book),data.frozen,'turning off must preserve prior aggregates');
  assert.equal(confirmPage(data.page),true,'accepted compact witness must survive off restart');
  console.log('FLOW_RELEASE_ROLLBACK_OK default-off restart preserved pending-free compact evidence and recorded new legacy view');
})().catch(err=>{console.error(err);process.exitCode=1;});
