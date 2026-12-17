// Exact standalone compact path, not the experimental deferred format.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const {execFileSync}=require('node:child_process');
const {chromium}=require(process.env.TOR_SCALE_PLAYWRIGHT);
const origin='http://127.0.0.1:3089', mode=process.argv[2], url=process.env.TEST_DATABASE_URL;
assert.ok(['disabled','reenabled'].includes(mode));
assert.equal(process.env.GITHUB_ACTIONS,'true');
assert.match(url,/^postgresql:\/\/tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432\/tor_ci$/);
const previous=fs.readFileSync(process.env.RUNNER_TEMP+'/flow-standard-replay.bin');
assert.equal(previous[0],1);
const snapshot=()=>JSON.parse(execFileSync('psql',['-X','-qAt','-v','ON_ERROR_STOP=1',url,'-c',
  `SELECT json_build_object('pages',(SELECT count(*) FROM flow_engine_pages),
     'receipts',(SELECT count(*) FROM flow_engine_receipts),
     'rendered',(SELECT COALESCE(sum(rendered),0) FROM flow_engine_hourly),
     'legacy',(SELECT count(*) FROM flow_observation_proofs))`],{encoding:'utf8'}));
(async()=>{
  const browser=await chromium.launch({headless:true,args:['--no-sandbox']});
  try {
    const before=snapshot();
    assert.equal(before.pages,1);assert.equal(before.receipts,1);
    assert.ok(before.rendered>0);assert.equal(before.legacy,0);
    const page=await browser.newPage({javaScriptEnabled:false});
    assert.equal((await page.goto(origin+'/')).status(),200);
    assert.equal(await page.locator('[data-flow-proof]').count(),0);
    const marker=page.locator('meta[name="tor-flow-page"][data-mode="compact"]');
    assert.equal(await marker.count(),mode==='disabled'?0:1);
    const navigated=snapshot();
    assert.deepEqual(navigated,{...before,pages:before.pages+(mode==='disabled'?0:1)});
    const submit=(data,source=origin)=>page.request.post(origin+'/api/v1/flow/observations',
      {headers:{origin:source,'content-type':'application/octet-stream','x-tor-observation':'1'},data});
    assert.equal((await submit(previous,'https://outside-fixture.invalid')).status(),403);
    const status=(await submit(previous)).status();
    assert.equal(status,mode==='disabled'?415:204);
    assert.deepEqual(snapshot(),navigated);
    console.log('FLOW_STANDARD_RESTART_OK mode='+mode+' status='+status+' rendered='+before.rendered);
    if(mode==='reenabled'){
      const tag=Buffer.from(await marker.getAttribute('content'),'base64url');
      assert.equal(tag.length,32);
      const n=Number(await marker.getAttribute('data-cards'));
      assert.ok(n>=1&&n<=128);
      const frame=Buffer.alloc(36+3*Math.ceil(n/8));
      frame.set([1,n,1,0]);frame.set(tag,4);frame[36]=1;
      assert.equal((await submit(frame)).status(),204);
      assert.equal((await submit(frame)).status(),204);
      for(let i=0;i<60;i++){
        if(snapshot().rendered===before.rendered+1) break;
        await new Promise(resolve=>setTimeout(resolve,100));
      }
      const after=snapshot();
      assert.deepEqual(after,{...navigated,receipts:before.receipts+1,rendered:before.rendered+1});
      console.log('FLOW_STANDARD_FRESH_AFTER_RESTART_OK rendered='+after.rendered);
    }
  }finally{await browser.close();}
})().catch(err=>{console.error(err.name+': '+err.message);process.exitCode=1;});
