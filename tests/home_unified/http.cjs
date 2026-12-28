'use strict';
// Open-loop, localhost only. A 200 without its configured shelf is a failure.
const http = require('node:http');
const {performance} = require('node:perf_hooks');
const {readFileSync} = require('node:fs');
const {execFile,execFileSync} = require('node:child_process');
const {setTimeout: sleep} = require('node:timers/promises');
const {parseDiagnostics,newCohort,cohortSummary,selfTest,percentile,statementDelta}=require('./diagnostics.cjs');
const {probeHydration}=require('./hydrate_probe.cjs');
const {probeSignalSummary}=require('./signal_probe.cjs');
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

// Proofs are inspected locally and only numeric counts leave the client.
function observationCounts(html) {
  const valid=/\bdata-flow-proof="[A-Za-z0-9_-]{43}"/;
  const proofCount=(html.match(/\bdata-flow-proof="[A-Za-z0-9_-]{43}"/g)||[]).length;
  const strip=Array.from(html.matchAll(/<article\b[^>]*\bdata-(?:home-organic|editorial)-book="\d+"[^>]*>/g),m=>m[0]);
  return {proofCount,stripCards:strip.length,stripMissing:strip.filter(tag=>!valid.test(tag)).length};
}
function failedResponse(){return {result:'error',proofCount:0,stripCards:0,stripMissing:0};}
function request(i) {
  return new Promise(resolve=>{
    const headers = i%2 ? {Cookie:'tor-dev-session='+String(1+((i-1)/2)%128).padStart(43,'0')} : {};
    const req = http.get({host:'127.0.0.1',port:3089,path:'/',headers,agent}, res=>{
      res.setEncoding('utf8');
      let body='';
      res.on('data', chunk=>{body+=chunk;});
      res.on('error',()=>resolve(failedResponse()));
      res.on('end',()=>resolve(res.statusCode===200?{result:validate(body),...observationCounts(body)}:failedResponse()));
    });
    req.setTimeout(3000,()=>req.destroy());
    req.on('error',()=>resolve(failedResponse()));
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
    "WHEN query LIKE '%catalogue_groups AS MATERIALIZED%' AND query LIKE '%live_observed AS MATERIALIZED%' THEN 'flow_signal_summary' "+
    "WHEN query LIKE '%eligible AS MATERIALIZED%' AND query LIKE '%per_book AS MATERIALIZED%' AND query LIKE '%flow_observation_hourly%' THEN 'flow_exposure_report' "+
    "WHEN query LIKE '%INSERT INTO flow_observation_proofs%' AND query LIKE '%flow_observation_hourly%' THEN 'flow_register' "+
    "WHEN query LIKE '%flow_observation_proofs%' AND query LIKE '%DELETE%' THEN 'flow_prune' "+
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

// Durable collector counters are observed only in this disposable fixture.
function flowState(){
  const state=JSON.parse(pg("SELECT jsonb_build_object("+
    "'live',(SELECT live_proofs FROM flow_observation_state WHERE singleton),"+
    "'opportunities',(SELECT coalesce(sum(opportunities),0) FROM flow_observation_hourly),"+
    "'epoch',coalesce((SELECT epoch FROM flow_observation_epochs ORDER BY epoch DESC LIMIT 1),0),"+
    "'dropped_seen',coalesce((SELECT dropped_seen FROM flow_observation_epochs ORDER BY epoch DESC LIMIT 1),0),"+
    "'failed_seen',coalesce((SELECT failed_seen FROM flow_observation_epochs ORDER BY epoch DESC LIMIT 1),0))"));
  if(Object.values(state).some(v=>!Number.isSafeInteger(v)||v<0)) throw Error('invalid FLOW state');
  return state;
}
function flowDelta(before,after){
  return {live_before:before.live,live_after:after.live,capacity:100000,
    opportunities:after.opportunities-before.opportunities,
    epoch_before:before.epoch,epoch_after:after.epoch,
    // These are cumulative process counters acknowledged by the last
    // checkpoint; a successor epoch inherits them. Do not sum old epochs.
    checkpoint_dropped:after.dropped_seen-before.dropped_seen,
    checkpoint_failed:after.failed_seen-before.failed_seen};
}

const ticks = Number(execFileSync('getconf',['CLK_TCK'],{encoding:'utf8'}));
function processStats(pid) {
  const stat=readFileSync('/proc/'+pid+'/stat','utf8').split(' ');
  const status=readFileSync('/proc/'+pid+'/status','utf8');
  return {cpu:(Number(stat[13])+Number(stat[14]))/ticks,
    rss:Number(status.match(/VmRSS:\s*(\d+)/)[1])/1024, hwm:Number(status.match(/VmHWM:\s*(\d+)/)[1])/1024};
}

let editSerial=0;
function revision(){
  const result=pg('SELECT revision FROM home_rank_epoch WHERE singleton');
  if(!/^\d+$/.test(result)) throw Error('missing catalogue epoch');
  return result;
}
async function changeTags(){
  const marker=++editSerial%2?'changedprobea':'changedprobeb';
  await sleep(5000);
  const started=performance.now();
  // Alternate a nonmatching marker, retaining all original reader topics.
  // Each mixed stage commits real changes via the application-role triggers.
  const sql="UPDATE books SET tags=array_remove(array_remove(tags,'changedprobea'),'changedprobeb') || ARRAY['"+marker+"'] WHERE id BETWEEN 4001 AND 4128 AND NOT(tags @> ARRAY['"+marker+"'])";
  const {stdout}=await require('node:util').promisify(execFile)('psql',
    ['-X','-h','127.0.0.1','-U','tor_app','-d','tor_ci','-v','ON_ERROR_STOP=1','-c',sql],
    {env:{...process.env,PGPASSWORD:'tor-load-ci-app'}});
  if(!stdout.includes('UPDATE 128')) throw Error('missing concurrent edit');
  return Math.round(performance.now()-started);
}

async function stage(pid,rate,mode,round) {
  const seconds=10, total=rate*seconds;
  const epoch_before=revision(), flowBefore=flowState();
  const before=database(), statementsBefore=statementStats(), start=processStats(pid);
  const counts={complete:0,incomplete:0,duplicate:0,forbidden:0,error:0,dropped:0};
  const samples=[], completeSamples=[], pending=new Set();
  const delivered={proofCount:0,stripCards:0,stripMissing:0};
  const cohorts={guest:newCohort(),member_cookie:newCohort()};
  let peak=start.rss;
  const sampler=setInterval(()=>{peak=Math.max(peak,processStats(pid).rss);},200);
  const begin=Date.now(), t0=performance.now();
  const edit=mode==='mixed'?changeTags().catch(()=>null):Promise.resolve(null);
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
    const task=request(i).then(response=>{
      const {result}=response;
      for(const field of Object.keys(delivered)) delivered[field]+=response[field];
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
  const epoch_after=revision(), flow=flowDelta(flowBefore,flowState());
  const keys=['commits','rollbacks','hits','reads','temp_bytes','sql_calls','sql_exec_ms','indexed_hydrates','reference_queries','weighted_reads'];
  const pg_stats=Object.fromEntries(keys.map((k,i)=>[k,delta[i]]));
  const diagnostics=parseDiagnostics(readFileSync(process.env.RUNNER_TEMP+'/tor-home-server.log','utf8'),begin,finished);
  const by_cohort=Object.fromEntries(Object.entries(cohorts).map(([key,c])=>[key,cohortSummary(c,wall)]));
  const offered=Object.values(by_cohort).reduce((sum,c)=>sum+c.offered,0);
  if(offered!==total) throw Error('cohort accounting mismatch');
  const outcome={rate,mode,round,seconds,total,edit_ms,epoch_before,epoch_after,epoch_unchanged:epoch_before===epoch_after,flow,...diagnostics,...counts,by_cohort,complete_per_second:+(counts.complete/wall).toFixed(1),
    p50_ms:percentile(samples,.50),p95_ms:percentile(samples,.95),p99_ms:percentile(samples,.99),
    complete_p95_ms:percentile(completeSamples,.95),web_cpu_pct:Math.round(100*(end.cpu-start.cpu)/wall),web_peak_mib:Math.ceil(peak),
    web_lifetime_peak_mib:Math.ceil(end.hwm),pg_stats,pg_statement_groups};
  // Preserve the historical strip metric, but never confuse it with full
  // FLOW acceptance. Checkpoint counters can lag the HTTP measurement window.
  outcome.within_target=counts.complete===total && outcome.p95_ms<500 && pg_stats.indexed_hydrates>=total;
  outcome.strip_within_target=outcome.within_target;
  outcome.flow_issuance=flowIssuance(flow,delivered);
  outcome.full_service_within_target=false; // Browser callbacks are not exercised here.
  console.log('HOME_HTTP '+JSON.stringify(outcome));
  return outcome;
}

async function warmIndexed(pid){
  const before=database();
  for(let i=0;i<50;i++){
    const {result}=await request(i);
    if(result==='forbidden'||result==='duplicate') throw Error(result);
    if(result==='complete' && i%2 && database()[7]>before[7]){
      console.log('HOME_WARM '+JSON.stringify({warm:true,...processStats(pid)}));
      return;
    }
    await sleep(500);
  }
  throw Error('indexed member warmup did not recover');
}

function flowIssuance(flow,delivered){
  const valid=flow.epoch_before===flow.epoch_after&&flow.epoch_before>0&&
    flow.checkpoint_dropped>=0&&flow.checkpoint_failed>=0&&flow.opportunities>=0;
  let status='unverified';
  if(!valid) status='counter_discontinuity';
  else if(flow.checkpoint_dropped||flow.checkpoint_failed||delivered.stripMissing)
    status='loss_observed';
  else if(flow.live_after>=flow.capacity) status='capacity_reached';
  else if(flow.opportunities<delivered.proofCount) status='durability_shortfall';
  // Even a matched count is not per-proof persistence or complete browser
  // measurement. The collector checkpoints may lag and other probes can issue.
  return {...delivered,status,browser_callbacks_tested:false};
}

function invalidStage(r){
  const badEdit=r.mode==='mixed'&&(r.edit_ms===null||BigInt(r.epoch_after)<=BigInt(r.epoch_before));
  return !!(badEdit||r.duplicate||r.forbidden||!r.pg_stats.indexed_hydrates||
    !r.pg_stats.weighted_reads||!r.complete||!r.pg_statement_groups.valid||
    !r.checkout.samples||!r.phase_samples.reports||
    r.checkout.reports!==r.phase_samples.reports||r.phase_samples.overflow||
    r.phase_samples.empty===r.phase_samples.reports);
}

async function main(){
  selfTest();
  const pid=Number(process.argv[2]);
  if(!Number.isInteger(pid)||pid<=1||process.env.GITHUB_ACTIONS!=='true') throw Error('isolated CI only');
  if(pg('SELECT count(*) FROM books')!=='1000000') throw Error('invalid catalogue');
  probeHydration();
  let invalid=false;
  let cleanPairs=0;
  // Same process, pool, corpus and reader rotation. Counterbalance order
  // across three pairs; recover a warm indexed response before every stage.
  // A quiet arm still has normal service workers and analytics enabled.
  for(let round=0;round<3;round++){
    const pair={};
    for(const mode of round%2?['mixed','quiet']:['quiet','mixed']){
      await warmIndexed(pid);
      const r=await stage(pid,100,mode,round);
      invalid=invalidStage(r)||invalid;
      pair[mode]=r;
    }
    const {quiet,mixed}=pair;
    const comparable=quiet.epoch_unchanged&&mixed.edit_ms!==null&&
      BigInt(mixed.epoch_after)>BigInt(mixed.epoch_before);
    if(comparable) cleanPairs++;
    console.log('HOME_HTTP_PAIR '+JSON.stringify({round,comparable,
      quiet_complete:quiet.complete,mixed_complete:mixed.complete,
      quiet_p95_ms:quiet.p95_ms,mixed_p95_ms:mixed.p95_ms,
      quiet_refreshes:quiet.refresh.attempts.length,mixed_refreshes:mixed.refresh.attempts.length,
      delta_complete:mixed.complete-quiet.complete}));
  }
  console.log('HOME_HTTP_PAIR_SUMMARY '+JSON.stringify({pairs:3,cleanPairs}));
  for(const rate of [250,500,1000]){
    await warmIndexed(pid);
    const r=await stage(pid,rate,'mixed',0);
    invalid=invalidStage(r)||invalid;
  }
  // Saturation is evidence; missing evidence is not a successful load run.
  probeSignalSummary();
  if(invalid||!cleanPairs) throw Error('invalid sample: verify hydration, sessions, ACL, duplicates, shelf and matched epochs');
}
module.exports={validate,observationCounts,flowIssuance};
if(require.main===module) main().catch(e=>{console.error(e);process.exitCode=1;}).finally(()=>agent.destroy());
