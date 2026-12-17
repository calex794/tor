// Synthetic loopback fixture. Assert independently against PostgreSQL.
const assert = require('node:assert/strict');
const {execFileSync} = require('node:child_process');
const {createHash} = require('node:crypto');
const {chromium} = require(process.env.TOR_SCALE_PLAYWRIGHT);
const origin = 'http://127.0.0.1:3089';
const url = process.env.TEST_DATABASE_URL;
assert.equal(process.env.GITHUB_ACTIONS, 'true');
assert.match(url, /^postgresql:\/\/tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432\/tor_ci$/);
const sql = query => execFileSync('psql',['-X','-qAt','-v','ON_ERROR_STOP=1',url,'-c',query],
  {encoding:'utf8'}).trim();
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
function deferred() {
  let yes, no;
  const promise = new Promise((resolve,reject) => { yes = resolve; no = reject; });
  promise.catch(() => {});
  return {promise,yes,no};
}
(async () => {
  const browser = await chromium.launch({headless:true,args:['--no-sandbox']});
  try {
    assert.equal(sql('SELECT count(*) FROM flow_engine_pages'), '0');
    const page = await browser.newPage();
    const seen = deferred(), retry = deferred();
    let first, digest, rendered;
    await page.route(origin+'/api/v1/flow/observations', async route => {
      try {
        const payload = route.request().postDataBuffer();
        if (!first) {
          assert.equal(payload[0],3);
          first = payload;
          const len = first.readUInt16BE(1), frame = first.subarray(3 + len);
          const tag = frame.subarray(4,36);
          digest = createHash('sha256').update(tag).digest('hex');
          const width = Math.ceil(frame[1]/8);
          rendered = [...frame.subarray(36,36+width)]
            .reduce((acc,b) => acc + b.toString(2).replaceAll('0','').length,0);
          assert.ok(rendered > 0);
          assert.equal(sql('SELECT count(*) FROM flow_engine_pages'), '0');
          const response = await route.fetch();
          assert.equal(response.status(),204);
          assert.equal(sql("SELECT count(*) FROM flow_engine_receipts WHERE page=decode('" + digest + "','hex')"), '1');
          await route.abort();
          seen.yes();
        } else if (payload?.equals(first)) {
          const response = await route.fetch();
          assert.equal(response.status(),204);
          await route.fulfill({response});
          retry.yes();
        } else {
          await route.abort();
        }
      } catch (error) {
        seen.no(error); retry.no(error);
        try { await route.abort(); } catch (_) {}
      }
    });
    const main = await page.goto(origin+'/', {waitUntil:'domcontentloaded'});
    assert.equal(main.status(),200);
    assert.ok(await page.locator('meta[data-deferred-marker][data-mode="compact"]').count());
    assert.equal(await page.locator('[data-flow-proof]').count(),0);
    let timer;
    await Promise.race([
      Promise.all([seen.promise,retry.promise]),
      new Promise((_,reject) => { timer = setTimeout(() => reject(Error('no exact browser retry')),12000); })
    ]).finally(() => clearTimeout(timer));
    let settled = false;
    for (let attempt=0;attempt<60;attempt++) {
      if (sql("SELECT count(*) FROM flow_engine_receipts WHERE page=decode('" + digest + "','hex') AND applied") === '1') {
        settled = true; break;
      }
      await sleep(100);
    }
    assert.ok(settled);
    assert.equal(sql("SELECT count(*) FROM flow_engine_receipts WHERE page=decode('" + digest + "','hex')"),'1');
    assert.equal(Number(sql('SELECT COALESCE(sum(rendered),0) FROM flow_engine_hourly')),rendered);
    assert.equal(sql('SELECT count(*) FROM flow_observation_proofs'),'0');
    const replayFile = process.env.TOR_DEFERRED_REPLAY_FILE;
    if (replayFile) {
      assert.equal(replayFile, process.env.RUNNER_TEMP + '/flow-deferred-replay.bin');
      require('node:fs').writeFileSync(replayFile,first,{mode:0o600,flag:'wx'});
    }
    console.log('FLOW_DEFERRED_BROWSER_ONCE_OK rendered='+rendered);
  } finally { await browser.close(); }
})().catch(err => { console.error(err.name+': '+err.message); process.exitCode = 1; });
