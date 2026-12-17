// Disposable loopback proof: disable/restart never re-counts a committed receipt.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const {execFileSync} = require('node:child_process');
const {chromium} = require(process.env.TOR_SCALE_PLAYWRIGHT);
const origin = 'http://127.0.0.1:3089';
const mode = process.argv[2];
assert.ok(['disabled','reenabled'].includes(mode));
assert.equal(process.env.GITHUB_ACTIONS,'true');
assert.match(process.env.TEST_DATABASE_URL,/^postgresql:\/\/tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432\/tor_ci$/);
const file = process.env.TOR_DEFERRED_REPLAY_FILE;
assert.equal(file,process.env.RUNNER_TEMP+'/flow-deferred-replay.bin');
const payload = fs.readFileSync(file);
assert.equal(payload[0],3);
const snapshot = () => execFileSync('psql',['-X','-qAt','-v','ON_ERROR_STOP=1',process.env.TEST_DATABASE_URL,
  '-c',`SELECT json_build_object('pages',(SELECT count(*) FROM flow_engine_pages),
     'receipts',(SELECT count(*) FROM flow_engine_receipts),
     'rendered',(SELECT COALESCE(sum(rendered),0) FROM flow_engine_hourly),
     'legacy',(SELECT count(*) FROM flow_observation_proofs))`],{encoding:'utf8'}).trim();
(async () => {
  const b = await chromium.launch({headless:true,args:['--no-sandbox']});
  try {
    const before = snapshot(), state = JSON.parse(before);
    assert.equal(state.pages,1); assert.equal(state.receipts,1);
    assert.ok(state.rendered>0); assert.equal(state.legacy,0);
    const page = await b.newPage({javaScriptEnabled:false});
    assert.equal((await page.goto(origin+'/')).status(),200);
    assert.equal(await page.locator('meta[data-deferred-marker]').count(),mode==='disabled'?0:1);
    assert.equal(await page.locator('[data-flow-proof]').count(),0);
    const post = source => page.request.post(origin+'/api/v1/flow/observations',
      {headers:{origin:source,'content-type':'application/octet-stream','x-tor-observation':'1'},data:payload});
    assert.equal((await post('https://outside-fixture.invalid')).status(),403);
    const status = (await post(origin)).status();
    if (mode==='disabled') assert.equal(status,415);
    else assert.ok([204,400].includes(status),'old marker must be an exact replay or stale epoch');
    assert.equal(snapshot(),before);
    console.log('FLOW_DEFERRED_RESTART_OK mode='+mode+' status='+status+' rendered='+state.rendered);
    if (mode === 'reenabled') {
      const current = page.locator('meta[data-deferred-marker]');
      const token = Buffer.from(await current.getAttribute('data-deferred-marker'),'base64url');
      const count = Number(await current.getAttribute('data-cards'));
      assert.ok(count >= 1 && count <= 128);
      const width = Math.ceil(count/8);
      const frame = Buffer.alloc(36+3*width);
      frame.set([1,count,1,0]);
      token.subarray(token.length-32).copy(frame,4);
      frame[36]=1;
      const header = Buffer.alloc(3); header[0]=3; header.writeUInt16BE(token.length,1);
      const fresh = Buffer.concat([header,token,frame]);
      const submit = () => page.request.post(origin+'/api/v1/flow/observations',
        {headers:{origin,'content-type':'application/octet-stream','x-tor-observation':'1'},data:fresh});
      assert.equal((await submit()).status(),204);
      assert.equal((await submit()).status(),204);
      for (let attempt=0;attempt<60;attempt++) {
        const after=JSON.parse(snapshot());
        if (after.rendered === state.rendered+1) break;
        await new Promise(resolve=>setTimeout(resolve,100));
      }
      const after=JSON.parse(snapshot());
      assert.deepEqual(after,{pages:state.pages+1,receipts:state.receipts+1,
        rendered:state.rendered+1,legacy:0});
      console.log('FLOW_DEFERRED_FRESH_AFTER_RESTART_OK rendered='+after.rendered);
    }
  } finally { await b.close(); }
})().catch(err=>{console.error(err.name+': '+err.message);process.exitCode=1;});
