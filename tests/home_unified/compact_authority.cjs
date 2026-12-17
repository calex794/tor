'use strict';
// Same installed view, same read-only RR snapshot, exact old/candidate rows.
// Diagnostic budget is NOT the serving statement timeout.
const assert=require('node:assert/strict');
const {execFileSync}=require('node:child_process');
const {readFileSync}=require('node:fs');
assert.equal(process.env.GITHUB_ACTIONS,'true');
assert.match(process.env.TEST_DATABASE_URL||'',/^postgresql:\/\/tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432\/tor_ci$/);
const candidate=readFileSync('crates/recommendations/src/repositories/exposure/engine/editorial.rs','utf8')
  .match(/"SELECT x\.ordinal FROM unnest[\s\S]*?\) IS NOT TRUE"/)?.[0].slice(1,-1);
assert.ok(candidate,'missing actual candidate SQL');
const original="SELECT x.ordinal FROM unnest($1::bigint[],$2::bigint[],$3::bigint[],"+
  "$4::bigint[],$5::text[]) x(ordinal,campaign_id,revision,book_id,slot) "+
  "WHERE NOT EXISTS (SELECT 1 FROM public.editorial_campaigns c "+
  "JOIN public.rec_materializable_books b ON b.id=c.book_id "+
  "WHERE (c.id,c.revision,c.book_id,c.slot)=(x.campaign_id,x.revision,x.book_id,x.slot) "+
  "AND c.status='active' AND c.starts_at<=to_timestamp($6::bigint::double precision/1000) "+
  "AND c.ends_at>to_timestamp($6::bigint::double precision/1000))";
const setup=[
 "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;",
 "SET LOCAL statement_timeout='15s';",
 "DO $$ BEGIN IF current_database()<>'tor_ci' OR current_user<>'tor_app'",
 "OR current_setting('tor.home_flow_ci',true) IS DISTINCT FROM 'disposable'",
 "OR (SELECT count(*) FROM books)<>1000000",
 "THEN RAISE EXCEPTION 'expected disposable million-book fixture'; END IF; END $$;",
 "SELECT extract(epoch FROM now())::bigint*1000 AS stamp,",
 "(extract(epoch FROM now())::bigint-5*86400)*1000 AS past,",
 "(extract(epoch FROM now())::bigint+2*86400)*1000 AS future \\gset",
 "SELECT array_agg(id ORDER BY id) AS ids,array_agg(revision ORDER BY id) AS revs,",
 "array_agg(book_id ORDER BY id) AS books,array_agg(slot ORDER BY id) AS slots",
 "FROM (SELECT * FROM editorial_campaigns WHERE slot='home_promo_strip' AND status='active' ORDER BY id LIMIT 40) s \\gset",
 ""
].join('\n');
const base=":'ids'::bigint[],:'revs'::bigint[],:'books'::bigint[],:'slots'::text[]";
const first=["(:'ids'::bigint[])[1]","(:'revs'::bigint[])[1]","(:'books'::bigint[])[1]","(:'slots'::text[])[1]"];
const arr=(xs,type)=>"ARRAY["+xs.join(',')+"]::"+type+"[]";
const single=(id,rev,book,slot)=>[arr([id],'bigint'),arr([rev],'bigint'),arr([book],'bigint'),arr([slot],'text')].join(',');
const cases=[
  ['valid40',arr(Array.from({length:40},(_,i)=>i),'bigint')+","+base+",:stamp",[]],
  ['past40',arr(Array.from({length:40},(_,i)=>i),'bigint')+","+base+",:past",Array.from({length:40},(_,i)=>i)],
  ['future40',arr(Array.from({length:40},(_,i)=>i),'bigint')+","+base+",:future",Array.from({length:40},(_,i)=>i)],
  ['valid1',"ARRAY[0]::bigint[],"+single(...first)+",:stamp",[]],
  ['wrong_revision',"ARRAY[0]::bigint[],"+single(first[0],first[1]+"+1",first[2],first[3])+",:stamp",[0]],
  ['wrong_book',"ARRAY[0]::bigint[],"+single(first[0],first[1],first[2]+"+1",first[3])+",:stamp",[0]],
  ['wrong_slot',"ARRAY[0]::bigint[],"+single(first[0],first[1],first[2],"'home_featured'")+",:stamp",[0]],
  ['absent_campaign',"ARRAY[0]::bigint[],"+single("-1",...first.slice(1))+",:stamp",[0]],
  ['repeated_mixed',[
     'ARRAY[0,1,2]::bigint[]',arr([first[0],first[0],first[0]],'bigint'),
     arr([first[1],first[1]+'+1',first[1]],'bigint'),
     arr([first[2],first[2],first[2]],'bigint'),arr([first[3],first[3],first[3]],'text'),':stamp'].join(','),[1]]
];
let script=setup;
for(const mode of ['force_generic_plan','force_custom_plan','auto']){
  script+="SET LOCAL plan_cache_mode='"+mode+"';\n";
  for(const [arm,query] of [['old',original],['new',candidate]])
    script+='PREPARE '+arm+'(bigint[],bigint[],bigint[],bigint[],text[],bigint) AS '+query+';\n';
  for(const [name,args] of cases){
    for(const arm of ['old','new']){
      script+='\\echo CASE '+mode+' '+name+' '+arm+'\nEXECUTE '+arm+'('+args+');\n\\echo END\n';
    }
    if(['valid40','repeated_mixed'].includes(name)){
      for(let rep=0;rep<3;rep++){
        for(const arm of rep%2?['new','old']:['old','new']){
          script+='\\echo PLAN '+mode+' '+name+' '+arm+'\nEXPLAIN (ANALYZE,BUFFERS,FORMAT JSON) EXECUTE '+arm+'('+args+');\n\\echo END\n';
        }
      }
    }
  }
  script+='DEALLOCATE ALL;\n';
}
script+='ROLLBACK;\n';
const result=execFileSync('psql',['-XAtq','-v','ON_ERROR_STOP=1',process.env.TEST_DATABASE_URL],{input:script,encoding:'utf8',timeout:180000,maxBuffer:16*1024*1024});
const expected=Object.fromEntries(cases.map(([name,,rows])=>[name,rows]));
let checks=0;const plans={};
for(const m of result.matchAll(/^(CASE|PLAN) (\S+) (\S+) (\S+)\r?\n([\s\S]*?)^END$/gm)){
  const [,kind,mode,name,arm,body]=m;
  if(kind==='CASE'){
    const rows=body.trim()?body.trim().split(/\s+/).map(Number).sort((a,b)=>a-b):[];
    assert.deepEqual(rows,expected[name],mode+' '+name+' '+arm);checks++;
  }else{
    const p=JSON.parse(body)[0],key=mode+' '+name+' '+arm;
    (plans[key]||=[]).push({ms:p['Execution Time'],hits:p.Plan['Shared Hit Blocks'],reads:p.Plan['Shared Read Blocks']});
  }
}
assert.equal(checks,54);
assert.equal(Object.keys(plans).length,12);
assert.ok(Object.values(plans).every(x=>x.length===3));
console.log('HOME_FLOW_PLACEMENT_PARITY '+JSON.stringify({checks,plans}));
