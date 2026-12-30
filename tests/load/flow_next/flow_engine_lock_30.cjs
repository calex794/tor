'use strict';
// A lock on a single disposable journal page gives a bounded refusal with no
// change to SQL budgets. Dropping the lock must allow the exact frame to recover.
const assert = require('node:assert/strict');
const { execFileSync, spawn } = require('node:child_process');
const { createHash } = require('node:crypto');
const origin = process.env.TOR_SCALE_ORIGIN;
const database = process.env.TOR_TEST_PROOF_DB;
assert.equal(process.env.GITHUB_ACTIONS, 'true');
assert.equal(process.env.TOR_SCALE_FIXTURE_ACK, 'synthetic-only');
assert.equal(origin, 'http://127.0.0.1:3089');
assert.match(database, /^postgresql:\/\/tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432\/tor_scale_probe$/);
const args = ['-XqAt', '-v', 'ON_ERROR_STOP=1', database, '-c'];
const sql = query => execFileSync('psql', [...args, query], { encoding: 'utf8', timeout: 3000 }).trim();
const hash = data => createHash('sha256').update(data).digest('hex');
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
(async () => {
  assert.equal(sql('SELECT current_database(),current_user'), 'tor_scale_probe|tor_app');
  const response = await fetch(origin + '/', { signal: AbortSignal.timeout(4000) });
  assert.equal(response.status, 200);
  const marker = (await response.text()).match(/<meta name="tor-flow-page"[^>]+>/)?.[0] ?? '';
  const token = marker.match(/content="([A-Za-z0-9_-]{43})"/)?.[1];
  const count = Number(marker.match(/data-cards="([0-9]+)"/)?.[1]);
  assert.ok(token && Number.isInteger(count) && count >= 1 && count <= 128);
  const tag = Buffer.from(token, 'base64url');
  const id = hash(tag);
  const frame = Buffer.alloc(36 + 3 * Math.ceil(count / 8));
  frame.set([1, count, 1, 0]);
  tag.copy(frame, 4);
  frame[36] = 1; // One rendered slot; no view or click.
  const stored = () => sql("SELECT count(*) || '|' || COALESCE(min(encode(request_digest,'hex')),'') FROM flow_engine_receipts WHERE page=decode('" + id + "','hex')");
  const post = () => fetch(origin + '/api/v1/flow/observations', {
    method: 'POST', headers: { 'Content-Type': 'application/octet-stream', 'X-Tor-Observation': '1', Origin: origin },
    body: frame, signal: AbortSignal.timeout(2000),
  });
  const held = spawn('psql', [...args, "BEGIN; SELECT digest FROM flow_engine_pages WHERE digest=decode('" +
    id + "','hex') FOR UPDATE; SELECT pg_sleep(4); ROLLBACK;"], {
    env: { ...process.env, PGAPPNAME: 'tor_scale_receipt_lock' }, stdio: 'ignore',
  });
  const released = new Promise((resolve, reject) => {
    held.once('error', reject);
    held.once('exit', (code, signal) => resolve({ code, signal }));
  });
  try {
    let ready = false;
    for (let i = 0; i < 30 && !ready; i++) {
      ready = sql("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE application_name='tor_scale_receipt_lock' AND wait_event='PgSleep')") === 't';
      if (!ready) await wait(50);
    }
    assert.ok(ready, 'row-lock control reached its timed hold');
    assert.equal((await post()).status, 503);
    assert.equal(stored(), '0|');
    assert.deepEqual(await released, { code: 0, signal: null });
    assert.equal((await post()).status, 204);
    assert.equal((await post()).status, 204);
    assert.equal(stored(), '1|' + hash(frame));
    console.log('FLOW_SCALE_JOURNAL_LOCK_OK refused=503 exact_retry=204 replay=204 receipts=1');
  } finally { held.kill(); }
})().catch(err => { console.error(err.name + ': ' + err.message); process.exitCode = 1; });
