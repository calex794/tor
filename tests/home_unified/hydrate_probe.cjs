'use strict';
// A/B exact previous SQL and the proposed runtime query on the existing
// disposable million-book catalogue. No SQL or row contents are logged.
const {execFileSync}=require('node:child_process');
const {readFileSync}=require('node:fs');
const {join}=require('node:path');
const assert=require('node:assert/strict');

// EXPLAIN reports inclusive buffer totals. Attribute a node's own blocks
// by subtracting its immediate children, and keep only fixed schema labels.
// These are buffer accesses (including repeated hits), not distinct pages.
function planHotspots(root){
  const relations=new Set(['books','rec_materializable_books','editorial_campaigns',
    'users','sessions','user_level_grants','reader_book_positions',
    'reader_chapter_starts','reader_chapter_completions','rec_book_preferences',
    'rec_topic_preferences','chapters','chapter_publications','chapter_versions',
    'book_metadata']);
  const types=new Set(['Seq Scan','Index Scan','Index Only Scan','Bitmap Heap Scan',
    'Bitmap Index Scan','Nested Loop','Hash Join','Merge Join','Hash','Sort',
    'Incremental Sort','Aggregate','Unique','Limit','Result','Subquery Scan',
    'CTE Scan','Function Scan','ProjectSet','Materialize','Memoize','Append',
    'Gather','Gather Merge','BitmapAnd','BitmapOr']);
  const inclusive=node=>(node['Shared Hit Blocks']||0)+(node['Shared Read Blocks']||0);
  const groups=new Map();
  let unaccounted=0;
  function walk(node){
    const children=node.Plans||[];
    const own=inclusive(node)-children.reduce((sum,c)=>sum+inclusive(c),0);
    if(own<0) unaccounted+=-own;
    const type=types.has(node['Node Type'])?node['Node Type']:'other';
    const relation=relations.has(node['Relation Name'])?node['Relation Name']:'other';
    if(own>0){
      const key=type+' / '+relation;
      const group=groups.get(key)||{node:type,relation,blocks:0,loops:0};
      group.blocks+=own;
      group.loops+=node['Actual Loops']||0;
      groups.set(key,group);
    }
    for(const child of children) walk(child);
  }
  walk(root);
  return {negative_attribution:unaccounted,top:[...groups.values()]
    .sort((a,b)=>b.blocks-a.blocks||a.node.localeCompare(b.node)||a.relation.localeCompare(b.relation))
    .slice(0,6)};
}

function probeHydration(){
  assert.equal(process.env.GITHUB_ACTIONS,'true');
  const old=readFileSync(join(__dirname,'hydrate_reference.sql'),'utf8').trim();
  const next=readFileSync(join(__dirname,'../../crates/ads/src/repositories/editorial/home_rank/hydrate.sql'),'utf8').trim();
  const range=(start,count)=>Array.from({length:count},(_,i)=>start+i);
  const empty="ARRAY[]::text[]";
  const member=":probe_actor,sha256(convert_to(lpad('1',43,'0'),'UTF8'))";
  const guest="NULL::bigint,NULL::bytea";
  const invalid=":probe_actor,decode(repeat('ff',32),'hex')";
  const withoutTopics=":probe_without_topics,sha256(convert_to(repeat('0',43),'UTF8'))";
  const excludedTopics=":probe_excluded_topics,sha256(convert_to(lpad('129',43,'0'),'UTF8'))";
  const cases=[
    ['mixed64',guest,range(1,64),false],
    ['mixed512',guest,[...range(1,256),...range(999745,256)],false],
    ['organic512',guest,range(100001,512),false],
    ['member512',member,[...range(1,256),...range(4001,256)],true],
    ['member_duplicates',member,[1,1,2,2,3,97,1000000,1000001],true],
    ['invalid_session',invalid,range(1,64),true],
    ['empty',guest,[],false],
    ['no_topic_row',withoutTopics,range(1,64),false],
    ['excluded_topics',excludedTopics,range(1,64),false],
  ];
  const args=([,actor,ids,weighted])=>actor+",ARRAY["+ids.join(',')+"]::bigint[],"+
    (weighted?"ARRAY['g1']::text[],ARRAY['common','t1']::text[],ARRAY['f1']::text[]":[empty,empty,empty].join(','));
  const arms=['legacy','candidate'];
  const modes=['auto','force_generic_plan','force_custom_plan'];
  let sql=[
    "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;",
    "SET LOCAL statement_timeout='750ms';",
    "SET LOCAL lock_timeout='75ms';",
    "DO $guard$ BEGIN",
    " IF current_database()<>'tor_ci' OR current_user<>'tor_app'",
    "    OR (SELECT count(*) FROM books)<>1000000 THEN",
    "   RAISE EXCEPTION 'expected disposable million-book fixture';",
    " END IF; END $guard$;",
    "SELECT id AS probe_actor FROM users WHERE email_normalized='unified1@example.invalid'",
    "\\gset",
    "SELECT id AS probe_without_topics FROM users WHERE email_normalized='unified0@example.invalid'",
    "\\gset",
    "SELECT id AS probe_excluded_topics FROM users WHERE email_normalized='unified129@example.invalid'",
    "\\gset",
    ""
  ].join('\n');
  const queries={legacy:old,candidate:next};
  const echo=(label)=>"\\echo HYDRATE_PROBE "+label+"\n";
  const execute=(arm,c)=>"EXECUTE home_"+arm+"("+args(c)+");\n";
  for(const mode of modes){
    sql+="SET LOCAL plan_cache_mode='"+mode+"';\n";
    for(const arm of arms){
      sql+="PREPARE home_"+arm+"(bigint,bytea,bigint[],text[],text[],text[]) AS\n"+queries[arm]+";\n";
    }
    for(const c of cases){
      const label=mode+" "+c[0];
      // Warm both statements under the same plan mode. The automatic mode
      // can switch to a generic plan; do not assume that it does.
      sql+="\\o /dev/null\n";
      for(let repeat=0;repeat<6;repeat++){
        for(const arm of repeat%2?[...arms].reverse():arms) sql+=execute(arm,c);
      }
      sql+="\\o\n";
      for(const arm of arms){
        sql+=echo("rows "+label+" "+arm+" 0")+execute(arm,c)+echo("end");
      }
      for(let repeat=0;repeat<5;repeat++){
        for(const arm of repeat%2?[...arms].reverse():arms){
          sql+=echo("plan "+label+" "+arm+" "+repeat);
          sql+="EXPLAIN (ANALYZE,BUFFERS,FORMAT JSON,TIMING OFF) "+execute(arm,c);
          sql+=echo("end");
        }
      }
    }
    sql+="DEALLOCATE home_legacy;\nDEALLOCATE home_candidate;\n";
  }
  sql+="ROLLBACK;\n";
  const raw=execFileSync('psql',['-XAtq','-h','127.0.0.1','-U','tor_app','-d','tor_ci',
    '-v','ON_ERROR_STOP=1','-P','null=<NULL>'],{
      input:sql,encoding:'utf8',timeout:120000,maxBuffer:32*1024*1024,
      env:{...process.env,PGPASSWORD:'tor-load-ci-app'},
    });
  const blocks=new Map();
  let active=null;
  for(const line of raw.split(/\r?\n/)){
    if(line.startsWith('HYDRATE_PROBE ')){
      const key=line.slice('HYDRATE_PROBE '.length);
      if(key==='end'){
        assert(active!==null);
        active=null;
      }else{
        assert(active===null && !blocks.has(key));
        active=key;
        blocks.set(key,[]);
      }
    }else if(active!==null){
      blocks.get(active).push(line);
    }
  }
  assert.equal(active,null);
  assert.equal(blocks.size,modes.length*cases.length*arms.length*6);
  const median=values=>[...values].sort((a,b)=>a-b)[Math.floor(values.length/2)];
  const measure=(key)=>{
    const rows=[],roots=[];
    for(let i=0;i<5;i++){
      const plan=JSON.parse(blocks.get('plan '+key+' '+i).join('\n'))[0];
      const root=plan.Plan;
      roots.push(root);
      rows.push({execution_ms:plan['Execution Time'],planning_ms:plan['Planning Time'],
        shared_blocks:(root['Shared Hit Blocks']||0)+(root['Shared Read Blocks']||0),
        temp_blocks:(root['Temp Read Blocks']||0)+(root['Temp Written Blocks']||0)});
    }
    const middle=rows.map((r,i)=>({i,blocks:r.shared_blocks}))
      .sort((a,b)=>a.blocks-b.blocks||a.i-b.i)[2].i;
    return {...Object.fromEntries(Object.keys(rows[0]).map(k=>[k,median(rows.map(r=>r[k]))])),
      hotspots:planHotspots(roots[middle])};
  };
  let parity=0;
  for(const mode of modes){
    for(const c of cases){
      const label=mode+' '+c[0];
      const a=blocks.get('rows '+label+' legacy 0').sort();
      const b=blocks.get('rows '+label+' candidate 0').sort();
      assert.equal(a.length,b.length,'hydrate row count: '+label);
      assert(a.every((row,i)=>row===b[i]),'hydrate all-field parity: '+label);
      if(c[0]==='excluded_topics'||c[0]==='no_topic_row'){
        const ids=new Set(a.map(row=>Number(row.split('|',1)[0])));
        assert(ids.has(4),'probe must retain a known allowed book');
        for(const id of [2,3,6]){
          assert.equal(ids.has(id),c[0]==='no_topic_row','non-vacuous topic exclusion');
        }
      }
      parity++;
      console.log('HOME_HYDRATE_AB '+JSON.stringify({mode,fixture:c[0],rows:a.length,
        legacy:measure(label+' legacy'),candidate:measure(label+' candidate')}));
    }
  }
  console.log('HOME_HYDRATE_AB_OK '+JSON.stringify({parity,plans:parity*10}));
}

module.exports={probeHydration,planHotspots};
if(require.main===module) probeHydration();
