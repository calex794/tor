'use strict';
// Wall-clock HTTP soak, independent packet encoder and PostgreSQL oracle.
// Two real renders per login, simultaneous slots, per-edition progress,
// mixed engagement, renewal, repeated HTTP and batched evidence.
const fs = require('node:fs');
const {performance} = require('node:perf_hooks');

module.exports = async function soak({assert,base,endpoint,wait,sql,digest,readers,editions,memory,pid}) {
  const count=1024, tabs=2, rounds=60, period=30000, concurrency=12;
  assert.equal(readers.length,count);
  const samples = {open:[],start:[],renew:[],write:[]};
  const claims=[], grants=[], expected = new Map(), progress = new Map();
  let duplicates=0, frames=0, retries=0, waits=0, maxLate=0, backlog=0;
  const cpu = () => fs.readFileSync('/proc/'+pid+'/stat','utf8')
    .split(' ').slice(13,15).map(Number).reduce((a,b)=>a+b);
  const query = message => Number(sql(message));
  const footprint = () => query(`SELECT sum(pg_total_relation_size(oid)) FROM pg_class
    WHERE relnamespace='public'::regnamespace AND relkind='r' AND relname LIKE 'flow_reading_%'`);
  const sizeBefore=footprint(), startLsn=sql('SELECT pg_current_wal_lsn()');
  assert.match(startLsn,/^[0-9A-F]+\/[0-9A-F]+$/);
  async function parallel(items, run) {
    let next=0;
    await Promise.all(Array.from({length:concurrency},async()=>{
      while (next<items.length) { const i=next++; await run(items[i],i); }
    }));
  }
  function diagnose(kind, status, elapsed) {
    // Numeric pressure and fixed stage labels only. No raw statements,
    // cookies, parameters, query plans or reader identities in CI output.
    const activity=sql(`SELECT coalesce(query_id::text,'unknown'),backend_type,CASE
        WHEN query ILIKE '%rec_public_chapter_links%' OR
          (query ILIKE '%rec_public_books%' AND query ILIKE '%chapter_publications%') THEN 'chapter-seed'
        WHEN query ILIKE '%editorial_campaigns%' AND query ILIKE '%rec_materializable_books%' THEN 'editorial-candidates'
        WHEN query ILIKE '%rec_materializable_books%' THEN 'catalogue-summary'
        WHEN query ILIKE '%rec_%' THEN 'recommendations'
        WHEN query ILIKE '%reader_chapter_%' THEN 'reader-progress'
        WHEN query ILIKE '%account_roles%' THEN 'role-authority'
        WHEN query ILIKE '%token_hash%' AND query ILIKE '%sessions%' THEN 'login-authority'
        WHEN query ILIKE '%flow_reading_issue%' THEN 'issuer'
        WHEN query ILIKE '%flow_reading_live%' THEN 'link'
        WHEN query ILIKE '%flow_observation_epochs%' THEN 'epoch'
        WHEN query ILIKE '%chapter_publications%' THEN 'publication'
        WHEN query ILIKE '%reader_free_opened%' THEN 'reader-pin'
        WHEN query ILIKE '%book_chapter_open_daily%' OR query ILIKE '%book_open_readers%' THEN 'reader-count'
        WHEN query ILIKE '%discussion_comments%' THEN 'reader-comments'
        WHEN query ILIKE '%auth_read_free_decision%' THEN 'reader-acl'
        WHEN query ILIKE '%flow_reading_%' THEN 'reading-storage'
        WHEN query ILIKE '%books%' THEN 'catalogue'
        WHEN query ILIKE '%sessions%' THEN 'login'
        ELSE 'other' END,coalesce(wait_event_type,'cpu'),
        floor(extract(epoch FROM (clock_timestamp()-query_start))*1000)::bigint
      FROM pg_stat_activity WHERE usename='tor_app' AND state='active' AND pid<>pg_backend_pid()`,'postgres');
    const pressure=sql(`SELECT backend_type,coalesce(state,'none'),coalesce(wait_event_type,'cpu'),count(*)
      FROM pg_stat_activity WHERE usename='tor_app'
      GROUP BY 1,2,3 ORDER BY 1,2,3`,'postgres');
    const counts=sql(`SELECT count(*),count(*) FILTER(WHERE NOT retired AND
      lease_until_ms>extract(epoch FROM clock_timestamp())*1000)
      FROM flow_observation_epochs`);
    console.log('FLOW_V3_PRESSURE', JSON.stringify({kind,status,elapsed,activity,pressure,counts,
      starts:samples.start.length,opens:samples.open.length,writes:samples.write.length,retries}));
  }
  async function http(tab, kind, body) {
    const started=performance.now();
    const headers={Cookie:tab.cookie,Origin:base,'X-Tor-Observation':'1','X-CSRF-Token':tab.csrf};
    if (body) headers['Content-Type']=kind==='write'?'application/octet-stream':'application/vnd.tor.reading+json';
    const url=body?endpoint:base+'/reader/'+tab.chapter;
    for (let attempt=0;attempt<=3;attempt++) {
      const result=await fetch(url,{headers,method:body?'POST':'GET',body,redirect:'error',
        signal:AbortSignal.timeout(8000)});
      const text=await result.text();
      if (result.status>=400 && (attempt===3 || retries<2)) {
        diagnose(kind,result.status,Math.round(performance.now()-started));
      }
      if ([503,425].includes(result.status) && attempt<3) {
        retries++; await wait(100*(2**attempt)); continue;
      }
      assert.equal(result.status,kind==='write'?204:200,kind+' HTTP '+result.status);
      samples[kind].push(performance.now()-started);
      return text;
    }
  }
  async function grant(tab, command) {
    const reply=JSON.parse(await http(tab,command.action,JSON.stringify(command)));
    const tag=Buffer.from(reply.grant,'base64url');
    assert.equal(tag.length,32);
    const next={tag,issued:reply.issued_at,expires:reply.expires_at};
    grants.push({reader:tab.reader,hash:digest(tag),edition:tab.edition});
    return next;
  }
  for (let i=0;i<count;i++) {
    const r=readers[i];
    for (let j=0;j<tabs;j++) {
      const [chapter,edition]=editions[(2*i+j)%editions.length];
      claims.push({reader:i,tab:j,chapter,edition,csrf:r.csrf,
        cookie:'tor-dev-session='+r.token+'; tor-dev-csrf='+r.csrf});
    }
  }
  await parallel(claims,async tab=>{
    const html=await http(tab,'open');
    const offer=html.match(/<meta name="tor-reading-offer" content="([A-Za-z0-9_-]+)">/)?.[1];
    if (!offer) {
      // Identify whether the trusted open was recorded and whether full
      // reader controls exist. Do not print the response, token or IDs.
      const hash=digest(tab.cookie.split(';')[0].split('=')[1]);
      const pinned=sql(`SELECT EXISTS(SELECT 1 FROM reader_free_opened_editions o
        JOIN sessions s ON s.user_id=o.user_id
        WHERE s.token_hash=decode('${hash}','hex') AND o.chapter_id=${tab.chapter}
          AND o.version_id=${tab.edition})`);
      console.log('FLOW_V3_MISSING_MARKER',JSON.stringify({
        pinned:pinned==='t',fullReader:html.includes('data-free-progress-chapter'),
        readingScript:html.includes('reading=3'),bytes:Buffer.byteLength(html)}));
      diagnose('open-marker',200,0);
    }
    assert.ok(offer,'no verified marker on authenticated reader');
    tab.current=await grant(tab,{action:'start',offer});
  });
  const firstSlot=Math.ceil(Math.max(...claims.map(t=>t.current.issued))/30);
  console.log('FLOW_V3_LIVE_OPEN_OK readers='+count+' tabs='+claims.length);
  const start=Date.now(), cpuStart=cpu();
  for (let round=0;round<rounds;round++) {
    const boundary=start+round*period, slot=Math.floor(boundary/period)-1;
    const valid=slot>=firstSlot;
    await parallel(claims,async(tab,i)=>{
      const due=boundary+Math.floor(i*period/claims.length);
      await wait(Math.max(0,due-Date.now()));
      maxLate=Math.max(maxLate,Date.now()-due);
      if (Date.now()>due+1000) backlog++;
      if (tab.current.expires*1000-Date.now()<105000) {
        const old=tab.current;
        tab.current=await grant(tab,{action:'renew',grant:old.tag.toString('base64url')});
        assert.ok(tab.current.expires>old.expires);
        tab.previous=old;
      }
      const claimSlot=valid?slot:Math.floor(Date.now()/period);
      const key=valid && slot*30<tab.current.issued?tab.previous:tab.current;
      const window=claimSlot-claimSlot%30;
      const bit=valid?1<<(slot%30):0;
      const active=valid && (tab.reader+round+tab.tab)%4===0 ? bit:0;
      const mask=1<<((tab.tab*8+Math.floor(round/8))%16);
      const body=Buffer.alloc(52);
      body[0]=3; key.tag.copy(body,1); body[33]=1;
      body.writeBigUInt64LE(BigInt(window),34);
      body.writeUInt32LE(bit,42); body.writeUInt32LE(active,46); body.writeUInt16LE(mask,50);
      const batch=(round+i)%8===0?Buffer.concat([body,body]):body;
      await http(tab,'write',batch);
      frames+=batch.length/52;
      if ((round+i)%101===0) {
        await http(tab,'write',batch);
        frames+=batch.length/52; duplicates++;
      }
      if (valid) {
        const k=tab.reader+':'+window;
        const row=expected.get(k)||[new Set(),new Set()];
        row[0].add(slot);
        if (active) row[1].add(slot);
        expected.set(k,row);
      }
      const k=tab.reader+':'+tab.edition;
      progress.set(k,(progress.get(k)||0)|mask);
    });
    waits+=query("SELECT count(*) FROM pg_locks WHERE NOT granted");
    if (round%5===4) console.log('FLOW_V3_ROUND',round+1,'acks',samples.write.length,'retries',retries);
  }
  await wait(Math.max(0,start+period*rounds-Date.now()));
  const elapsed=Date.now()-start, cpuTicks=cpu()-cpuStart;
  assert.ok(elapsed>=1800000);
  assert.ok(samples.renew.length>=claims.length*2);
  // Reconcile by grant digest, without looking up usernames or assuming
  // a particular sid. Two tabs of one login must share exactly one parent.
  const values=grants.map(g=>`(${g.reader},decode('${g.hash}','hex'),${g.edition}::bigint)`).join(',');
  const lines=sql(`CREATE TEMP TABLE observed AS
    SELECT o.reader,g.sid,g.edition FROM (VALUES ${values}) o(reader,hash,edition)
      JOIN flow_reading_grants g ON g.digest=o.hash AND g.edition=o.edition;
    SELECT 'audit',count(*),count(DISTINCT sid),count(DISTINCT (reader,sid)) FROM observed;
    CREATE TEMP TABLE ids AS SELECT DISTINCT reader,sid FROM observed;
    SELECT 't',reader,window_slot,foreground,engaged FROM ids JOIN flow_reading_time USING(sid);
    SELECT 'p',reader,edition,segments FROM ids JOIN flow_reading_editions USING(sid);`).split('\n');
  assert.equal(lines.shift(),'audit|'+grants.length+'|'+count+'|'+count);
  let unionSlots=0,activeSlots=0;
  const bitset = slots => [...slots].reduce((mask,slot)=>mask|(1<<(slot%30)),0);
  for (const line of lines) {
    const [kind,reader,window,fg,active]=line.split('|');
    const key=reader+':'+window;
    if (kind==='p') {
      assert.equal(Number(fg),progress.get(key));progress.delete(key);
    } else {
      assert.equal(kind,'t');
      const pair=expected.get(key); assert.ok(pair);
      assert.equal(Number(fg),bitset(pair[0])); assert.equal(Number(active),bitset(pair[1]));
      unionSlots+=pair[0].size;activeSlots+=pair[1].size; expected.delete(key);
    }
  }
  assert.equal(expected.size,0); assert.equal(progress.size,0);
  const latency={};
  for (const [kind,list] of Object.entries(samples)) {
    list.sort((a,b)=>a-b);
    const percentile=q=>Number(list[Math.ceil(q*list.length)-1].toFixed(2));
    latency[kind]={requests:list.length,p50:percentile(.5),p95:percentile(.95),p99:percentile(.99)};
  }
  const clusterWal=query(`SELECT pg_wal_lsn_diff(pg_current_wal_lsn(),'${startLsn}'::pg_lsn)`);
  console.log('FLOW_V3_LIVE_LOAD_OK '+JSON.stringify({books:1000000,readers:count,tabs:claims.length,
    elapsed,latency,frames,duplicates,retries,unionSlots,activeSlots,mismatches:0,
    rssPeakKiB:memory(),cpuTicks,clusterWal,tableGrowth:footprint()-sizeBefore,waits,backlog,maxLate}));
};
