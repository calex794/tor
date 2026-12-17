'use strict';
// Keep an actual accepted receipt pending on the disposable stand, then drain on SIGTERM.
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
  const pid = Number(process.env.TOR_TEST_TOR_PID);
  assert.ok(Number.isInteger(pid) && pid > 1);
  const page = "decode('" + id + "','hex')";
  const empty = () => sql("SELECT opportunities_applied AND pending_count=0 FROM flow_engine_pages WHERE digest=" + page);
  for (let i=0; i<35 && empty()!=='t'; i++) await wait(100);
  assert.equal(empty(), 't');
  const pendingTotal = () => sql("SELECT count(*) FROM flow_engine_receipts WHERE NOT applied");
  for (let i=0; i<35 && pendingTotal()!=='0'; i++) await wait(100);
  assert.equal(pendingTotal(), '0', 'unrelated journal work must settle first');
  const rendered = () => Number(sql("SELECT COALESCE(sum(rendered),0) FROM flow_engine_hourly"));
  const before = rendered();
  const hold = spawn('psql', args.slice(0,-1), {stdio:['pipe','pipe','ignore']});
  let output = '';
  hold.stdout.on('data', chunk => { output += chunk; });
  try {
    hold.stdin.write("BEGIN; LOCK TABLE flow_engine_hourly IN SHARE MODE; SELECT 'FLOW_HOLD_READY';\n");
    for (let i=0; i<35 && !output.includes('FLOW_HOLD_READY'); i++) await wait(50);
    assert.ok(output.includes('FLOW_HOLD_READY'), 'projector-only lock must be active');
    const accepted = await fetch(origin + '/api/v1/flow/observations', {
      method:'POST', headers:{'Content-Type':'application/octet-stream','X-Tor-Observation':'1',Origin:origin},
      body:frame, signal:AbortSignal.timeout(2000),
    });
    assert.equal(accepted.status, 204);
    const folded = () => sql("SELECT r.applied,p.pending_count,encode(r.request_digest,'hex') FROM flow_engine_receipts r JOIN flow_engine_pages p ON p.digest=r.page WHERE r.page=" + page);
    const frameDigest = hash(frame);
    assert.equal(folded(), 'f|1|' + frameDigest);
    assert.equal(rendered(), before);
    process.kill(pid, 'SIGTERM');
    let closed = false;
    for (let i=0; i<25 && !closed; i++) {
      try { await fetch(origin + '/readyz', {signal:AbortSignal.timeout(100)}); }
      catch (err) { closed = err.cause?.code === 'ECONNREFUSED'; }
      if (!closed) await wait(50);
    }
    assert.ok(closed, 'the HTTP listener must close before projection is released');
    assert.equal(folded(), 'f|1|' + frameDigest);
    hold.stdin.end('ROLLBACK;\n');
    for (let i=0; i<45 && folded()!=='t|0|'+frameDigest; i++) await wait(100);
    assert.equal(folded(), 't|0|' + frameDigest);
    assert.equal(pendingTotal(), '0');
    assert.equal(rendered(), before + 1);
    console.log('FLOW_SCALE_RELEASE_PENDING_DRAIN_OK accepted=204 pending_before=1 pending_after=0 rendered_delta=1');
  } finally { hold.kill(); }
})().catch(err=>{ console.error(err.name + ': ' + err.message); process.exitCode=1; });
