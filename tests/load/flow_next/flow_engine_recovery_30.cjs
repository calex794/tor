'use strict';
// Disposable SCALE fixture only: real foreground timers and a forced process
// loss with a durable, unprojected receipt. No production host or credentials.
const assert = require('node:assert/strict');
const { spawn, execFileSync } = require('node:child_process');
const { createHash, randomBytes } = require('node:crypto');
const { openSync, closeSync } = require('node:fs');
const { join } = require('node:path');
const { chromium } = require(process.env.TOR_SCALE_PLAYWRIGHT);
const origin = process.env.TOR_SCALE_ORIGIN;
const database = process.env.TOR_TEST_PROOF_DB;
assert.equal(process.env.GITHUB_ACTIONS, 'true');
assert.equal(process.env.TOR_SCALE_FIXTURE_ACK, 'synthetic-only');
assert.equal(origin, 'http://127.0.0.1:3089');
assert.match(database, /^postgresql:\/\/tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432\/tor_scale_probe$/);
const root = join(process.env.RUNNER_TEMP, 'tor-flow-scale-30');
const endpoint = origin + '/api/v1/flow/observations';
const key = '1:' + randomBytes(32).toString('base64url');
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
const hash = data => createHash('sha256').update(data).digest('hex');
const sql = query => execFileSync('psql', ['-XqAt', '-v', 'ON_ERROR_STOP=1', database, '-c', query],
  { encoding: 'utf8', timeout: 4000 }).trim();
async function until(predicate, label, timeout = 10000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    if (await predicate()) return;
    await wait(100);
  }
  throw new Error(label);
}
function child(command, args, env, log) {
  const fd = openSync(join(root, log), 'w');
  let proc;
  try {
    proc = spawn(command, args, { env: { ...process.env, ...env }, stdio: ['ignore', fd, fd] });
  } finally { closeSync(fd); }
  const done = new Promise((resolve, reject) => {
    proc.once('error', reject);
    proc.once('exit', (code, signal) => resolve({ code, signal }));
  });
  // Attach a handler immediately, even before the caller awaits the result.
  done.catch(() => {});
  return { proc, done };
}
async function stop(c, signal = 'SIGTERM') {
  if (!c) return;
  if (c.proc.exitCode === null && c.proc.signalCode === null) c.proc.kill(signal);
  const result = await c.done;
  return result;
}
async function start(log) {
  const server = child('./target/release/tor-web', [], {
    TOR_FLOW_MODE: 'compact', TOR_FLOW_COMPACT_SHADOW_ENABLED: '0',
    TOR_FLOW_COMPACT_ACTIVE_KEY: key, TOR_FLOW_SCALE_DIAGNOSTIC_LOG: '1',
    TOR_AUTH_ENABLED: '1', TOR_PAID_CHECKOUT_ENABLED: '0',
    TOR_FLOW_VISITS_ENABLED: '1', TOR_RECOMMENDATIONS_ENABLED: '1',
    TOR_PUBLIC_ORIGIN: origin, TOR_LISTEN_ADDR: '127.0.0.1:3089', DATABASE_URL: database,
  }, log);
  try {
    await until(async () => {
      assert.equal(server.proc.exitCode, null, 'server exited before readiness');
      try { return (await fetch(origin + '/readyz', { signal: AbortSignal.timeout(1000) })).ok; }
      catch (_) { return false; }
    }, 'server did not become ready', 45000);
    return server;
  } catch (error) {
    await stop(server, 'SIGKILL');
    throw error;
  }
}
function pageIdentity(token) {
  assert.match(token, /^[A-Za-z0-9_-]{43}$/);
  return hash(Buffer.from(token, 'base64url'));
}
function mask(id) {
  assert.match(id, /^[a-f0-9]{64}$/);
  return sql("SELECT heartbeat_mask FROM flow_engine_pages WHERE digest=decode('" + id + "','hex')");
}
async function heartbeatProof() {
  const browsers = [];
  let load;
  try {
    // Separate browser processes keep all four pages foreground independently.
    for (let i = 0; i < 4; i++) browsers.push(await chromium.launch({ headless: true }));
    load = child('k6', ['run', '--summary-export', join(root, 'heartbeat-background-k6.json'),
      'tests/load/flow_next/flow_engine_background_30.js'],
      { TOR_FLOW_SCALE_SECONDS: '180' }, 'heartbeat-background.log');
    const pages = await Promise.all(browsers.map(async browser => {
      const page = await browser.newPage({ viewport: { width: 1360, height: 960 } });
      await page.bringToFront();
      const slots = new Set();
      let malformed = 0, legacyRequests = 0;
      page.on('request', request => {
        if (request.url() === endpoint && request.headers()['content-type'] !== 'application/octet-stream') legacyRequests++;
      });
      page.on('response', response => {
        if (response.url() !== endpoint) return;
        const request = response.request();
        const bytes = request.postDataBuffer();
        if (request.headers()['content-type'] !== 'application/octet-stream' || bytes?.[0] !== 2) return;
        if (bytes.length !== 34) malformed++;
        else if (response.status() === 204) slots.add(bytes[1]);
      });
      const response = await page.goto(origin + '/', { waitUntil: 'domcontentloaded', timeout: 5000 });
      assert.equal(response.status(), 200);
      const marker = page.locator('meta[name="tor-flow-page"]');
      const id = pageIdentity(await marker.getAttribute('content', { timeout: 3000 }));
      assert.equal(await marker.getAttribute('data-mode'), 'compact');
      assert.equal(await marker.getAttribute('data-heartbeat'), '1');
      assert.equal(await page.locator('[data-flow-proof]').count(), 0);
      assert.equal(await page.evaluate(() => document.visibilityState), 'visible');
      assert.equal(mask(id), '0');
      return { page, id, slots, malformed: () => malformed, legacyRequests: () => legacyRequests };
    }));
    assert.equal(new Set(pages.map(p => p.id)).size, 4);
    await until(() => pages.every(p => p.slots.has(1) && p.slots.has(2)),
      'two actual foreground heartbeat slots were not acknowledged on every page', 80000);
    assert.equal(load.proc.exitCode, null, 'background workload finished before heartbeat proof');
    for (const p of pages) {
      assert.deepEqual([...p.slots].sort((a, b) => a - b), [1, 2]);
      assert.equal(p.malformed(), 0);
      assert.equal(p.legacyRequests(), 0);
      assert.equal(mask(p.id), '3', 'each page must have exactly two durable bits');
      assert.equal(await p.page.evaluate(() => document.visibilityState), 'visible');
    }
    await Promise.all(browsers.map(b => b.close()));
    browsers.length = 0;
    assert.deepEqual(await load.done, { code: 0, signal: null });
    console.log('FLOW_SCALE_HEARTBEAT_LOAD_OK pages=4 slots=8 durable_slots=8 api_requests=17820');
  } finally {
    await Promise.allSettled(browsers.map(b => b.close()));
    await stop(load, 'SIGTERM');
  }
}
function startReads() {
  const paths = ['/api/v1/books', '/api/v1/search/books?q=Load&limit=20', '/api/v1/books/1/toc?limit=20'];
  const stats = { sent: 0, ok: 0, unavailable: 0, other: 0, saturated: 0, peak: 0 };
  const inflight = new Set();
  const timer = setInterval(() => {
    if (inflight.size >= 100) { stats.saturated++; return; }
    const path = paths[stats.sent++ % paths.length];
    const request = (async () => {
      try {
        const reply = await fetch(origin + path, { signal: AbortSignal.timeout(2500) });
        await reply.arrayBuffer();
        if (reply.status === 200) stats.ok++;
        else if (reply.status === 503) stats.unavailable++;
        else stats.other++;
      } catch (_) { stats.unavailable++; }
    })();
    inflight.add(request);
    stats.peak = Math.max(stats.peak, inflight.size);
    request.finally(() => inflight.delete(request));
  }, 20);
  return { stats, stop: async () => { clearInterval(timer); await Promise.allSettled([...inflight]); } };
}
function aggregate() {
  return Number(sql('SELECT COALESCE(sum(rendered),0) FROM flow_engine_hourly'));
}
function state(id, frameHash) {
  assert.match(id, /^[a-f0-9]{64}$/);
  assert.match(frameHash, /^[a-f0-9]{64}$/);
  return sql("SELECT p.opportunities_applied,p.pending_count,get_byte(p.rendered,0)," +
    "(SELECT count(*) FROM flow_engine_receipts r WHERE r.page=p.digest)," +
    "(SELECT count(*) FROM flow_engine_receipts r WHERE r.page=p.digest AND r.applied AND r.request_digest=decode('" +
    frameHash + "','hex')) FROM flow_engine_pages p WHERE p.digest=decode('" + id + "','hex')");
}
async function post(frame) {
  const response = await fetch(endpoint, { method: 'POST', signal: AbortSignal.timeout(3000),
    headers: { 'Content-Type': 'application/octet-stream', 'X-Tor-Observation': '1', Origin: origin }, body: frame });
  return response.status;
}
async function holdProjection() {
  // SHARE conflicts with aggregate writes but not reads or durable admission
  // into the page/receipt journal. Hold explicitly until the old process dies.
  const proc = spawn('psql', ['-XqAt', '-v', 'ON_ERROR_STOP=1', database],
    { stdio: ['pipe', 'pipe', 'pipe'] });
  const done = new Promise((resolve, reject) => {
    proc.once('error', reject);
    proc.once('exit', (code, signal) => resolve({ code, signal }));
  });
  done.catch(() => {});
  let locked = false;
  proc.stdout.on('data', chunk => { if (chunk.toString().includes('LOCKED')) locked = true; });
  proc.stderr.resume();
  proc.stdin.write("BEGIN;\nLOCK TABLE flow_engine_hourly IN SHARE MODE;\nSELECT 'LOCKED';\n");
  try {
    await until(() => locked, 'projection lock was not acquired', 5000);
    return async () => {
      proc.stdin.end('ROLLBACK;\n\\q\n');
      assert.deepEqual(await done, { code: 0, signal: null });
    };
  } catch (error) {
    proc.kill('SIGTERM');
    await done;
    throw error;
  }
}
async function main() {
  assert.equal(sql('SELECT current_database(),current_user'), 'tor_scale_probe|tor_app');
  let server = await start('heartbeat-server.log');
  let reads, release;
  try {
    const legacy = await fetch(endpoint, {method: 'POST', signal: AbortSignal.timeout(3000),
      headers: {'Content-Type': 'application/json', 'X-Tor-Observation': '1', Origin: origin},
      body: JSON.stringify({proof: 'A'.repeat(43), kind: 'rendered'})});
    assert.equal(legacy.status, 415, 'standalone mode must refuse old callbacks');
    console.log('FLOW_STANDARD_LEGACY_CALLBACK_REFUSED');
    await heartbeatProof();
    const response = await fetch(origin + '/', { signal: AbortSignal.timeout(5000) });
    assert.equal(response.status, 200);
    const marker = (await response.text()).match(/<meta name="tor-flow-page"[^>]+>/)?.[0] ?? '';
    const token = marker.match(/content="([A-Za-z0-9_-]{43})"/)?.[1];
    const count = Number(marker.match(/data-cards="([0-9]+)"/)?.[1]);
    const id = pageIdentity(token);
    assert.ok(Number.isInteger(count) && count >= 1 && count <= 128);
    const frame = Buffer.alloc(36 + 3 * Math.ceil(count / 8));
    frame.set([1, count, 1, 0]);
    Buffer.from(token, 'base64url').copy(frame, 4);
    frame[36] = 1;
    const frameHash = hash(frame);
    await until(() => state(id, frameHash) === 't|0|0|0|0' &&
      sql('SELECT NOT EXISTS(SELECT 1 FROM flow_engine_pages WHERE NOT opportunities_applied OR pending_count>0)') === 't',
      'journal did not settle before crash probe', 15000);
    const baseline = aggregate();
    reads = startReads();
    await until(() => reads.stats.ok >= 25, 'no successful background reads before crash');
    release = await holdProjection();
    let accepted = false;
    await until(async () => {
      const status = await post(frame);
      assert.ok([204, 503].includes(status), 'unexpected admission status: ' + status);
      accepted = status === 204;
      return accepted;
    }, 'could not commit receipt with projection blocked', 8000);
    assert.equal(state(id, frameHash), 't|1|0|1|0', 'receipt must be durable but unprojected');
    const before = { ...reads.stats };
    const killed = Date.now();
    assert.deepEqual(await stop(server, 'SIGKILL'), { code: null, signal: 'SIGKILL' });
    server = null;
    await wait(1000);
    assert.ok(reads.stats.unavailable > before.unavailable, 'load must observe actual process loss');
    await release();
    release = null;
    server = await start('recovery-server.log');
    const readyMs = Date.now() - killed;
    const afterReadyOk = reads.stats.ok;
    await until(() => state(id, frameHash) === 't|0|1|1|1', 'durable receipt not projected after restart', 15000);
    assert.equal(aggregate(), baseline + 1);
    assert.equal(await post(frame), 204);
    assert.equal(await post(frame), 204);
    assert.equal(state(id, frameHash), 't|0|1|1|1', 'exact replay created another receipt or projection');
    assert.equal(aggregate(), baseline + 1, 'replay changed aggregate');
    await until(() => reads.stats.ok >= afterReadyOk + 25, 'background reads did not recover');
    await reads.stop();
    const totals = { ...reads.stats };
    reads = null;
    assert.equal(totals.other, 0, 'unexpected background HTTP status');
    assert.equal(sql("SELECT NOT EXISTS(SELECT 1 FROM flow_engine_capacity c WHERE " +
      "c.live_cards<>(SELECT COALESCE(sum(p.cards),0) FROM flow_engine_pages p WHERE p.shard=c.shard) OR " +
      "c.pending_receipts<>(SELECT COALESCE(sum(p.pending_count),0) FROM flow_engine_pages p WHERE p.shard=c.shard) OR " +
      "c.pending_receipts<>(SELECT count(*) FROM flow_engine_receipts r JOIN flow_engine_pages p ON p.digest=r.page WHERE p.shard=c.shard AND NOT r.applied))"), 't');
    console.log('FLOW_SCALE_CRASH_RECOVERY_OK ' + JSON.stringify({
      readyMs, receiptBeforeCrash: 1, receiptAfterRestart: 1, projectedDelta: 1,
      exactReplays: 2, capacityReconciled: true, background: totals,
    }));
  } finally {
    if (release) await release();
    if (reads) await reads.stop();
    await stop(server, 'SIGTERM');
  }
}
main().catch(error => {
  // Avoid logging SQL URLs, keys, cookies or proof bytes in diagnostics.
  console.error(error.name + ': ' + (error.message || '').replace(/postgresql:\/\/\S+/g, '[database]'));
  process.exitCode = 1;
});
