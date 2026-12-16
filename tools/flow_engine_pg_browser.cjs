'use strict';
// Actual compact-shadow startup, HTML, Chromium fetch and restricted PG18.
// Never run against a deployed database or server.
const {chromium} = require('playwright');
const {execFileSync} = require('node:child_process');
const {createHash} = require('node:crypto');
const assert = require('node:assert/strict');

const db = process.env.APP_URL || '';
const base = process.env.TOR_EXPOSURE_BASE || '';
const parsed = new URL(db);
assert.equal(process.env.GITHUB_ACTIONS, 'true');
assert.equal(parsed.protocol, 'postgresql:');
assert.equal(parsed.hostname, '127.0.0.1');
assert.equal(parsed.port, '5432');
assert.equal(parsed.pathname, '/tor_ci');
assert.equal(parsed.username, 'tor_app');
assert.match(base, /^http:\/\/127\.0\.0\.1:\d+$/);

function sql(statement) {
  return execFileSync('psql', ['-XAtq', '-v', 'ON_ERROR_STOP=1', '--dbname', db, '-c', statement],
    {encoding: 'utf8', env: {...process.env, PGOPTIONS: '-c statement_timeout=5000 -c lock_timeout=2000'}}).trim();
}
function digest(token) {
  assert.match(token, /^[A-Za-z0-9_-]{43}$/);
  return createHash('sha256').update(Buffer.from(token, 'base64url')).digest('hex');
}
async function until(predicate, message) {
  const end = Date.now() + 10000;
  while (Date.now() < end) {
    if (await predicate()) return;
    await new Promise(resolve => setTimeout(resolve, 50));
  }
  throw new Error(message);
}
function legacyBits(hash) {
  return sql("SELECT rendered::int||','||viewed::int||','||clicked::int FROM flow_observation_proofs WHERE digest=decode('" + hash + "','hex')");
}
function compactBits(hash) {
  return sql("SELECT (get_byte(rendered,0)&1)||','||(get_byte(viewed,0)&1)||','||(get_byte(clicked,0)&1) FROM flow_engine_pages WHERE digest=decode('" + hash + "','hex') AND opportunities_applied AND pending_count=0");
}
async function open(page, label) {
  const response = await page.goto(base + '/catalog?q=' + label, {waitUntil:'domcontentloaded'});
  assert.equal(response.status(), 200);
  assert.equal((await response.allHeaders())['cache-control'], 'no-store');
  const marker = page.locator('meta[name="tor-flow-page"]');
  assert.equal(await marker.getAttribute('data-cards'), '1');
  const card = page.locator('.catalog-grid article[data-flow-proof]');
  assert.equal(await card.count(), 1);
  const old = digest(await card.getAttribute('data-flow-proof'));
  const compact = digest(await marker.getAttribute('content'));
  assert.equal(sql("SELECT count(*) FROM flow_engine_shadow_links WHERE page=decode('" + compact + "','hex') AND legacy_digest=decode('" + old + "','hex') AND ordinal=0"), '1');
  return {card, old, compact};
}
function cleanup(book) {
  // The only compact pages eligible for removal contain this unique fixture
  // book and no other book. Lock the exact pages before reading reservations.
  const hashes = sql("SELECT DISTINCT encode(p.digest,'hex') FROM flow_engine_pages p JOIN flow_engine_shadow_links l ON l.page=p.digest WHERE l.book_id=" + book +
    " AND NOT EXISTS(SELECT 1 FROM flow_engine_shadow_links x WHERE x.page=p.digest AND x.book_id<>" + book + ")");
  if (hashes) {
    const ids = hashes.split('\n').map(hash => {
      assert.match(hash, /^[a-f0-9]{64}$/);
      return "decode('" + hash + "','hex')";
    }).join(',');
    sql("BEGIN; SELECT digest FROM flow_engine_pages WHERE digest IN (" + ids + ") ORDER BY digest FOR UPDATE;" +
      " UPDATE flow_engine_capacity c SET live_cards=c.live_cards-x.cards,pending_receipts=c.pending_receipts-x.pending FROM (SELECT shard,sum(cards)::bigint AS cards,sum(pending_count)::bigint AS pending FROM flow_engine_pages WHERE digest IN (" + ids + ") GROUP BY shard) x WHERE c.shard=x.shard;" +
      " DELETE FROM flow_engine_receipts WHERE page IN (" + ids + "); DELETE FROM flow_engine_pages WHERE digest IN (" + ids + "); COMMIT");
  }
  sql("DELETE FROM flow_engine_hourly WHERE book_id=" + book + "; DELETE FROM flow_engine_shadow_hourly WHERE book_id=" + book);
  sql("BEGIN; SELECT live_proofs FROM flow_observation_state WHERE singleton FOR UPDATE;" +
    " WITH deleted AS (DELETE FROM flow_observation_proofs WHERE book_id=" + book + " RETURNING 1) UPDATE flow_observation_state SET live_proofs=live_proofs-(SELECT count(*) FROM deleted) WHERE singleton;" +
    " DELETE FROM flow_observation_hourly WHERE book_id=" + book + "; DELETE FROM books WHERE id=" + book + "; COMMIT");
}
(async () => {
  let book, browser;
  try {
    assert.equal(sql('SELECT count(*) FROM _sqlx_migrations WHERE version IN (202999212200,202999212201) AND success'), '2');
    const label = 'FlowEngineBrowser' + Date.now();
    book = Number(sql("INSERT INTO books(source_identity,target_language,title,visibility,access_level) VALUES('ci:" + label + "','ru','" + label + "','public','basic') RETURNING id"));
    assert.ok(Number.isSafeInteger(book) && book > 0);
    browser = await chromium.launch({headless:true});
    const nojs = await browser.newContext({javaScriptEnabled:false, viewport:{width:1440,height:900}});
    const silent = await open(await nojs.newPage(), label);
    await until(() => legacyBits(silent.old)==='0,0,0' && compactBits(silent.compact)==='0,0,0', 'no-JS opportunities were not independently committed');
    await nojs.close();

    const js = await browser.newContext({viewport:{width:1440,height:900}});
    const page = await js.newPage();
    const packets = [];
    page.on('request', request => {
      if (request.url() === base + '/api/v1/flow/observations' && request.headers()['content-type']==='application/octet-stream') packets.push(request.postDataBuffer());
    });
    const observed = await open(page, label);
    await observed.card.scrollIntoViewIfNeeded();
    await until(() => legacyBits(observed.old)==='1,1,0' && compactBits(observed.compact)==='1,1,0', 'real browser DOM/view parity did not reach both journals');
    assert.ok(packets.length > 0);
    assert.ok(packets.every(frame => frame && frame[0]===1 && frame[1]===1));
    await observed.card.locator('a[data-flow-link]').click();
    await page.waitForURL(base + '/books/' + book);
    await until(() => legacyBits(observed.old)==='1,1,1' && compactBits(observed.compact)==='1,1,1', 'actual navigation click did not reach both journals');
    assert.deepEqual(await js.cookies(), []);
    assert.equal(await page.evaluate(() => localStorage.length+sessionStorage.length), 0);
    console.log('FLOW_ENGINE_BROWSER_OK: managed startup, linked catalog page, no-JS unknown, Chromium binary DOM/view/click parity');
  } finally {
    if (browser) await browser.close();
    if (book) cleanup(book);
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
