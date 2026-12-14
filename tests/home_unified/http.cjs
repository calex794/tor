'use strict';
// Open-loop, localhost only. A 200 without its configured shelf is a failure.
const http = require('node:http');
const {performance} = require('node:perf_hooks');
const {readFileSync} = require('node:fs');
const {execFile,execFileSync} = require('node:child_process');
const {setTimeout: sleep} = require('node:timers/promises');
const {parseDiagnostics,newCohort,cohortSummary,selfTest,percentile,statementDelta}=require('./diagnostics.cjs');
const {probeHydration}=require('./hydrate_probe.cjs');
const agent = new http.Agent({keepAlive:true, maxSockets:256});
const pg = sql => execFileSync('psql',['-XAtq','-h','127.0.0.1','-U','postgres','-d','tor_ci',
  '-v','ON_ERROR_STOP=1','-c',sql], {encoding:'utf8'}).trim();

function validate(html) {
  const ids = Array.from(html.matchAll(/data-(?:home-organic|editorial)-book="(\d+)"/g), m=>Number(m[1]));
  if (ids.some(id=>id<=0 || id>1000000 || id%97===0 || id%20<2)) return 'forbidden';
  if (new Set(ids).size!==ids.length) return 'duplicate';
  if (ids.length!==40 || !html.includes('data-home-editorial')) return 'incomplete';
  return 'complete';
}

function request(i) {
  return new Promise(resolve=>{
    const headers = i%2 ? {Cookie:'tor-dev-session='+String(1+((i-1)/2)%128).padStart(43,'0')} : {};
    const req = http.get({host:'127.0.0.1',port:3089,path:'/',headers,agent}, res=>{
      res.setEncoding('utf8');
      let body='';
      res.on('data', chunk=>{body+=chunk;});
      res.on('error',()=>resolve('error'));
      res.on('end',()=>resolve(res.statusCode===200?validate(body):'error'));
    });
    req.setTimeout(3000,()=>req.destroy());
    req.on('error',()=>resolve('error'));
  });
}

function database() {
  const metrics = pg("SELECT xact_commit,xact_rollback,blks_hit,blks_read,temp_bytes FROM pg_stat_database WHERE datname=current_database()").split('|').map(Number);
  const statements=pg("SELECT coalesce(sum(calls),0),coalesce(sum(total_exec_time),0),"+
    "coalesce(sum(calls) FILTER(WHERE query LIKE '%requested%' AND query LIKE '%score_genres%'),0),"+
    "coalesce(sum(calls) FILTER(WHERE query LIKE '%rotating_editorial%'),0),"+
    "coalesce(sum(calls) FILTER(WHERE query LIKE '%weighted_terms%'),0) "+
    "FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='tor_app') "+
    "AND dbid=(SELECT oid FROM pg_database WHERE datname=current_database())").split('|').map(Number);
  return metrics.concat(statements);
}

// Only fixed labels and numeric counters leave PostgreSQL. Query text is
// used solely inside CASE, never returned to the runner or stored in logs.
function statementStats() {
  const sql = "WITH classified AS (SELECT CASE "+
    "WHEN query LIKE '%requested%' AND query LIKE '%score_genres%' THEN 'home_hydrate' "+
    "WHEN query LIKE '%rotating_editorial%' THEN 'home_reference' "+
    "WHEN query LIKE '%weighted_terms%' THEN 'interests' "+
    "WHEN query LIKE '%home_rank_epoch%' AND query LIKE '%reader_chapter_completions%' THEN 'home_authority' "+
    "WHEN query LIKE '%SELECT EXISTS(SELECT 1 FROM editorial_campaigns c%' AND query LIKE '%c.slot%' AND query LIKE '%c.book_id<>%' THEN 'campaign_hint' "+
    "WHEN query LIKE '%account_roles r%' AND query LIKE '%FROM users u JOIN sessions s%' AND query LIKE '%s.token_hash%' THEN 'session_actor' "+
    "WHEN query LIKE '%UPDATE sessions s%' AND query LIKE '%expires_at%' THEN 'session_renewal' "+
    "WHEN query LIKE '%WITH RECURSIVE chosen%' AND query LIKE '%home_release_facts%' THEN 'recent_releases' "+
    "WHEN query LIKE '%FROM books b%' AND query LIKE '%ORDER BY b.id DESC LIMIT%' AND query LIKE '%b.target_language%' THEN 'latest_books' "+
    "WHEN query LIKE 'BEGIN%' OR query LIKE 'SET TRANSACTION%' OR query LIKE 'SET LOCAL%' OR query LIKE 'SELECT set_config(%' THEN 'transaction_setup' "+
    "WHEN query LIKE 'COMMIT%' OR query LIKE 'ROLLBACK%' THEN 'transaction_end' "+
    "ELSE 'other' END AS category,calls,total_exec_time,shared_blks_hit,shared_blks_read,temp_blks_read,temp_blks_written "+
    "FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='tor_app') "+
    "AND dbid=(SELECT oid FROM pg_database WHERE datname=current_database())), "+
    "totals AS (SELECT category,sum(calls) AS calls,sum(total_exec_time) AS exec_ms,"+
    "sum(shared_blks_hit) AS hits,sum(shared_blks_read) AS reads,sum(temp_blks_read) AS temp_read,"+
    "sum(temp_blks_written) AS temp_written FROM classified GROUP BY category) "+
    "SELECT coalesce(jsonb_object_agg(category,to_jsonb(totals)-'category'),'{}'::jsonb) FROM totals";
  return JSON.parse(pg(sql));
}

const ticks = Number(execFileSync('getconf',['CLK_TCK'],{encoding:'utf8'}));
function processStats(pid) {
  const stat=readFileSync('/proc/'+pid+'/stat','utf8').split(' ');
  const status=readFileSync('/proc/'+pid+'/status','utf8');
  return {cpu:(Number(stat[13])+Number(stat[14]))/ticks,
    rss:Number(status.match(/VmRSS:\s*(\d+)/)[1])/1024, hwm:Number(status.match(/VmHWM:\s*(\d+)/)[1])/1024};
}

async function changeTags(rate){
  await sleep(5000);
  const started=performance.now();
  // Go through the application role and real transition-table triggers.
  const sql="UPDATE books SET tags=ARRAY['changed"+rate+"','common'] WHERE id BETWEEN 4001 AND 4128";
  const {stdout}=await require('node:util').promisify(execFile)('psql',
    ['-X','-h','127.0.0.1','-U','tor_app','-d','tor_ci','-v','ON_ERROR_STOP=1','-c',sql],
    {env:{...process.env,PGPASSWORD:'tor-load-ci-app'}});
  if(!stdout.includes('UPDATE 128')) throw Error('missing concurrent edit');
  return Math.round(performance.now()-started);
}

async function stage(pid,rate) {
  const seconds=10, total=rate*seconds;
  const before=database(), statementsBefore=statementStats(), start=processStats(pid);
  const counts={complete:0,incomplete:0,duplicate:0,forbidden:0,error:0,dropped:0};
  const samples=[], completeSamples=[], pending=new Set();
  const cohorts={guest:newCohort(),member_cookie:newCohort()};
  let peak=start.rss;
  const sampler=setInterval(()=>{peak=Math.max(peak,processStats(pid).rss);},200);
  const begin=Date.now(), t0=performance.now();
  const edit=changeTags(rate).catch(()=>null);
  for (let i=0;i<total;i++) {
    const due=t0+1000*i/rate;
    const wait=due-performance.now();
    if (wait>0) await sleep(wait);
    const cohort=i%2 ? cohorts.member_cookie : cohorts.guest;
    const late=performance.now()-due>50;
    if (late || pending.size>=256) {
      counts.dropped++;
      cohort.dropped++;
      cohort[late?'dropped_scheduler':'dropped_capacity']++;
      continue;
    }
    const task=request(i).then(result=>{
      counts[result]++;
      cohort[result]++;
      const elapsed=performance.now()-due;
      samples.push(elapsed);
      cohort.samples.push(elapsed);
      if(result==='complete'){
        completeSamples.push(elapsed);
        cohort.complete_samples.push(elapsed);
      }
      pending.delete(task);
    });
    pending.add(task);
  }
  await Promise.all(pending);
  clearInterval(sampler);
  const wall=(performance.now()-t0)/1000;
  const end=processStats(pid), finished=Date.now();
  const edit_ms=await edit;
  await sleep(1200);
  const delta=database().map((v,i)=>Math.round(v-before[i]));
  const pg_statement_groups=statementDelta(statementsBefore,statementStats());
  const keys=['commits','rollbacks','hits','reads','temp_bytes','sql_calls','sql_exec_ms','indexed_hydrates','reference_queries','weighted_reads'];
  const pg_stats=Object.fromEntries(keys.map((k,i)=>[k,delta[i]]));
  const diagnostics=parseDiagnostics(readFileSync(process.env.RUNNER_TEMP+'/tor-home-server.log','utf8'),begin,finished);
  const by_cohort=Object.fromEntries(Object.entries(cohorts).map(([key,c])=>[key,cohortSummary(c,wall)]));
  const offered=Object.values(by_cohort).reduce((sum,c)=>sum+c.offered,0);
  if(offered!==total) throw Error('cohort accounting mismatch');
  const outcome={rate,seconds,total,edit_ms,...diagnostics,...counts,by_cohort,complete_per_second:+(counts.complete/wall).toFixed(1),
    p50_ms:percentile(samples,.50),p95_ms:percentile(samples,.95),p99_ms:percentile(samples,.99),
    complete_p95_ms:percentile(completeSamples,.95),web_cpu_pct:Math.round(100*(end.cpu-start.cpu)/wall),web_peak_mib:Math.ceil(peak),
    web_lifetime_peak_mib:Math.ceil(end.hwm),pg_stats,pg_statement_groups};
  outcome.within_target=counts.complete===total && outcome.p95_ms<500 && pg_stats.indexed_hydrates>=total;
  console.log('HOME_HTTP '+JSON.stringify(outcome));
  return outcome;
}

async function main(){
  selfTest();
  const pid=Number(process.argv[2]);
  if(!Number.isInteger(pid)||pid<=1||process.env.GITHUB_ACTIONS!=='true') throw Error('isolated CI only');
  if(pg('SELECT count(*) FROM books')!=='1000000') throw Error('invalid catalogue');
  // Controlled SQL comparison precedes the HTTP measurement window.
  probeHydration();
  const before=database();
  let warm=false;
  for(let i=0;i<50;i++){
    const result=await request(i);
    if(result==='forbidden'||result==='duplicate') throw Error(result);
    if(result==='complete' && i%2 && database()[7]>before[7]){warm=true;break;}
    await sleep(500);
  }
  console.log('HOME_WARM '+JSON.stringify({warm,...processStats(pid)}));
  let invalid=!warm;
  for(const rate of [100,250,500,1000]){
    const r=await stage(pid,rate);
    invalid ||= !!(r.edit_ms===null || r.duplicate || r.forbidden || !r.pg_stats.indexed_hydrates || !r.pg_stats.weighted_reads || !r.complete);
    // Missing measurement must not silently become zero wait. Every sampled
    // phase report has one SQLx report when the observer is installed.
    invalid ||= !!(!r.pg_statement_groups.valid || !r.checkout.samples || !r.phase_samples.reports ||
      r.checkout.reports!==r.phase_samples.reports || r.phase_samples.overflow ||
      r.phase_samples.empty===r.phase_samples.reports);
  }
  // Saturation is evidence, never turn an invalid exercise into a measurement.
  if(invalid) throw Error('invalid sample: verify hydration, sessions, ACL, duplicates and shelf');
}
module.exports={validate};
if(require.main===module) main().catch(e=>{console.error(e);process.exitCode=1;}).finally(()=>agent.destroy());
