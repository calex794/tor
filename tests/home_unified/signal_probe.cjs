'use strict';
// Same RR snapshot, exact existing totals/genre SQL vs narrow signal summary.
// Run AFTER HTTP stages so this full-catalogue comparison cannot warm them.
const {execFileSync}=require('node:child_process');
const {readFileSync}=require('node:fs');
const {join}=require('node:path');
const assert=require('node:assert/strict');

function queries(report, candidate){
  const base=report.match(/const BASE: &str = r#"([\s\S]*?)"#;/);
  const total=report.match(/let totals\s*=\s*format!\("([^"]+)",\s*sum_columns\(""\),\s*sum_columns\("previous_"\)\)/);
  const genres=report.match(/let genre_sql\s*=\s*format!\(\s*r#"([\s\S]*?)"#\s*\)/);
  assert(base&&total&&genres,'reference SQL extraction');
  const fields=['opportunities','rendered','views','clicks','expired_unobserved','replayed'];
  const sums=prefix=>fields.map(k=>'coalesce(sum('+prefix+k+'),0)::bigint AS '+prefix+k).join(',');
  const totals=total[1].replace('{BASE}',()=>base[1]).replace('{}',sums('')).replace('{}',sums('previous_'));
  const wrap=sql=>'SELECT to_jsonb(q) FROM ('+sql.trim().replace(/;$/,'')+') q';
  return {totals:wrap(totals),genres:wrap(genres[1].replace('{BASE}',()=>base[1])),summary:wrap(candidate)};
}
function buildProbe(report,candidate){
  const q=queries(report,candidate);
  const lines=[
    "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;",
    // Diagnostic budget only; the worker's real 750ms/950ms limits stay intact.
    "SET LOCAL statement_timeout='15s';",
    "SET LOCAL lock_timeout='75ms';",
    "DO $guard$ BEGIN IF current_database()<>'tor_ci' OR current_user<>'tor_app' OR (SELECT count(*) FROM books)<>1000000 THEN RAISE EXCEPTION 'expected disposable million-book catalogue'; END IF; END $guard$;",
    "PREPARE flow_totals(integer,text,text,text,bigint,boolean,boolean,bigint) AS "+q.totals+";",
    "PREPARE flow_genres(integer,text,text,text,bigint,boolean,boolean,bigint) AS "+q.genres+";",
    "PREPARE flow_summary(integer) AS "+q.summary+";"
  ];
  const execute=(arm,days)=>'EXECUTE flow_'+arm+'('+days+(arm==='summary'?'':',NULL,NULL,NULL,NULL,NULL,true,NULL')+');';
  for(const days of [1,90]){
    for(const arm of ['totals','genres','summary']){
      lines.push('\\echo FLOW_SIGNAL_PROBE rows '+days+' '+arm+' 0',execute(arm,days),'\\echo FLOW_SIGNAL_PROBE end');
    }
    for(let i=0;i<3;i++){
      const order=i%2?['summary','genres','totals']:['totals','genres','summary'];
      for(const arm of order){
        lines.push('\\echo FLOW_SIGNAL_PROBE plan '+days+' '+arm+' '+i,
          'EXPLAIN (ANALYZE,BUFFERS,FORMAT JSON,TIMING OFF) '+execute(arm,days),
          '\\echo FLOW_SIGNAL_PROBE end');
      }
    }
  }
  lines.push('ROLLBACK;');
  return lines.join('\n')+'\n';
}

function parseProbe(raw){
  const blocks=new Map();
  let active=null;
  for(const line of raw.split(/\r?\n/)){
    if(line.startsWith('FLOW_SIGNAL_PROBE ')){
      const key=line.slice('FLOW_SIGNAL_PROBE '.length);
      if(key==='end'){assert(active!==null);active=null;}
      else {assert(active===null&&!blocks.has(key));active=key;blocks.set(key,[]);}
    }else if(active!==null){blocks.get(active).push(line);}
  }
  assert(active===null&&blocks.size===24,'missing signal evidence');
  const json=key=>JSON.parse(blocks.get(key).join('\n'));
  const measure=key=>{
    const p=json(key)[0],r=p.Plan;
    return {ms:p['Execution Time'],shared:(r['Shared Hit Blocks']||0)+(r['Shared Read Blocks']||0),
      temp:(r['Temp Read Blocks']||0)+(r['Temp Written Blocks']||0)};
  };
  const median=xs=>[...xs].sort((a,b)=>a-b)[1];
  const output=[];
  for(const days of [1,90]){
    const totals=json('rows '+days+' totals 0'),genres=json('rows '+days+' genres 0');
    delete totals.checked_at_epoch;
    const expected={...totals,...genres},actual=json('rows '+days+' summary 0');
    // Compare every field consumed by the summary type. No row contents in errors.
    assert(Object.keys(actual).length===Object.keys(expected).length+1,'summary projection size');
    assert(Object.keys(expected).every(k=>Object.hasOwn(actual,k)&&JSON.stringify(expected[k])===JSON.stringify(actual[k])),
      'signal summary parity: '+days);
    assert(actual.known_books===actual.books-actual.unknown_books,'known book denominator');
    const old=[],next=[];
    for(let i=0;i<3;i++){
      const a=measure('plan '+days+' totals '+i),b=measure('plan '+days+' genres '+i);
      old.push({ms:a.ms+b.ms,shared:a.shared+b.shared,temp:a.temp+b.temp});
      next.push(measure('plan '+days+' summary '+i));
    }
    const stats=rows=>Object.fromEntries(['ms','shared','temp'].map(k=>[k,median(rows.map(r=>r[k]))]));
    output.push({days,books:actual.books,genres:actual.genres,legacy_two_queries:stats(old),candidate_one_query:stats(next)});
  }
  return output;
}
function probeSignalSummary(){
  assert.equal(process.env.GITHUB_ACTIONS,'true');
  const root=join(__dirname,'../../crates/recommendations/src/repositories/exposure');
  const sql=buildProbe(readFileSync(join(root,'report.rs'),'utf8'),readFileSync(join(root,'signal_summary.sql'),'utf8'));
  const raw=execFileSync('psql',['-XAtq','-h','127.0.0.1','-U','tor_app','-d','tor_ci','-v','ON_ERROR_STOP=1'],{
    input:sql,encoding:'utf8',timeout:330000,maxBuffer:16*1024*1024,
    env:{...process.env,PGPASSWORD:'tor-load-ci-app'}
  });
  const result=parseProbe(raw);
  for(const row of result) console.log('HOME_FLOW_SIGNAL_AB '+JSON.stringify(row));
  console.log('HOME_FLOW_SIGNAL_AB_OK '+JSON.stringify({parity:result.length,plans:18}));
}
module.exports={buildProbe,parseProbe,probeSignalSummary};
if(require.main===module) probeSignalSummary();
