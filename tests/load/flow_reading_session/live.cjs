'use strict';
// Dedicated runner only. Never accept a deployed base URL, credentials,
// arbitrary DB name or imported content. Output contains totals only.
const assert = require('node:assert/strict');
const {spawn, execFileSync} = require('node:child_process');
const {randomBytes, createHash} = require('node:crypto');
const {setTimeout: wait} = require('node:timers/promises');
const {once} = require('node:events');
const fs = require('node:fs');
const mode = process.argv[2];
assert.ok(['browser','load'].includes(mode));
assert.equal(process.env.GITHUB_ACTIONS, 'true');
const db = process.env.TEST_DATABASE_URL;
assert.match(db, /^postgresql:\/\/tor_app:[^@]+@127\.0\.0\.1:5432\/tor_ci$/);
const base = 'http://127.0.0.1:3177';
const endpoint = base + '/api/v1/flow/observations';
const root = 'ci:session:' + randomBytes(8).toString('hex');
const digest = value => createHash('sha256').update(value).digest('hex');
const random = () => randomBytes(32).toString('base64url');

function sql(query, role=db) {
  return execFileSync('psql', ['-XAtq', '-v', 'ON_ERROR_STOP=1', '--dbname', role], {
    input:query, encoding:'utf8', maxBuffer:16*1024*1024,
    env:{...process.env, PGOPTIONS:'-c statement_timeout=120000 -c lock_timeout=5000'},
    stdio:['pipe','pipe','pipe']
  }).trim();
}
function seedBooks(count) {
  const started = Date.now();
  for (let first = 1; first <= count; first += 10000) {
    const last = Math.min(first + 9999, count);
    sql(`INSERT INTO books(source_identity,target_language,title,visibility,access_level)
      SELECT '${root}:'||n,'ru','Reading acceptance '||n,'public','basic'
      FROM generate_series(${first},${last}) n`);
    if (last%100000 === 0) console.log('FLOW_V3_CATALOGUE',last);
  }
  assert.equal(Number(sql(`SELECT count(*) FROM books WHERE source_identity LIKE '${root}:%'`)),count);
  console.log('FLOW_V3_SEED_OK books='+count+' elapsed_ms='+(Date.now()-started));
}
function seedEditions(total, count) {
  // Select actual publications spread across the physical catalogue.
  const numbers = Array.from({length:count}, (_,i)=>1+Math.floor(i*(total-1)/(count-1)));
  const keys = numbers.map(n=>`'${root}:${n}'`).join(',');
  const ids = sql(`WITH chapters_created AS (
    INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
    SELECT id,1,'Reading session','public','free',0 FROM books
    WHERE source_identity IN (${keys}) RETURNING id
  ), editions AS (
    INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
    SELECT id,1,repeat(E'Full chapter with visible paragraphs and continuous reading.\\n\\n',${mode==='browser'?120:8})
    FROM chapters_created RETURNING id,chapter_id
  ) INSERT INTO chapter_publications(chapter_id,version_id)
    SELECT chapter_id,id FROM editions RETURNING chapter_id,version_id`);
  const result = ids.split('\n').map(line=>line.split('|').map(Number));
  assert.equal(result.length,count);
  return result;
}
function seedReaders(count) {
  const readers = Array.from({length:count},(_,i)=>({
    email:'reader-'+root.slice(-16)+'-'+i+'@tor-ci.example', token:random(), csrf:random()
  }));
  const rows = readers.map(r=>`('${r.email}','${digest(r.token)}')`).join(',');
  sql(`WITH seed(email,hash) AS (VALUES ${rows}), registered AS (
      INSERT INTO users(email_normalized,display_name,password_hash)
      SELECT email,'Session fixture','$argon2id$test' FROM seed RETURNING id,email_normalized
    ) INSERT INTO sessions(user_id,token_hash,expires_at)
      SELECT id,decode(hash,'hex'),now()+interval '2 hours'
      FROM registered JOIN seed ON email=email_normalized`);
  return readers;
}
function stored(tags) {
  const hashes = tags.map(tag=>`decode('${digest(tag)}','hex')`).join(',');
  return sql(`SELECT g.sid,g.edition,coalesce(e.segments,0)
    FROM flow_reading_grants g LEFT JOIN flow_reading_editions e USING(sid,edition)
    WHERE g.digest IN (${hashes}) ORDER BY g.edition`).split('\n').map(row=>row.split('|'));
}
function times(sid) {
  assert.match(sid,/^[0-9]+$/);
  return sql(`SELECT window_slot,foreground,engaged FROM flow_reading_time
    WHERE sid=${sid} ORDER BY window_slot`).split('\n').filter(Boolean).map(row=>row.split('|').map(Number));
}
const context = {assert,base,endpoint,wait,sql,digest,stored,times,seedReaders};
async function run() {
  const total = mode==='browser' ? 2 : 1000000;
  seedBooks(total);
  const editions = seedEditions(total,mode==='browser'?2:256);
  const readers = mode==='load' ? seedReaders(1024) : null;
  // Bulk generation can finish before the first automatic statistics
  // pass. Use the same planner statistics as a populated catalogue.
  const owner = process.env.MIGRATOR_URL;
  assert.match(owner, /^postgresql:\/\/tor_migrator:[^@]+@127\.0\.0\.1:5432\/tor_ci$/);
  sql('ANALYZE books; ANALYZE chapters; ANALYZE chapter_versions; ANALYZE chapter_publications;',owner);
  if (readers) sql('ANALYZE users; ANALYZE sessions; ANALYZE account_roles;',owner);
  // Catalogue generation is setup, not measured traffic. Complete its
  // outstanding checkpoint before timing real reader requests. Do not warm
  // any reader routes or disable normal checkpointing during the soak.
  if (mode === 'load') {
    assert.equal(process.env.PGUSER, 'postgres');
    assert.equal(process.env.PGHOST, '127.0.0.1');
    const before = Date.now();
    sql('CHECKPOINT;', 'postgres');
    console.log('FLOW_V3_SETUP_CHECKPOINT_OK elapsed_ms='+(Date.now()-before));
    // Exclude seed/migration SQL and keep only real runtime statements.
    sql('SELECT public.pg_stat_statements_reset();','tor_ci');
  }
  // Acceptance targets the adopted compact read/write authority, not the
  // historical dual-recording experiment. Preserve the existing key format.
  const legacyRows = () => sql("SELECT (SELECT count(*) FROM flow_observation_proofs),(SELECT count(*) FROM flow_observation_hourly)");
  const legacyBefore = legacyRows();
  console.log('FLOW_V3_MODE compact');
  const server = spawn('./target/debug/tor-web',[],{
    stdio:['ignore','ignore','pipe'],
    env:{...process.env,DATABASE_URL:db,TOR_AUTH_ENABLED:'1',TOR_PUBLIC_ORIGIN:base,
      TOR_LISTEN_ADDR:'127.0.0.1:3177',TOR_FLOW_MODE:'compact',
      TOR_FLOW_COMPACT_ACTIVE_KEY:'7:'+random(),TOR_FLOW_COMPACT_SHADOW_ENABLED:'0'}
  });
  // Drain server output without ever printing headers, tokens or raw text.
  server.stderr.resume();
  const exit = once(server,'exit');
  try {
    let ready = false;
    for (let i=0; i<90 && server.exitCode===null; i++) {
      try { if ((await fetch(base+'/readyz')).ok) {ready=true;break;} } catch (_) {}
      await wait(500);
    }
    assert.ok(ready,'TOR failed to become ready');
    const memory = () => Number(fs.readFileSync('/proc/'+server.pid+'/status','utf8')
      .match(/^VmHWM:\s+(\d+)/m)?.[1]);
    const fixture = {...context,editions,readers,memory,pid:server.pid};
    if (mode === 'browser') await require('./live_browser.cjs')(fixture);
    else await require('./live_load.cjs')(fixture);
    assert.equal(legacyRows(),legacyBefore,'compact session acceptance wrote legacy observations');
    console.log('FLOW_V3_STANDARD_SOURCE_OK legacy_rows_unchanged=true');
  } finally {
    if (mode === 'load') {
      // Capture evidence even when open/issue/soak assertions abort early.
      // Never replace an actual load failure with a profiling exception.
      try { require('./live_profile.cjs').report(sql); }
      catch (_) { console.error('FLOW_V3_SQL_PROFILE_UNAVAILABLE'); }
    }
    if (server.exitCode===null) server.kill('SIGTERM');
    const timeout = setTimeout(()=>server.kill('SIGKILL'),15000);
    await exit;
    clearTimeout(timeout);
  }
}
run().catch(error=>{
  // A psql exception may carry the full command and DSN.
  if (error.stderr) console.error('PG fixture failed',String(error.stderr).split('\n')[0].slice(0,200));
  else console.error(error.stack || error.message);
  process.exitCode=1;
});
