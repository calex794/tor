'use strict';
// A committed HTML page can be lost before Chromium receives it.
// Run only after the load metrics are collected, against the disposable fixture.
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const { createHash } = require('node:crypto');
const { chromium } = require(process.env.TOR_SCALE_PLAYWRIGHT);
const origin = process.env.TOR_SCALE_ORIGIN;
const database = process.env.TOR_TEST_PROOF_DB;
assert.equal(process.env.GITHUB_ACTIONS, 'true');
assert.equal(process.env.TOR_SCALE_FIXTURE_ACK, 'synthetic-only');
assert.equal(origin, 'http://127.0.0.1:3089');
assert.match(database, /^postgresql:\/\/tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432\/tor_scale_probe$/);
function sql(query) {
  return execFileSync('psql', ['-XqAt', '-v', 'ON_ERROR_STOP=1', database, '-c', query],
    { encoding: 'utf8', timeout: 3000 }).trim();
}
function digest(token) {
  assert.match(token, /^[A-Za-z0-9_-]{43}$/);
  return createHash('sha256').update(Buffer.from(token, 'base64url')).digest('hex');
}
function lostState(id) {
  return sql("SELECT p.opportunities_applied,p.pending_count,(SELECT count(*) FROM flow_engine_receipts r WHERE r.page=p.digest) FROM flow_engine_pages p WHERE p.digest=decode('" + id + "','hex')");
}
(async () => {
  assert.equal(sql('SELECT current_database(),current_user'), 'tor_scale_probe|tor_app');
  const browser = await chromium.launch({ headless:true });
  try {
    const page = await browser.newPage({ javaScriptEnabled:false });
    let upstreamId;
    await page.route(origin+'/', async route => {
      const result = await route.fetch();
      assert.equal(result.status(),200);
      const html = await result.text();
      const token = html.match(/<meta name="tor-flow-page" content="([A-Za-z0-9_-]{43})"/)?.[1];
      upstreamId = digest(token);
      await route.abort('failed');
    }, { times:1 });
    await assert.rejects(page.goto(origin+'/',{timeout:5000}),/net::ERR_FAILED/);
    assert.ok(upstreamId, 'upstream completed before the browser response was aborted');
    let state='';
    for(let i=0;i<20;i++){
      state=lostState(upstreamId);
      assert.match(state,/^[tf]\|0\|0$/);
      if(state==='t|0|0')break;
      await new Promise(resolve=>setTimeout(resolve,100));
    }
    assert.equal(state,'t|0|0','a lost page records opportunities but no browser receipt');
    console.log('FLOW_SCALE_LOST_HTML_PERSISTENCE_OK registered=true projected=true receipts=0');
    // Chromium may still be committing its error document after a canceled
    // navigation. A fresh browser context cannot inherit that navigation.
    await page.close();
    const recoveryPage=await browser.newPage({ javaScriptEnabled:false });
    const recovered=await recoveryPage.goto(origin+'/',{waitUntil:'domcontentloaded',timeout:5000});
    assert.equal(recovered.status(),200);
    const next=await recoveryPage.locator('meta[name="tor-flow-page"]').getAttribute('content',{timeout:1500});
    assert.notEqual(digest(next),upstreamId);
    console.log('FLOW_SCALE_LOST_HTML_OK registered=true projected=true receipts=0 fresh_marker=true');
  } finally { await browser.close(); }
})().catch(err=>{ console.error(String(err)); process.exitCode=1; });
