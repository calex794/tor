'use strict';
// Combined HOME-UNIFIED + standalone FLOW. Disposable loopback fixture only.
// HTTP stress sends synthetic rendered-only frames, never fabricated views/clicks.
// A separate real Chromium oracle exercises actual browser events at 100 RPS arm.
const assert=require('node:assert/strict');
const http=require('node:http');
const {performance}=require('node:perf_hooks');
const {createHash}=require('node:crypto');
const {readFileSync,writeFileSync}=require('node:fs');
const {execFileSync,execFile,spawnSync}=require('node:child_process');
const {promisify}=require('node:util');
const {setTimeout:sleep}=require('node:timers/promises');
const {validate}=require('./http.cjs');
const {percentile,parseDiagnostics}=require('./diagnostics.cjs');
const rate=Number(process.env.TOR_HOME_FLOW_RATE);
const poolSize=Number(process.env.TOR_CI_HOME_POOL_SIZE||3);
const stageSeconds=Number(process.env.TOR_HOME_FLOW_SECONDS||10);
const liveCardLimit=Number(process.env.TOR_CI_HOME_FLOW_LIVE_CARDS||6250);
const pid=Number(process.argv[2]);
const origin='http://127.0.0.1:3089';
const out=process.env.RUNNER_TEMP;
const agent=new http.Agent({keepAlive:true,maxSockets:256});
const pgArgs=['-XAtq','-h','127.0.0.1','-U','postgres','-d','tor_ci','-v','ON_ERROR_STOP=1'];
const pg=sql=>execFileSync('psql',[...pgArgs,'-c',sql],{encoding:'utf8',timeout:15000,maxBuffer:16*1024*1024}).trim();
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const cookie=i=>i%2?'tor-dev-session='+String(1+((i-1)/2)%128).padStart(43,'0'):'';
const add=(a,b)=>Object.fromEntries(Object.keys(a).map(k=>[k,a[k]+b[k]]));
const diff=(a,b)=>Object.fromEntries(Object.keys(a).map(k=>[k,b[k]-a[k]]));
const tally=(m,k)=>{m[k]=(m[k]||0)+1;};
const totals=()=>JSON.parse(pg("SELECT json_build_object('opportunities',coalesce(sum(opportunities),0),'rendered',coalesce(sum(rendered),0),'views',coalesce(sum(views),0),'clicks',coalesce(sum(clicks),0)) FROM flow_engine_hourly"));
const stats=()=>JSON.parse(pg("SELECT json_build_object('indexed_hydrates',coalesce(sum(calls) FILTER(WHERE query LIKE '%requested%' AND query LIKE '%score_genres%'),0),'reference_queries',coalesce(sum(calls) FILTER(WHERE query LIKE '%rotating_editorial%' OR query LIKE '%raw_recent AS MATERIALIZED%'),0),'weighted_reads',coalesce(sum(calls) FILTER(WHERE query LIKE '%weighted_terms%'),0),'calls',coalesce(sum(calls),0),'exec_ms',coalesce(sum(total_exec_time),0)) FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='tor_app') AND dbid=(SELECT oid FROM pg_database WHERE datname=current_database())"));
// Fixed numeric categories: never publish query text or bound parameters.
const groups=()=>JSON.parse(pg(`SELECT coalesce(json_object_agg(kind,json_build_object('calls',calls,'ms',ms,'hits',hits,'reads',reads)),'{}'::json)
 FROM (SELECT kind,sum(calls) calls,sum(total_exec_time) ms,sum(shared_blks_hit) hits,sum(shared_blks_read) reads
 FROM (SELECT calls,total_exec_time,shared_blks_hit,shared_blks_read,
 CASE
 WHEN query LIKE '%weighted_terms%' THEN 'interests'
 WHEN query LIKE '%requested%' AND query LIKE '%score_genres%' THEN 'home_hydrate'
 WHEN query LIKE '%home_rank_epoch%' THEN 'home_authority'
 WHEN query LIKE '%rotating_editorial%' OR query LIKE '%raw_recent AS MATERIALIZED%' THEN 'home_reference'
 WHEN query LIKE '%flow_observation_epochs%' OR query LIKE '%flow_observation_health_hourly%' THEN 'flow_health'
 WHEN query LIKE '%flow_engine_capacity%' THEN 'flow_capacity'
 WHEN query LIKE '%flow_engine_pages%' THEN 'flow_pages'
 WHEN query LIKE '%flow_engine_receipts%' THEN 'flow_receipts'
 WHEN query LIKE '%flow_engine_hourly%' THEN 'flow_hourly'
 WHEN query LIKE '%rec_materializable_books%' THEN 'live_eligibility'
 WHEN query LIKE '%sessions%' THEN 'session'
 WHEN query ~* '^(BEGIN|COMMIT|ROLLBACK|SET LOCAL)' OR query LIKE 'SELECT set_config%' THEN 'transaction'
 ELSE 'other' END AS kind
 FROM pg_stat_statements WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='tor_app')
 AND dbid=(SELECT oid FROM pg_database WHERE datname=current_database())) q GROUP BY kind) g`));
const groupDelta=(a,b)=>Object.fromEntries([...new Set([...Object.keys(a),...Object.keys(b)])].map(k=>[k,Object.fromEntries(['calls','ms','hits','reads'].map(m=>[m,Math.round(((b[k]?.[m]||0)-(a[k]?.[m]||0))*1000)/1000]))]));
const liveConnections=()=>Number(pg("SELECT count(*) FROM pg_stat_activity WHERE usename='tor_app' AND datname='tor_ci'"));
const legacyEmpty=()=>pg("SELECT NOT (EXISTS(SELECT 1 FROM flow_observation_proofs) OR EXISTS(SELECT 1 FROM flow_observation_hourly) OR EXISTS(SELECT 1 FROM flow_engine_shadow_links) OR EXISTS(SELECT 1 FROM flow_engine_shadow_hourly))")==='t';
const clear=()=>pg("SELECT NOT (EXISTS(SELECT 1 FROM flow_engine_pages WHERE NOT opportunities_applied OR pending_count>0) OR EXISTS(SELECT 1 FROM flow_engine_receipts WHERE NOT applied) OR EXISTS(SELECT 1 FROM flow_engine_capacity WHERE pending_receipts>0))")==='t';
const storage=()=>JSON.parse(pg("SELECT json_build_object('pages',pg_total_relation_size('flow_engine_pages'),'receipts',pg_total_relation_size('flow_engine_receipts'),'hourly',pg_total_relation_size('flow_engine_hourly'),'page_count',(SELECT count(*) FROM flow_engine_pages),'receipt_count',(SELECT count(*) FROM flow_engine_receipts),'pending_pages',(SELECT count(*) FROM flow_engine_pages WHERE NOT opportunities_applied OR pending_count>0),'pending_receipts',(SELECT sum(pending_receipts) FROM flow_engine_capacity),'live_cards',(SELECT sum(live_cards) FROM flow_engine_capacity),'max_shard_cards',(SELECT max(live_cards) FROM flow_engine_capacity))"));
const revision=()=>BigInt(pg('SELECT revision FROM home_rank_epoch WHERE singleton'));
const rss=()=>Number(readFileSync('/proc/'+pid+'/status','utf8').match(/VmRSS:\s*(\d+)/)[1])/1024;
const hwm=()=>Number(readFileSync('/proc/'+pid+'/status','utf8').match(/VmHWM:\s*(\d+)/)[1])/1024;
const cpu=()=>{const s=readFileSync('/proc/'+pid+'/stat','utf8').split(' ');return (Number(s[13])+Number(s[14]))/Number(execFileSync('getconf',['CLK_TCK'],{encoding:'utf8'}));};
function snapshot(){
  const pages=JSON.parse(pg("SELECT coalesce(json_object_agg(encode(digest,'hex'),json_build_object('cards',cards,'rendered',encode(rendered,'hex'))),'{}'::json) FROM flow_engine_pages"));
  return {pages,totals:totals(),receipts:Number(pg('SELECT count(*) FROM flow_engine_receipts')),
    capacity:JSON.parse(pg("SELECT json_build_object('live',sum(live_cards),'max_shard',max(live_cards),'pending',sum(pending_receipts)) FROM flow_engine_capacity")),
    legacyEmpty:legacyEmpty(),wal:pg('SELECT pg_current_wal_insert_lsn()::text')};
}
async function settle(){
  for(let i=0;i<60;i++){if(clear()) return true;await sleep(500);}
  return clear();
}
function request(method,path,auth,body){
  return new Promise(resolve=>{
    let finished=false,timer,req;
    const finish=value=>{if(finished)return;finished=true;clearTimeout(timer);resolve(value);};
    const headers=auth?{Cookie:auth}:{};
    if(body)Object.assign(headers,{'Content-Type':'application/octet-stream','Content-Length':body.length,'X-Tor-Observation':'1',Origin:origin});
    req=http.request({host:'127.0.0.1',port:3089,path,method,headers,agent},res=>{
      const chunks=[];
      res.on('data',chunk=>chunks.push(chunk));
      res.on('end',()=>finish({status:res.statusCode,body:Buffer.concat(chunks).toString('utf8')}));
      res.on('error',()=>finish({status:0,body:''}));
      res.on('aborted',()=>finish({status:0,body:''}));
    });
    timer=setTimeout(()=>{req.destroy();finish({status:0,body:''});},3500);
    req.on('error',()=>finish({status:0,body:''}));
    req.end(body);
  });
}
function marker(html){
  const tags=[...html.matchAll(/<meta name="tor-flow-page"[^>]*>/g)].map(m=>m[0]);
  if(!tags.length)return {state:'missing'};
  if(tags.length!==1)return {state:'duplicate'};
  const token=tags[0].match(/\bcontent="([A-Za-z0-9_-]{43})"/)?.[1];
  const count=Number(tags[0].match(/\bdata-cards="(\d+)"/)?.[1]);
  const ordinals=[...html.matchAll(/\bdata-flow-index="(\d+)"/g)].map(m=>Number(m[1]));
  if(!token||!tags[0].includes('data-mode="compact"')||!tags[0].includes('data-heartbeat="1"')||
    html.includes('data-flow-proof="')||!Number.isInteger(count)||count<1||count>128||
    count!==ordinals.length||new Set(ordinals).size!==count||ordinals.some(x=>x<0||x>=count))return {state:'invalid'};
  const raw=Buffer.from(token,'base64url');
  if(raw.length!==32||raw.toString('base64url')!==token)return {state:'invalid'};
  return {state:'signed',raw,count,digest:hash(raw)};
}
function renderedFrame(m){
  const width=Math.ceil(m.count/8),frame=Buffer.alloc(36+3*width);
  frame[0]=1;frame[1]=m.count;frame.writeUInt16LE(1,2);m.raw.copy(frame,4);
  for(let i=0;i<m.count;i++)frame[36+(i>>3)]|=1<<(i&7);
  return frame;
}
function renderMask(count){
  const b=Buffer.alloc(16);for(let i=0;i<count;i++)b[i>>3]|=1<<(i&7);
  return b.toString('hex');
}
async function visit(i){
  const auth=cookie(i),started=performance.now();
  const response=await request('GET','/',auth);
  const navMs=performance.now()-started;
  if(response.status!==200)return {result:'error',state:'no_http_200',navMs,ack:0,serviceMs:navMs};
  const result=validate(response.body),m=marker(response.body);
  let ack=0;
  if(m.state==='signed'){
    const frame=renderedFrame(m);
    // Retry an identical frame on the same witness only. A 204 may mean replay.
    for(let n=0;n<3;n++){
      ack=(await request('POST','/api/v1/flow/observations',auth,frame)).status;
      if(ack===204||![0,425,429,503].includes(ack))break;
      if(n<2)await sleep(50*(n+1));
    }
  }
  return {result,state:m.state,digest:m.digest,count:m.count,ack,navMs,serviceMs:performance.now()-started};
}
async function warm(){
  for(let i=0;i<60;i++){
    const before=stats(),r=await visit(1+2*(i%128)),after=stats();
    if(r.result==='complete'&&r.state==='signed'&&r.ack===204&&after.indexed_hydrates>before.indexed_hydrates&&after.weighted_reads>before.weighted_reads){
      assert.ok(await settle(),'warmup projection not settled');
      console.log('HOME_FLOW_WARM '+JSON.stringify({indexed:true,member:true,attempts:i+1,rss_mib:rss(),capacity:snapshot().capacity}));
      return;
    }
    await sleep(500);
  }
  throw Error('indexed personalized warmup did not recover');
}
function newPages(before,after){return Object.fromEntries(Object.entries(after.pages).filter(([k])=>!Object.hasOwn(before.pages,k)));}
function sameKeys(a,b){return Object.keys(a).length===Object.keys(b).length&&Object.keys(a).every(k=>Object.hasOwn(b,k));}
function retained(before,after){return Object.keys(before.pages).every(k=>Object.hasOwn(after.pages,k));}
async function browserOracle(){
  const before=snapshot();
  const child=spawnSync(process.execPath,['tests/load/flow_next/flow_engine_browser_30.cjs'],{
    encoding:'utf8',timeout:100000,maxBuffer:8*1024*1024,
    env:{...process.env,TOR_SCALE_TICKS:'30',TOR_SCALE_ORIGIN:origin,TOR_SCALE_FIXTURE_ACK:'synthetic-only'}});
  writeFileSync(out+'/tor-home-flow-browser.json',child.stdout||'');
  writeFileSync(out+'/tor-home-flow-browser-error.log',child.stderr||'');
  let sample=null;try{sample=JSON.parse(child.stdout);}catch(_){}
  const projected=await settle(),after=snapshot(),pages=newPages(before,after);
  const expected=Object.fromEntries((sample?.samples||[]).filter(r=>r.marker).map(r=>[r.marker,r.cards]));
  const actual=diff(before.totals,after.totals);
  const exact=sample&&sameKeys(expected,pages)&&Object.entries(expected).every(([d,c])=>pages[d].cards===c)&&
    Object.keys(actual).every(k=>actual[k]===sample.expected.totals[k])&&
    after.receipts-before.receipts===sample.expected.acknowledgedFrames&&retained(before,after);
  const ok=child.status===0&&sample?.planned===30&&sample?.consistent===30&&sample?.populatedPromoPages===30&&
    exact&&projected&&after.legacyEmpty;
  console.log('HOME_FLOW_BROWSER '+JSON.stringify({ok:!!ok,planned:sample?.planned??null,consistent:sample?.consistent??null,
    populated:sample?.populatedPromoPages??null,expected:sample?.expected??null,actual,projected,exact:!!exact,legacyEmpty:after.legacyEmpty}));
  return !!ok;
}
async function edit(){
  await sleep(5000);
  const t=performance.now();
  const sql="UPDATE books SET tags=tags||ARRAY['compact-home-probe'] WHERE id BETWEEN 4001 AND 4128 AND NOT(tags @> ARRAY['compact-home-probe'])";
  const {stdout}=await promisify(execFile)('psql',['-X','-h','127.0.0.1','-U','tor_app','-d','tor_ci','-v','ON_ERROR_STOP=1','-c',sql],
    {env:{...process.env,PGPASSWORD:'tor-load-ci-app'},timeout:15000});
  if(!stdout.includes('UPDATE 128'))throw Error('missing catalogue edit');
  return Math.round(performance.now()-t);
}
const cohort=()=>({offered:0,complete:0,full:0,dropped:0,results:{},markers:{},acks:{},nav:[],service:[]});
function summarize(c,wall){return {offered:c.offered,complete:c.complete,full:c.full,dropped:c.dropped,results:c.results,markers:c.markers,acks:c.acks,
  complete_per_second:+(c.complete/wall).toFixed(1),full_per_second:+(c.full/wall).toFixed(1),p95_ms:percentile(c.nav,.95),p99_ms:percentile(c.nav,.99),service_p95_ms:percentile(c.service,.95)};}
async function stage(){
  const seconds=stageSeconds,total=rate*seconds;
  assert.ok(await settle(),'pre-stage projection not settled');
  const before=snapshot(),storageBefore=storage(),sqlBefore=stats(),groupsBefore=groups(),connectionsBefore=liveConnections(),epochBefore=revision(),cpuBefore=cpu(),begin=Date.now();
  const logOffset=readFileSync(out+'/tor-home-server.log','utf8').length;
  let peak=rss(),duplicateWitness=0,editError=null;
  const samples={guest:cohort(),member:cohort()},seen={},pending=new Set(),drops={scheduler:0,capacity:0};
  const sampler=setInterval(()=>{peak=Math.max(peak,rss());},200);
  const t0=performance.now(),mutation=edit().catch(e=>{editError=e.name;return null;});
  for(let i=0;i<total;i++){
    const due=t0+1000*i/rate,delay=due-performance.now();
    if(delay>0)await sleep(delay);
    const c=samples[i%2?'member':'guest'];c.offered++;
    const late=performance.now()-due>50;
    if(late||pending.size>=256){c.dropped++;drops[late?'scheduler':'capacity']++;continue;}
    const task=visit(i).then(r=>{
      tally(c.results,r.result);tally(c.markers,r.state);
      c.nav.push(r.navMs+Math.max(0,performance.now()-due-r.serviceMs));
      c.service.push(performance.now()-due);
      if(r.result==='complete')c.complete++;
      if(r.state==='signed'){
        tally(c.acks,String(r.ack));
        if(Object.hasOwn(seen,r.digest))duplicateWitness++;
        seen[r.digest]={cards:r.count,ack:r.ack===204};
        if(r.result==='complete'&&r.ack===204)c.full++;
      }
    }).finally(()=>pending.delete(task));
    pending.add(task);
  }
  await Promise.all(pending);clearInterval(sampler);
  const wall=(performance.now()-t0)/1000,finished=Date.now(),cpuAfter=cpu(),editMs=await mutation,epochAfter=revision();
  const storageAtEnd=storage(),settleStarted=performance.now();
  const projected=await settle(),settleMs=Math.round(performance.now()-settleStarted),after=snapshot(),storageAfter=storage(),sql=diff(sqlBefore,stats()),pages=newPages(before,after);
  const actual=diff(before.totals,after.totals);
  const expected={opportunities:0,rendered:0,views:0,clicks:0};
  let acked=0,wrongCards=0,wrongMask=0;
  for(const [d,row] of Object.entries(seen)){
    expected.opportunities+=row.cards;if(row.ack){expected.rendered+=row.cards;acked++;}
    if(pages[d]?.cards!==row.cards)wrongCards++;
    if(row.ack&&pages[d]?.rendered!==renderMask(row.cards))wrongMask++;
  }
  const exact=sameKeys(seen,pages)&&retained(before,after)&&!duplicateWitness&&!wrongCards&&!wrongMask&&
    after.receipts-before.receipts===acked&&Object.keys(expected).every(k=>expected[k]===actual[k]);
  const byCohort=Object.fromEntries(Object.entries(samples).map(([k,c])=>[k,summarize(c,wall)]));
  const complete=samples.guest.complete+samples.member.complete,full=samples.guest.full+samples.member.full;
  const nav=[...samples.guest.nav,...samples.member.nav],service=[...samples.guest.service,...samples.member.service];
  let diagnostics=null,diagnosticError=null;
  const log=readFileSync(out+'/tor-home-server.log','utf8');
  try{diagnostics=parseDiagnostics(log,begin,finished);}catch(e){diagnosticError=e.message;}
  const stageLog=log.slice(logOffset);
  const markers={};for(const m of stageLog.matchAll(/compact marker omitted reason=([a-z_]+)/g))tally(markers,m[1]);
  const deadlinePhases={};for(const m of stageLog.matchAll(/compact registration deadline phase=([a-z_]+)/g))tally(deadlinePhases,m[1]);
  const wal=Number(pg("SELECT pg_wal_lsn_diff('"+after.wal+"','"+before.wal+"')::bigint"));
  const phases=diagnostics?.phase_samples;
  const personalization=phases?.personalization;
  const personalizationExact=phases?.reports===total&&phases.overflow===0&&phases.empty===0&&
    personalization?.member===samples.member.offered&&personalization.guest===samples.guest.offered&&personalization.failed===0;
  const summary={rate,poolSize,liveCardLimit,personalizationExact,personalization,storageBefore,storageAtEnd,storageAfter,settleMs,connectionsBefore,connectionsAfter:liveConnections(),queryGroups:groupDelta(groupsBefore,groups()),seconds,total,complete,full,p95_ms:percentile(nav,.95),p99_ms:percentile(nav,.99),service_p95_ms:percentile(service,.95),
    complete_per_second:+(complete/wall).toFixed(1),full_per_second:+(full/wall).toFixed(1),byCohort,drops,editMs,editError,epochAdvanced:epochAfter>epochBefore,
    indexed:sql.indexed_hydrates,reference:sql.reference_queries,weighted:sql.weighted_reads,sql,diagnostics,diagnosticError,
    rss_peak_mib:Math.ceil(peak),lifetime_hwm_mib:Math.ceil(hwm()),cpu_pct:Math.round(100*(cpuAfter-cpuBefore)/wall),wal_bytes:wal,
    capacity_before:before.capacity,capacity_after:after.capacity,marker_rejections_stage:markers,deadline_phases_stage:deadlinePhases,
    expected,actual,registered:Object.keys(pages).length,observed:Object.keys(seen).length,acked,duplicateWitness,wrongCards,wrongMask,projected,exact,legacyEmpty:after.legacyEmpty};
  summary.accepted=complete===total&&full===total&&summary.p95_ms<500&&summary.service_p95_ms<1000&&
    sql.indexed_hydrates>=total&&personalizationExact&&sql.weighted_reads>0&&summary.epochAdvanced&&editMs!==null&&
    diagnostics!==null&&diagnostics.refresh.delta>0&&exact&&projected&&after.legacyEmpty;
  console.log('HOME_FLOW_COMBINED '+JSON.stringify(summary));
  return summary.accepted;
}
async function main(){
  assert.equal(process.env.GITHUB_ACTIONS,'true');
  assert.equal(process.env.TOR_FLOW_MODE,'compact');
  assert.equal(process.env.TOR_HOME_RANKED_ENABLED,'1');
  assert.equal(process.env.TOR_CI_HOME_FLOW_PHASES_ALL,'1');
  assert.equal(poolSize,3);
  assert.ok([10,60].includes(stageSeconds));
  assert.equal(liveCardLimit,stageSeconds===60?50000:6250);
  assert.equal(process.env.TOR_FLOW_COMPACT_SHADOW_ENABLED,'0');
  assert.match(process.env.TEST_DATABASE_URL||'',/^postgresql:\/\/tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432\/tor_ci$/);
  assert.ok([100,250,500,1000].includes(rate)&&Number.isInteger(pid)&&pid>1&&out);
  assert.equal(pg("SELECT current_database()||':'||current_setting('tor.home_flow_ci',true)"),'tor_ci:disposable');
  assert.equal(pg('SELECT count(*) FROM books'),'1000000');
  assert.ok(legacyEmpty()&&Object.keys(snapshot().pages).length===0,'expected fresh FLOW state');
  await warm();
  const browserOk=rate===100?await browserOracle():true;
  const loadOk=await stage();
  if(!browserOk||!loadOk)process.exitCode=1;
}
main().catch(e=>{console.error('HOME_FLOW_FAILURE '+e.name+': '+e.message);process.exitCode=1;}).finally(()=>agent.destroy());
