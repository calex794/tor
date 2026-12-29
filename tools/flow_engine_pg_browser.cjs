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
async function until(predicate, message, timeout = 10000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    if (await predicate()) return;
    await new Promise(resolve => setTimeout(resolve, 50));
  }
  throw new Error(message);
}
function legacyBits(hash) {
  return sql("SELECT rendered::int||','||viewed::int||','||clicked::int FROM flow_observation_proofs WHERE digest=decode('" + hash + "','hex')");
}
function compactBits(hash, ordinal) {
  const byte = ordinal >>> 3, bit = 1 << (ordinal & 7);
  const fields = ['rendered','viewed','clicked'].map(field =>
    '((get_byte(' + field + ',' + byte + ')&' + bit + ')<>0)::int');
  return sql("SELECT " + fields.join("||','||") + " FROM flow_engine_pages WHERE digest=decode('" + hash + "','hex') AND opportunities_applied AND pending_count=0");
}
async function open(page, label, book) {
  const response = await page.goto(base + '/catalog?q=' + label, {waitUntil:'domcontentloaded'});
  assert.equal(response.status(), 200);
  assert.equal((await response.allHeaders())['cache-control'], 'no-store');
  const marker = page.locator('meta[name="tor-flow-page"]');
  const proofs = await page.locator('[data-flow-proof]').evaluateAll(nodes =>
    nodes.map(node => node.getAttribute('data-flow-proof')));
  assert.ok(proofs.length > 0 && proofs.length <= 128);
  assert.equal(new Set(proofs).size, proofs.length, 'each DOM occurrence needs a distinct legacy proof');
  assert.equal(await marker.getAttribute('data-cards'), String(proofs.length));
  const card = page.locator('.catalog-grid article[data-flow-proof]').filter({
    has: page.locator('a[data-flow-link][href="/books/' + book + '"]'),
  });
  assert.equal(await card.count(), 1);
  const token = await card.getAttribute('data-flow-proof');
  const ordinal = Number(await card.getAttribute('data-flow-index'));
  assert.ok(Number.isInteger(ordinal) && ordinal >= 0 && ordinal < proofs.length);
  assert.ok(proofs.includes(token));
  const indices = await page.locator('[data-flow-proof]').evaluateAll(nodes =>
    nodes.map(node => Number(node.getAttribute('data-flow-index'))).sort((a,b)=>a-b));
  assert.deepEqual(indices, Array.from({length:proofs.length},(_,index)=>index));
  const old = digest(token);
  const compact = digest(await marker.getAttribute('content'));
  assert.equal(sql("SELECT count(*) FROM flow_engine_shadow_links WHERE page=decode('" + compact + "','hex') AND legacy_digest=decode('" + old + "','hex') AND ordinal=" + ordinal), '1');
  return {card, old, compact, ordinal, count: proofs.length};
}
async function loseFirstViewReply(page) {
  const evidence = {frame: null, dropped: false, replayed: 0, target: null};
  await page.route(base + '/api/v1/flow/observations', async route => {
    const request = route.request();
    const frame = request.postDataBuffer();
    const target = evidence.target;
    if (request.headers()['content-type'] !== 'application/octet-stream' || !target ||
        !frame || frame.length < 39 || frame[1] !== target.count ||
        createHash('sha256').update(frame.subarray(4,36)).digest('hex') !== target.compact ||
        (frame[36+Math.ceil(target.count/8)+(target.ordinal>>>3)] & 1<<(target.ordinal&7)) === 0) {
      return route.continue();
    }
    const selected = evidence.frame;
    if (selected && frame.readUInt16LE(2) !== selected.readUInt16LE(2)) {
      return route.continue();
    }
    if (!selected) evidence.frame = frame;
    else assert.deepEqual(frame, selected, 'retried view must preserve every byte');
    // Let TOR commit before dropping the first acknowledgment in Chromium.
    const committed = await route.fetch();
    assert.equal(committed.status(), 204);
    if (!selected) {
      evidence.dropped = true;
      return route.abort('failed');
    }
    evidence.replayed += 1;
    return route.fulfill({response: committed});
  });
  return evidence;
}
function heartbeatMask(hash) {
  assert.match(hash, /^[a-f0-9]{64}$/);
  return sql("SELECT heartbeat_mask FROM flow_engine_pages WHERE digest=decode('" + hash + "','hex')");
}
async function proveHeartbeat(browser, label, book, silent) {
  const context = await browser.newContext({viewport:{width:1440,height:900}});
  try {
    const page = await context.newPage();
    await page.bringToFront();
    let frame, accepted = 0, target;
    await page.route(base + '/api/v1/flow/observations', async route => {
      const request = route.request(), bytes = request.postDataBuffer();
      if (!bytes || bytes[0] !== 2 || bytes[1] !== 1 || !target ||
          createHash('sha256').update(bytes.subarray(2)).digest('hex') !== target.compact ||
          request.headers()['content-type'] !== 'application/octet-stream') return route.continue();
      assert.equal(bytes.length, 34);
      assert.equal(request.headers().cookie, undefined);
      if (frame) assert.deepEqual(bytes, frame, 'heartbeat retries must preserve bytes');
      const committed = await route.fetch();
      assert.equal(committed.status(), 204);
      accepted += 1;
      if (!frame) {
        frame = bytes;
        return route.abort('failed');
      }
      return route.fulfill({response: committed});
    });
    target = await open(page, label, book);
    assert.equal(await page.locator('meta[name="tor-flow-page"]').getAttribute('data-heartbeat'), '1');
    assert.equal(await page.evaluate(() => document.visibilityState), 'visible');
    assert.equal(heartbeatMask(target.compact), '0');
    // A future slot cannot be admitted just because the page token is valid.
    const premature = await page.evaluate(async () => {
      const raw = document.querySelector('meta[name="tor-flow-page"]').content;
      const tag = Uint8Array.from(atob(raw.replace(/-/g,'+').replace(/_/g,'/') + '='), ch => ch.charCodeAt(0));
      const body = new Uint8Array(34);
      body.set([2,29]); body.set(tag,2);
      return (await fetch('/api/v1/flow/observations', {method:'POST',credentials:'omit',
        headers:{'Content-Type':'application/octet-stream','X-Tor-Observation':'1'},body})).status;
    });
    assert.equal(premature, 425);
    assert.equal(heartbeatMask(target.compact), '0');
    // Real elapsed browser time and the real database clock, not a fake timer.
    await until(() => accepted >= 2 && heartbeatMask(target.compact)==='1',
      'foreground heartbeat did not commit and replay exactly one slot', 50000);
    assert.equal(heartbeatMask(silent.compact), '0', 'no-JS page must not fabricate heartbeat');
    assert.deepEqual(await context.cookies(), []);
    assert.equal(await page.evaluate(() => localStorage.length+sessionStorage.length), 0);
    console.log('FLOW_INTELLIGENCE_HEARTBEAT_OK: real 30-second browser slot, future slot rejected, lost acknowledgement replay preserves one bit, no-JS unknown');
  } finally {
    await context.close();
  }
}
function confirmViewReceipt(hash, seq, ordinal) {
  const byte = ordinal >>> 3, bit = 1 << (ordinal & 7);
  return sql("SELECT count(*)||','||count(*) FILTER(WHERE applied AND (get_byte(viewed," + byte + ")&" + bit + ")<>0) " +
    "FROM flow_engine_receipts WHERE page=decode('" + hash + "','hex') AND sequence=" + seq);
}
function reportViewsMatchExactPositions(book) {
  const pair = sql("SELECT " +
    "(SELECT COALESCE(sum(views),0) FROM flow_engine_hourly WHERE book_id=" + book + ")||','||" +
    "(SELECT count(*) FROM flow_engine_shadow_links l JOIN flow_engine_pages p ON p.digest=l.page " +
    "WHERE l.book_id=" + book + " AND (get_byte(p.viewed,l.ordinal/8)&(1<<(l.ordinal%8)))<>0)");
  const [reported, projected] = pair.split(',').map(Number);
  return reported > 0 && reported === projected;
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
    const silent = await open(await nojs.newPage(), label, book);
    await until(() => legacyBits(silent.old)==='0,0,0' && compactBits(silent.compact, silent.ordinal)==='0,0,0', 'no-JS opportunities were not independently committed');
    await nojs.close();

    const js = await browser.newContext({viewport:{width:1440,height:900}});
    const page = await js.newPage();
    const packets = [];
    const missed = await loseFirstViewReply(page);
    page.on('request', request => {
      if (request.url() === base + '/api/v1/flow/observations' && request.headers()['content-type']==='application/octet-stream') packets.push(request.postDataBuffer());
    });
    const observed = await open(page, label, book);
    missed.target = observed;
    await observed.card.scrollIntoViewIfNeeded();
    await until(() => legacyBits(observed.old)==='1,1,0' && compactBits(observed.compact, observed.ordinal)==='1,1,0', 'real browser DOM/view parity did not reach both journals');
    await until(() => missed.dropped && missed.replayed > 0,
      'Chromium did not repeat the committed view whose response was lost');
    assert.equal(confirmViewReceipt(observed.compact, missed.frame.readUInt16LE(2), observed.ordinal), '1,1');
    await until(() => reportViewsMatchExactPositions(book),
      'replayed view must not increase aggregate beyond distinct projected occurrences');
    assert.ok(packets.length > 0);
    assert.ok(packets.every(frame => frame && frame[0]===1 && frame[1]===observed.count));
    const links = await observed.card.locator('a[data-flow-link]').evaluateAll(nodes =>
      nodes.map(node => node.getAttribute('href')));
    assert.deepEqual(links, ['/books/' + book, '/books/' + book]);
    await observed.card.locator('h3 a[data-flow-link]').click();
    await page.waitForURL(base + '/books/' + book);
    await until(() => legacyBits(observed.old)==='1,1,1' && compactBits(observed.compact, observed.ordinal)==='1,1,1', 'actual navigation click did not reach both journals');
    assert.deepEqual(await js.cookies(), []);
    assert.equal(await page.evaluate(() => localStorage.length+sessionStorage.length), 0);
    console.log('FLOW_ENGINE_BROWSER_OK: managed startup, linked catalog page, no-JS unknown, Chromium binary DOM/view/click parity and one durable view after a lost response');
    await js.close();
    await proveHeartbeat(browser, label, book, silent);
  } finally {
    if (browser) await browser.close();
    if (book) cleanup(book);
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
