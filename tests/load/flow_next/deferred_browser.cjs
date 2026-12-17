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
    let first, digest, rendered, firstMasks;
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
          firstMasks = Array.from({length:3},(_,kind) => {
            const full = Buffer.alloc(16);
            frame.subarray(36+kind*width,36+(kind+1)*width).copy(full);
            return full;
          });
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
    const roster = await page.locator('[data-flow-index]').evaluateAll(nodes =>
      nodes.map(node => {
        const link = node.querySelector('a[data-flow-link]');
        const path = link ? new URL(link.href).pathname : '';
        const match = /^\/books\/([1-9][0-9]*)\/?$/.exec(path);
        return {ordinal:Number(node.dataset.flowIndex), book:match?.[1] ?? ''};
      }));
    assert.equal(roster.length, rendered);
    assert.ok(roster.every(row => row.book), 'each fixture card must link to its book');
    assert.equal(new Set(roster.map(row => row.ordinal)).size, roster.length);
    assert.ok(firstMasks[1].every(b => b === 0) && firstMasks[2].every(b => b === 0),
      'the first fixture packet should contain only render events');
    const expected = new Map();
    for (const {ordinal,book} of roster) {
      assert.ok(Number.isInteger(ordinal) && ordinal >= 0 && ordinal < roster.length);
      assert.ok(firstMasks[0][ordinal >> 3] & (1 << (ordinal & 7)));
      expected.set(book,(expected.get(book) || 0) + 1);
    }
    assert.ok(expected.size >= 2, 'need distinct keys to exercise the oracle');
    let settled = false;
    for (let attempt=0;attempt<60;attempt++) {
      if (sql("SELECT count(*) FROM flow_engine_receipts WHERE page=decode('" + digest + "','hex') AND applied") === '1') {
        settled = true; break;
      }
      await sleep(100);
    }
    assert.ok(settled);
    assert.equal(sql("SELECT count(*) FROM flow_engine_receipts WHERE page=decode('" + digest + "','hex')"),'1');
    const acceptedMasks = JSON.parse(sql("SELECT json_build_array(encode(rendered,'hex'),encode(viewed,'hex'),encode(clicked,'hex')) FROM flow_engine_receipts WHERE page=decode('" + digest + "','hex')"));
    assert.deepEqual(acceptedMasks, firstMasks.map(mask => mask.toString('hex')));
    const actual = JSON.parse(sql(`SELECT COALESCE(json_agg(row_to_json(x)),'[]')
       FROM (SELECT book_id::text AS book,surface,campaign_id,slot,rendered,views,clicks
             FROM flow_engine_hourly ORDER BY book_id,surface,campaign_id,slot) x`));
    const keyOrder = (left,right) => Number(left.book)-Number(right.book);
    const expectedRows = [...expected].map(([book,n]) =>
      ({book,surface:'home',campaign_id:0,slot:'',rendered:n,views:0,clicks:0})).sort(keyOrder);
    assert.deepEqual(actual, expectedRows);
    const shifted = actual.map(row => ({...row}));
    shifted[0].rendered--;
    shifted[1].rendered++;
    assert.equal(shifted.reduce((acc,row) => acc+row.rendered,0),rendered);
    assert.throws(() => assert.deepEqual(shifted,expectedRows), {code:'ERR_ASSERTION'});
    console.log('FLOW_DEFERRED_PLACEMENT_ORACLE_OK keys='+expected.size);
    assert.equal(sql('SELECT count(*) FROM flow_observation_proofs'),'0');
    console.log('FLOW_DEFERRED_BROWSER_ONCE_OK rendered='+rendered);
  } finally { await browser.close(); }
})().catch(err => { console.error(err.name+': '+err.message); process.exitCode = 1; });
