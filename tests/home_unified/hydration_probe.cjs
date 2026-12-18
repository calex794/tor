'use strict';
// Exact same-snapshot comparison on the installed million-book fixture.
// Compare previous double-read, current single-view, and a bounded set probe.
const assert=require('node:assert/strict');
const {execFileSync}=require('node:child_process');
const {readFileSync}=require('node:fs');
assert.equal(process.env.GITHUB_ACTIONS,'true');
assert.match(process.env.TEST_DATABASE_URL||'',/^postgresql:\/\/tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432\/tor_ci$/);
const baseline=readFileSync('tests/home_unified/hydration_keyed_reference.sql','utf8').trim();
const single=readFileSync('tests/home_unified/hydration_single_reference.sql','utf8').trim();
const arrayProbe=readFileSync('crates/ads/src/repositories/editorial/home_rank/hydrate_keyed.sql','utf8').trim();
assert.notEqual(arrayProbe,single,'expected distinct hydration queries');
assert.notEqual(single,baseline,'expected distinct reference queries');
const arms=[['baseline',baseline],['single',single],['array_probe',arrayProbe]];
const arr=(xs,type)=>'ARRAY['+xs.join(',')+']::'+type+'[]';
const recent=Array.from({length:512},(_,i)=>1000000-i);
const spread=Array.from({length:512},(_,i)=>1+((i*1949+4000)%1000000));
const mixed=Array.from({length:512},(_,i)=>i<256?i+1:990000+i);
const cases=[
  {name:'recent_guest',tier:0,ids:recent,hidden:[]},
  {name:'spread_member',tier:0,ids:spread,hidden:spread.slice(0,32)},
  {name:'mixed_adult',tier:1,ids:mixed,hidden:mixed.slice(10,30)},
  {name:'mixed_pro',tier:2,ids:mixed.concat(mixed.slice(0,8)),hidden:mixed.slice(30,60)}
];
let script=[
  'BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;',
  "SET LOCAL statement_timeout='15s';",
  "SELECT 1 / CASE WHEN current_database()='tor_ci' AND current_user='tor_app'",
  "AND current_setting('tor.home_flow_ci',true)='disposable'",
  "AND (SELECT count(*) FROM books)=1000000 THEN 1 ELSE 0 END;",
  ''
].join('\n');
const modes=['force_generic_plan','force_custom_plan','auto'];
for(const mode of modes){
  script+="SET LOCAL plan_cache_mode='"+mode+"';\n";
  for(const [name,sql] of arms){
    script+='PREPARE '+name+'(integer,bigint[],bigint[],text[],text[],text[]) AS SELECT row_to_json(t) FROM ('+sql+') t ORDER BY book_id;\n';
  }
  for(const {name,tier,ids,hidden} of cases){
    const args=[tier,arr(hidden,'bigint'),arr(ids,'bigint'),"ARRAY['g1','g2']::text[]","ARRAY['common','t5']::text[]","ARRAY['f3']::text[]"].join(',');
    for(const [arm] of arms){
      script+='\\echo CASE '+mode+' '+name+' '+arm+'\nEXECUTE '+arm+'('+args+');\n\\echo END\n';
    }
    for(let rep=0;rep<3;rep++){
      for(const [arm] of [...arms.slice(rep),...arms.slice(0,rep)]){
        script+='\\echo PLAN '+mode+' '+name+' '+arm+'\nEXPLAIN (ANALYZE,BUFFERS,FORMAT JSON) EXECUTE '+arm+'('+args+');\n\\echo END\n';
      }
    }
  }
  script+='DEALLOCATE ALL;\n';
}
script+='ROLLBACK;\n';
const result=execFileSync('psql',['-XAtq','-v','ON_ERROR_STOP=1',process.env.TEST_DATABASE_URL],{
  input:script,encoding:'utf8',timeout:240000,maxBuffer:32*1024*1024});
const rows={},plans={};
function nodes(plan,counts){
  const key=plan['Node Type']+(plan['Relation Name']?' '+plan['Relation Name']:'');
  counts[key]=(counts[key]||0)+(plan['Actual Loops']||0);
  for(const child of plan.Plans||[])nodes(child,counts);
}
for(const m of result.matchAll(/^(CASE|PLAN) (\S+) (\S+) (\S+)\r?\n([\s\S]*?)^END$/gm)){
  const [,kind,mode,name,arm,body]=m,key=mode+' '+name+' '+arm;
  if(kind==='CASE'){
    assert.ok(!Object.hasOwn(rows,key));
    rows[key]=body.trim()?body.trim().split('\n').map(line=>JSON.parse(line)):[];
  }else{
    const p=JSON.parse(body)[0],counts={};nodes(p.Plan,counts);
    (plans[key]||=[]).push({ms:p['Execution Time'],hits:p.Plan['Shared Hit Blocks'],reads:p.Plan['Shared Read Blocks'],nodes:counts});
  }
}
let parity=0;const metrics={};
function median(xs){return xs.slice().sort((a,b)=>a-b)[Math.floor(xs.length/2)];}
for(const mode of modes){
  for(const {name,hidden} of cases){
    const key=mode+' '+name,a=rows[key+' baseline'],b=rows[key+' single'];
    assert.ok(a?.length>0&&b?.length>0,'missing hydration rows');
    assert.deepEqual(b,a,key);
    assert.ok(a.every(r=>!hidden.includes(r.book_id)),key+' hidden leak');
    parity++;
    const candidate=rows[key+' array_probe'];
    assert.deepEqual(candidate,a,key+' array probe');
    parity++;
    const p=plans[key+' baseline'],q=plans[key+' single'],r=plans[key+' array_probe'];
    assert.equal(p?.length,3);assert.equal(q?.length,3);assert.equal(r?.length,3);
    const summary=xs=>({median_ms:median(xs.map(x=>x.ms)),median_hits:median(xs.map(x=>x.hits)),median_reads:median(xs.map(x=>x.reads)),nodes:xs[1].nodes});
    metrics[key]={rows:a.length,baseline:summary(p),single:summary(q),array_probe:summary(r)};
  }
}
assert.equal(parity,24);
console.log('HOME_FLOW_HYDRATE_PROBE '+JSON.stringify({parity,metrics}));
