'use strict';
// HOME-FEED #1703, bounded diagnostic only. This branch runs on the existing
// current browser lane, never against a deployed site or a restored DB.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFileSync, spawnSync } = require('node:child_process');
const { performance } = require('node:perf_hooks');

const sampleCount = 20;
const warmCount = 3;
const maxRunMs = 240000;
function emit(event, row) {
  console.log('HOME_FEED_COST_' + event + ' ' + JSON.stringify(row));
}

function seed(sql, tag, actors) {
  const values = [actors.rare, actors.recent, actors.zero];
  assert.ok(values.every(x => Number.isSafeInteger(x) && x > 0) && /^\d+$/.test(tag));
  const owner = actors.rare;
  const prefix = 'ci:home-feed-cost:' + tag + ':';
  return sql([
    'BEGIN; SET LOCAL statement_timeout = \'60s\';',
    'CREATE TEMP TABLE feed_cost_books (book_id bigint PRIMARY KEY, cohort integer) ON COMMIT DROP;',
    'WITH inserted AS (INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)',
    "SELECT '" + prefix + "'||g,'ru','Feed cost book '||g,'public','basic'," + owner,
    'FROM generate_series(1,61) g RETURNING id,source_identity)',
    "INSERT INTO feed_cost_books SELECT id, split_part(source_identity,':',4)::int FROM inserted;",
    'INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)',
    "SELECT f.book_id,n,'Fixture chapter '||n,'public','free',0 FROM feed_cost_books f",
    'CROSS JOIN LATERAL generate_series(1,CASE WHEN f.cohort<=30 THEN 1000 ELSE 1 END) n;',
    'INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)',
    "SELECT c.id,1,'Isolated measurement fixture' FROM chapters c JOIN feed_cost_books f ON f.book_id=c.book_id;",
    'INSERT INTO chapter_publications(chapter_id,version_id)',
    'SELECT c.id,v.id FROM chapters c JOIN feed_cost_books f ON f.book_id=c.book_id',
    'JOIN chapter_versions v ON v.chapter_id=c.id AND v.version_no=1;',
    'INSERT INTO chapter_first_release_events(chapter_id,version_id,creator_user_id,created_at)',
    'SELECT c.id,p.version_id,' + owner + ',CASE WHEN f.cohort<=30',
    "THEN transaction_timestamp()-(f.cohort*1000+c.chapter_no)*interval '1 microsecond'",
    "ELSE transaction_timestamp()-interval '7 days'-f.cohort*interval '1 minute' END",
    'FROM chapters c JOIN feed_cost_books f ON f.book_id=c.book_id JOIN chapter_publications p ON p.chapter_id=c.id;',
    'INSERT INTO reader_library_items(user_id,book_id)',
    'SELECT CASE WHEN cohort=1 THEN ' + actors.recent + ' ELSE ' + owner + ' END,book_id',
    'FROM feed_cost_books WHERE cohort=1 OR cohort>=31;',
    'INSERT INTO reader_book_positions(user_id,book_id,chapter_id,chapter_no,chapter_revision,version_id,block_index)',
    'SELECT CASE WHEN f.cohort=1 THEN ' + actors.recent + ' ELSE ' + owner + ' END, f.book_id,c.id,c.chapter_no,0,p.version_id,1',
    'FROM feed_cost_books f JOIN chapters c ON c.book_id=f.book_id AND c.chapter_no=1',
    'JOIN chapter_publications p ON p.chapter_id=c.id WHERE f.cohort=1 OR f.cohort>=31;',
    'INSERT INTO rec_preference_accounts(user_id) VALUES('+owner+') ON CONFLICT DO NOTHING;',
    'INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision) SELECT '+owner+',book_id,true,1 FROM feed_cost_books WHERE cohort=31;',
    "UPDATE books SET tags=ARRAY['home-feed-cost-excluded'] WHERE id=(SELECT book_id FROM feed_cost_books WHERE cohort=32);",
    "INSERT INTO rec_topic_preferences(user_id,revision,excluded_tags) VALUES("+owner+",1,ARRAY['home-feed-cost-excluded']);",
    'ANALYZE home_release_facts; ANALYZE books; ANALYZE chapters; ANALYZE reader_library_items; ANALYZE reader_book_positions;',
    "SELECT json_build_object('count',count(*),'boundary',min((extract(epoch FROM r.released_at)*1000000)::bigint) FILTER (WHERE f.cohort<=30), 'excluded',array_agg(f.book_id::text) FILTER (WHERE f.cohort IN (31,32)))",
    'FROM home_release_facts r JOIN feed_cost_books f ON f.book_id=r.book_id;',
    'COMMIT;'
  ].join('\n'));
}

async function timed(context, url) {
  const start = performance.now();
  let response;
  try {
    response = await context.request.get(url, {timeout: 3000, maxRedirects: 0});
    const body = await response.text();
    return {
      status: response.status(), ms: performance.now() - start,
      links: (body.match(/class="home-update-chapter"/g) || []).length,
      feed: body.includes('id="home-feed-title"'),
      signedIn: body.includes('aria-label="Фильтр обновлений"')
    };
  } catch {
    return {status: 'client_error', ms: performance.now() - start};
  } finally {
    if (response) await response.dispose();
  }
}

async function http(context, base, route, actor, depth, phase) {
  for (let n = 0; n < warmCount; n++) await timed(context, base + route);
  const rows = [];
  for (let n = 0; n < sampleCount; n++) rows.push(await timed(context, base + route));
  const statuses = {};
  for (const row of rows) statuses[row.status] = (statuses[row.status] || 0) + 1;
  const valid = rows.filter(r => r.status === 200 && (route === '/' || (r.feed && r.signedIn === (actor !== 'guest'))));
  const latencies = valid.map(r => r.ms).sort((a,b) => a-b);
  const p95 = latencies.length ? +latencies[Math.ceil(latencies.length * .95)-1].toFixed(2) : null;
  const linkCounts = [...new Set(valid.map(r => r.links))];
  emit('HTTP', {phase, actor, route: route.split('&')[0], depth, requests: rows.length, statuses,
    valid: valid.length, linkCounts, p95_ms_success_only: p95, pool_wait_ms: null});
  if (route !== '/') {
    const expected = actor === 'zero' && !route.startsWith('/?updates=all') ? 0 : 24;
    assert.ok(linkCounts.every(n => n === expected), 'unexpected successful response size');
    assert.equal(valid.length, statuses[200] || 0, 'successful response was not the authenticated feed');
  }
}

// Compile the SQL literal and its production macro fragments as-is. The exact
// runtime query is measured without copying predicates or exposing an endpoint.
function exactSql() {
  const repo = path.join(__dirname, '../crates/search/src/repositories');
  const macros = fs.readFileSync(path.join(repo,'showcases.rs'),'utf8');
  const source = fs.readFileSync(path.join(repo,'showcases/release_feed.rs'),'utf8');
  const defs = ['reader_id','reader_filter','authorized_release'].map(name => {
    const start = macros.indexOf('macro_rules! ' + name + ' {');
    const end = macros.indexOf('\n}',start);
    assert.ok(start >= 0 && end > start, 'cannot find canonical SQL macro '+name);
    return macros.slice(start,end+2);
  });
  const start = source.indexOf('const FEED_SQL: &str = concat!(');
  const end = source.indexOf('\n);',start);
  assert.ok(start >= 0 && end > start, 'cannot find exact feed SQL');
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(),'tor-home-feed-cost-'));
  try {
    const src = path.join(tmp,'probe.rs'), bin = path.join(tmp,'probe');
    fs.writeFileSync(src,[...defs,source.slice(start,end+3),'fn main() { print!("{}", FEED_SQL); }'].join('\n'));
    execFileSync('rustc',['--crate-name','home_feed_exact_sql',src,'-o',bin],{timeout:30000});
    return execFileSync(bin,{encoding:'utf8',timeout:3000});
  } finally {
    fs.rmSync(tmp,{recursive:true,force:true});
  }
}

function explain(db, sql, query, actor, id, phase, depth, variant, cursor) {
  const digest = id === null ? null : sql("SELECT encode(token_hash,'hex') FROM sessions WHERE user_id="+id+
    ' AND revoked_at IS NULL AND expires_at>now() ORDER BY expires_at DESC LIMIT 1;');
  if (digest !== null) assert.match(digest,/^[0-9a-f]{64}$/,'synthetic session missing');
  assert.ok(cursor === null || /^[0-9]+\.[0-9]+\.[0-9]+$/.test(cursor));
  const bounds = cursor ? cursor.split('.') : ['NULL','9223372036854775807','9223372036854775807'];
  const args = [digest === null ? 'NULL' : "decode('"+digest+"','hex')", ...bounds,
    ...(variant.fixed ? [] : ["'all'"])].join(',');
  const parameters = variant.fixed ? 'bytea,bigint,bigint,bigint' : 'bytea,bigint,bigint,bigint,text';
  const prepared = 'EXECUTE hf('+args+')';
  const lines = ["SET statement_timeout='2s';","SET plan_cache_mode='"+variant.mode+"';",
    'PREPARE hf('+parameters+') AS '+query+';',
    '\\o /dev/null', ...Array(6).fill(prepared+';'), '\\o',
    '\\echo HF_PLAN', 'EXPLAIN (ANALYZE, BUFFERS, SETTINGS, FORMAT JSON) '+prepared+';',
    '\\echo HF_MODE', "SELECT json_build_object('generic',generic_plans,'custom',custom_plans) FROM pg_prepared_statements WHERE name='hf';",
    '\\echo HF_ROWS',prepared+';'];
  const result = spawnSync('psql',['-X','-qAt','-F','\x1f','-v','ON_ERROR_STOP=1','--dbname',db],
    {input:lines.join('\n')+'\n',encoding:'utf8',timeout:18000});
  if (result.status !== 0) {
    // Don't print shell or PostgreSQL error text: the prepared parameters
    // include an isolated test session digest.
    emit('PLAN_LIMIT',{phase,actor,variant:variant.name,depth,reason:/statement timeout/.test(result.stderr || '')?'sql_timeout':'probe_failed'});
    return;
  }
  assert.ok(result.stdout.includes('HF_PLAN\n') && result.stdout.includes('HF_MODE\n'));
  const [raw,rest] = result.stdout.split('HF_PLAN\n')[1].split('HF_MODE\n');
  const [mode,rows] = rest.split('HF_ROWS\n');
  const identities = rows.trimEnd().split('\n').map(line=>line.split('\x1f'))
    .filter(cols=>cols[7]).map(cols=>[cols[11],cols[0],cols[7]].join('.'));
  assert.ok(identities.every(id=>/^[0-9]+\.[0-9]+\.[0-9]+$/.test(id)));
  assert.ok(identities.length <= 25);
  const report = JSON.parse(raw)[0], root = report.Plan, nodes = [];
  function walk(node) {
    nodes.push({
      node: node['Node Type'], table: node['Relation Name'], index: node['Index Name'],
      rows: node['Actual Rows'], loops: node['Actual Loops'], removed: node['Rows Removed by Filter'] || 0,
      join_removed: node['Rows Removed by Join Filter'] || 0,
      shared_hit: node['Shared Hit Blocks'], shared_read: node['Shared Read Blocks']
    });
    for (const child of node.Plans || []) walk(child);
  }
  walk(root);
  emit('VARIANT',{phase,actor,variant:variant.name,depth,plan_mode:JSON.parse(mode),execution_ms:report['Execution Time'],
    shared_hit:root['Shared Hit Blocks'],shared_read:root['Shared Read Blocks'],identities:identities.length,
    live_chapter_checks:nodes.filter(node=>node.table==='chapters').map(node=>node.loops),
    release_paths:nodes.filter(node=>node.table==='home_release_facts').map(node=>[node.node,node.index,node.rows,node.loops])});
  return identities;
}


function candidates(query) {
  const branching = query.indexOf("      AND ($5::text='all'");
  const order = query.indexOf('      ORDER BY f.released_at DESC',branching);
  assert.ok(branching>0 && order>branching);
  const fixed = query.slice(0,branching)+query.slice(order);
  assert.ok(!fixed.includes('$5'));
  // Candidate diagnostic only: route the identical visibility/cookie SQL
  // through an ordered fact stream and a per-fact live check. No pre-LIMIT.
  const source = fixed.indexOf('FROM public.home_release_facts f');
  const books = fixed.indexOf('JOIN books b ON ',source);
  const live = fixed.indexOf('JOIN LATERAL (',books);
  const bookChecks = fixed.slice(books+'JOIN books b ON '.length,live).trim();
  const liveEnd = fixed.indexOf('WHERE true ',live);
  const bounds = fixed.indexOf(' AND f.released_at<=now()',liveEnd);
  const tail = fixed.indexOf('      ORDER BY f.released_at DESC',bounds);
  assert.ok(source>0 && books>source && live>books && liveEnd>live && bounds>liveEnd && tail>bounds);
  const auth = fixed.slice(liveEnd+'WHERE true '.length,bounds);
  assert.ok(auth.includes('rec_book_preferences') && auth.includes('rec_topic_preferences'));
  const time = fixed.slice(bounds,tail);
  const orderBy = ' ORDER BY f.released_at DESC,f.book_id DESC,f.chapter_id DESC';
  const ordered = fixed.slice(0,source)
    + 'FROM (SELECT f.book_id,f.chapter_id,f.released_at FROM public.home_release_facts f WHERE true'
    + time + orderBy + ' OFFSET 0) f '
    + 'JOIN LATERAL (SELECT 1 FROM books b ' + fixed.slice(live,liveEnd)
    + ' WHERE ' + bookChecks + auth + ' OFFSET 0) eligible ON true '
    + fixed.slice(tail);
  return [
    {name:'original-auto',sql:query,mode:'auto',fixed:false},
    {name:'original-custom',sql:query,mode:'force_custom_plan',fixed:false},
    {name:'fixed-all',sql:fixed,mode:'auto',fixed:true},
    {name:'ordered-all',sql:ordered,mode:'auto',fixed:true}
  ];
}
module.exports = async function run({browser,base,db,sql,register}) {
  const target = new URL(db);
  assert.equal(process.env.GITHUB_ACTIONS,'true');
  assert.equal(target.hostname,'127.0.0.1');
  assert.equal(target.port,'5432');
  assert.equal(target.pathname,'/tor_ci');
  assert.equal(base,'http://127.0.0.1:3108');
  const tag = Date.now().toString(), contexts = {}, actors = {};
  const deadline = performance.now() + maxRunMs;
  try {
    for (const actor of ['recent','rare','zero']) {
      const ctx = contexts[actor] = await browser.newContext();
      const p = await ctx.newPage();
      actors[actor] = await register(p,'home-feed-cost-'+actor+'-'+tag+'@tor-ci.example');
      await p.close();
    }
    const {count,boundary,excluded} = JSON.parse(seed(sql,tag,actors));
    assert.equal(excluded.length,2);
    assert.equal(count,30031);
    assert.ok(Number.isSafeInteger(boundary));
    // Known seek position immediately before the recent tail. Lower IDs than
    // any published fact ensure no recent fact at the same timestamp leaks in.
    const seek = String(boundary)+'.1.1', variants = candidates(exactSql());
    contexts.guest = await browser.newContext();
    emit('FIXTURE',{recent_facts:30000,older_facts:31,actors:['recent','rare','zero'],
      sample_count:sampleCount, warm_count:warmCount, concurrency:1, pg:sql('SHOW server_version;'),
      pool_wait_distinguishable:false});
    for (const phase of ['visible-tail','held-tail']) {
      if (phase === 'held-tail') {
        sql("UPDATE books SET admin_hold=true WHERE source_identity LIKE 'ci:home-feed-cost:"+tag+":%'"+
          " AND split_part(source_identity,':',4)::int<=30; ANALYZE books;");
      }
      for (const actor of ['rare','guest',...(phase==='visible-tail'?['recent']:[])]) {
        assert.ok(performance.now() < deadline,'bounded HOME-FEED witness deadline exceeded');
        await http(contexts[actor],base,'/?updates=all',actor,'first',phase);
      }
      for (const actor of ['rare','guest']) {
        const id = actors[actor] ?? null;
        let next;
        const cases = phase === 'visible-tail' ? ['first','actual-next','after-tail'] : ['first'];
        for (const depth of cases) {
          assert.ok(performance.now() < deadline,'bounded HOME-FEED witness deadline exceeded');
          const cursor = {first:null,'actual-next':next,'after-tail':seek}[depth];
          if (cursor === undefined) continue;
          let expected;
          for (const variant of variants) {
            const rows = explain(db,sql,variant.sql,actor,id,phase,depth,variant,cursor);
            if (!rows) continue;
            if (actor==='rare') assert.ok(rows.every(row=>!excluded.includes(row.split('.')[1])),
              'All returned excluded synthetic book');
            if (variant.name === 'original-auto') expected = rows;
            else if (expected) assert.deepEqual(rows,expected,'All candidate changed ordered identities');
          }
          if (depth==='first' && expected?.length===25) next=expected[23];
          emit('PARITY',{phase,actor,depth,baseline_rows:expected?.length??null,next_available:!!next});
        }
      }
    }
    emit('DONE',{counts_checked:true,merge_gate:false});
  } finally {
    for (const context of Object.values(contexts)) await context.close();
    sql("UPDATE books SET admin_hold=true WHERE source_identity LIKE 'ci:home-feed-cost:"+tag+":%';");
  }
};
