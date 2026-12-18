'use strict';
// Numeric-only diagnostic parsing; retain missing measurements as unknown.

function percentile(values, p) {
    if (!values.length) return null;
    const sorted = [...values].sort((a,b)=>a-b);
    return Math.ceil(sorted[Math.ceil(sorted.length*p)-1]);
}

function parseDiagnostics(log, begin, end) {
    const pool = [];
    const phases = {};
    let reports = 0, overflow = 0, empty = 0;
    const personalization = {guest:0,member:0,failed:0};
    const stages = new Set(['policy','live_hint','viewer','interests','cards',
        'priority','featured','completion','render']);
    const outcomes = new Set(['ok','empty','unavailable','timeout','cancelled','skipped']);
    for (const line of log.split(/\r?\n/)) {
        if (line.startsWith('TOR_HOME_POOL_SAMPLE ')) {
            const m = line.match(/^TOR_HOME_POOL_SAMPLE epoch_ms=(\d+) status=(\d+) http_us=(\d+) queries=(\d+) acquires=(\d+) acquire_total_us=(\d+) acquire_max_us=(\d+)$/);
            if (!m) throw Error('malformed HOME pool sample');
            const [epoch, status, http, queries, acquires, total, max] = m.slice(1).map(Number);
            if (epoch < begin || epoch > end) continue;
            if (max > total || (!acquires && (total || max))) throw Error('inconsistent HOME pool sample');
            pool.push({status,http,queries,acquires,total,max});
        } else if (line.startsWith('TOR_HOME_PHASE_SAMPLE ')) {
            const m = line.match(/^TOR_HOME_PHASE_SAMPLE epoch_ms=(\d+) status=(\d+) overflow=(\d+) phases=(.*)$/);
            if (!m) throw Error('malformed HOME phase sample');
            const [epoch,status,lost] = m.slice(1,4).map(Number);
            if (epoch < begin || epoch > end) continue;
            reports++;
            overflow += lost;
            if (!m[4]) { empty++; personalization.failed++; continue; }
            const events = m[4].split(',');
            if (events.length > 24) throw Error('oversized HOME phase sample');
            const reportStages = {};
            for (const event of events) {
                const [stage,outcome,duration,...extra] = event.split(':');
                if (extra.length || !stages.has(stage) || !outcomes.has(outcome) ||
                    !/^\d+$/.test(duration || '')) throw Error('invalid HOME phase');
                const bucket = phases[stage] ||= {};
                (bucket[outcome] ||= []).push(Number(duration));
                (reportStages[stage] ||= []).push(outcome);
            }
            const once = (stage,outcome)=>reportStages[stage]?.length===1 && reportStages[stage][0]===outcome;
            const complete = status===200 && lost===0 && once('cards','ok') && once('priority','ok');
            if(complete && once('viewer','ok') && once('interests','ok')) personalization.member++;
            else if(complete && once('viewer','skipped') && once('interests','skipped')) personalization.guest++;
            else personalization.failed++;
        }
    }
    const positive = pool.filter(p=>p.acquires>0);
    const checkout = {
        reports:pool.length,
        samples:positive.length,
        per_request_p95_us:percentile(positive.map(p=>p.total),.95),
        max_checkout_p95_us:percentile(positive.map(p=>p.max),.95),
        queries_p50:percentile(pool.map(p=>p.queries),.50),
        queries_p95:percentile(pool.map(p=>p.queries),.95),
        acquires_p95:percentile(pool.map(p=>p.acquires),.95),
    };
    const by_stage = Object.fromEntries(Object.entries(phases).map(([stage,bucket])=>[
        stage,Object.fromEntries(Object.entries(bucket).map(([outcome,times])=>[
            outcome,{count:times.length,p95_us:percentile(times,.95)}
        ]))
    ]));
    return {checkout,phase_samples:{reports,overflow,empty,by_stage,personalization},refresh:parseRefresh(log,begin,end),routes:parseRoutes(log,begin,end),flow_signals:parseSignals(log,begin,end)};
}

function newCohort() {
    return {complete:0,incomplete:0,duplicate:0,forbidden:0,error:0,dropped:0,
        dropped_scheduler:0,dropped_capacity:0,samples:[],complete_samples:[]};
}

function cohortSummary(cohort, wall) {
    const {samples,complete_samples,...counts} = cohort;
    const offered = ['complete','incomplete','duplicate','forbidden','error','dropped']
        .reduce((sum,key)=>sum+counts[key],0);
    return {...counts,offered,
        complete_per_second:+(counts.complete/wall).toFixed(1),
        p95_ms:percentile(samples,.95),
        complete_p95_ms:percentile(complete_samples,.95)};
}

// pg_stat_statements covers the whole application role, including workers.
// Negative deltas can indicate entry eviction/reset; never present them as zero.
function statementDelta(before, after) {
    const fields=['calls','exec_ms','hits','reads','temp_read','temp_written'];
    const groups={};
    let valid=true;
    for(const group of new Set([...Object.keys(before),...Object.keys(after)])){
        const values={};
        for(const field of fields){
            const a=before[group]?.[field] ?? 0;
            const b=after[group]?.[field] ?? 0;
            if(!Number.isFinite(a)||!Number.isFinite(b)||a<0||b<0) throw Error('invalid statement metric');
            const diff=b-a;
            if(diff<0) valid=false;
            values[field]=Math.round(diff*1000)/1000;
        }
        groups[group]=values;
    }
    return {valid,groups};
}

// Detached refreshes do not inherit HTTP task-local SQLx samples. Count
// completed attempts by route; keep failures and boundary overlap explicit.
function parseRefresh(log, begin, end) {
    const attempts=[];
    const pattern=/^TOR_HOME_REFRESH_SAMPLE epoch_ms=(\d+) route=(unknown|full|delta) rows=(\d+) stage=(checkout|setup|capture|commit|build|done) success=(true|false) checkout_us=(\d+) setup_us=(\d+) capture_us=(\d+) commit_us=(\d+) build_us=(\d+) total_us=(\d+)$/;
    for(const line of log.split(/\r?\n/)){
        if(!line.startsWith('TOR_HOME_REFRESH_SAMPLE ')) continue;
        const m=line.match(pattern);
        if(!m) throw Error('malformed refresh sample');
        const epoch_ms=Number(m[1]);
        if(epoch_ms<begin||epoch_ms>end) continue;
        const [checkout_us,setup_us,capture_us,commit_us,build_us,total_us]=m.slice(6).map(Number);
        const row={route:m[2],rows:Number(m[3]),stage:m[4],success:m[5]==='true',
            checkout_us,setup_us,capture_us,commit_us,build_us,total_us,
            overlaps_start:epoch_ms-total_us/1000<begin};
        if(row.success&&(row.stage!=='done'||row.route==='unknown')) throw Error('invalid refresh success');
        if(attempts.length>=64) throw Error('refresh sample bound exceeded');
        attempts.push(row);
    }
    return {attempts,full:attempts.filter(a=>a.route==='full'&&a.success).length,
        delta:attempts.filter(a=>a.route==='delta'&&a.success).length,
        failed:attempts.filter(a=>!a.success).length};
}

// Rare-path samples include cancellations that never reach pg_stat_statements.
function parseRoutes(log,begin,end) {
    const groups={};
    const pattern=/^TOR_HOME_ROUTE_SAMPLE epoch_ms=(\d+) route=(stale_retry|reference) outcome=(hit|miss|ok|error|cancelled) elapsed_us=(\d+)$/;
    let count=0;
    for(const line of log.split(/\r?\n/)){
        if(!line.startsWith('TOR_HOME_ROUTE_SAMPLE ')) continue;
        const m=line.match(pattern);
        if(!m) throw Error('malformed exceptional route sample');
        const epoch=Number(m[1]);
        if(epoch<begin||epoch>end) continue;
        if(++count>25000) throw Error('exceptional route sample bound exceeded');
        const [, , route,outcome,duration]=m;
        if((route==='reference'&&['hit','miss'].includes(outcome))||
            (route==='stale_retry'&&outcome==='ok')) throw Error('invalid route outcome');
        const group=groups[route] ||= {};
        (group[outcome] ||= []).push(Number(duration));
    }
    return Object.fromEntries(Object.entries(groups).map(([route,outcomes])=>[
        route,Object.fromEntries(Object.entries(outcomes).map(([outcome,times])=>[
            outcome,{count:times.length,p95_us:percentile(times,.95)}
        ]))
    ]));
}

// Real periodic worker result, separate from successful SQL statement counters.
function parseSignals(log,begin,end){
    const events=[];
    const pattern=/^TOR_FLOW_SIGNAL_SUMMARY epoch_ms=(\d+) days=(1|7|30|90) outcome=(ok|error|timeout) elapsed_us=(\d+)$/;
    for(const line of log.split(/\r?\n/)){
        if(!line.startsWith('TOR_FLOW_SIGNAL_SUMMARY ')) continue;
        const m=line.match(pattern);
        if(!m) throw Error('invalid FLOW signal sample');
        const epoch_ms=Number(m[1]),elapsed_us=Number(m[4]);
        if(epoch_ms<begin||epoch_ms>end) continue;
        if(events.length>=64) throw Error('FLOW signal sample bound exceeded');
        events.push({days:Number(m[2]),outcome:m[3],elapsed_us,
            overlaps_start:epoch_ms-elapsed_us/1000<begin});
    }
    return events;
}

function selfTest() {
    const pool=(epoch,acquires,total,max)=>`TOR_HOME_POOL_SAMPLE epoch_ms=${epoch} status=200 http_us=700 queries=4 acquires=${acquires} acquire_total_us=${total} acquire_max_us=${max}`;
    const log=[
        'TOR_PERF02_POOL_SAMPLE epoch_ms=100 status=200 http_us=100 queries=1 acquires=1 acquire_total_us=9 acquire_max_us=9',
        pool(99,1,999,999),pool(100,2,300,200),pool(101,0,0,0),pool(102,1,500,500),pool(103,1,999,999),
        'TOR_HOME_PHASE_SAMPLE epoch_ms=100 status=200 overflow=0 phases=policy:ok:40,cards:cancelled:200,priority:timeout:250',
        'TOR_HOME_PHASE_SAMPLE epoch_ms=101 status=200 overflow=0 phases=',
        'TOR_HOME_PHASE_SAMPLE epoch_ms=102 status=200 overflow=0 phases=cards:ok:90',
    ].join('\n');
    const r=parseDiagnostics(log,100,102);
    const check=(ok)=>{if(!ok) throw Error('HOME diagnostics self-test failed');};
    check(r.checkout.reports===3 && r.checkout.samples===2);
    check(r.checkout.per_request_p95_us===500 && r.checkout.queries_p95===4);
    check(r.phase_samples.reports===3 && r.phase_samples.empty===1);
    check(r.phase_samples.by_stage.cards.cancelled.count===1);
    const completePhases=(viewer,interests)=>'viewer:'+viewer+':10,interests:'+interests+':10,cards:ok:50,priority:ok:80';
    const full=parseDiagnostics([
        'TOR_HOME_PHASE_SAMPLE epoch_ms=100 status=200 overflow=0 phases='+completePhases('ok','ok'),
        'TOR_HOME_PHASE_SAMPLE epoch_ms=101 status=200 overflow=0 phases='+completePhases('skipped','skipped'),
        'TOR_HOME_PHASE_SAMPLE epoch_ms=102 status=200 overflow=0 phases='+completePhases('ok','timeout'),
        'TOR_HOME_PHASE_SAMPLE epoch_ms=102 status=200 overflow=0 phases='+completePhases('ok','ok')+',interests:ok:20'
    ].join('\n'),100,102);
    check(full.phase_samples.personalization.member===1 && full.phase_samples.personalization.guest===1 && full.phase_samples.personalization.failed===2);
    check(r.phase_samples.by_stage.priority.timeout.p95_us===250);
    check(parseDiagnostics('',100,102).checkout.per_request_p95_us===null);
    let rejected=false;
    try{parseDiagnostics(pool(100,0,1,1),100,102);}catch{rejected=true;}
    check(rejected);
    const d=statementDelta({hint:{calls:1,exec_ms:0.1}},{hint:{calls:4,exec_ms:1.9},other:{calls:2}});
    check(d.valid && d.groups.hint.calls===3 && d.groups.hint.exec_ms===1.8);
    check(d.groups.other.calls===2 && !statementDelta({hint:{calls:5}},{hint:{calls:1}}).valid);
    const refresh=parseRefresh([
        'TOR_HOME_REFRESH_SAMPLE epoch_ms=101 route=delta rows=128 stage=done success=true checkout_us=30 setup_us=40 capture_us=500 commit_us=10 build_us=100 total_us=700',
        'TOR_HOME_REFRESH_SAMPLE epoch_ms=102 route=unknown rows=0 stage=checkout success=false checkout_us=0 setup_us=0 capture_us=0 commit_us=0 build_us=0 total_us=3000'
    ].join('\n'),100,102);
    check(refresh.delta===1 && refresh.failed===1 && refresh.full===0);
    check(refresh.attempts[1].overlaps_start && refresh.attempts[0].rows===128);
    const routes=parseRoutes([
        'TOR_HOME_ROUTE_SAMPLE epoch_ms=100 route=stale_retry outcome=hit elapsed_us=12000',
        'TOR_HOME_ROUTE_SAMPLE epoch_ms=101 route=reference outcome=cancelled elapsed_us=200000',
        'TOR_HOME_ROUTE_SAMPLE epoch_ms=102 route=reference outcome=ok elapsed_us=12000',
        'TOR_HOME_ROUTE_SAMPLE epoch_ms=103 route=reference outcome=error elapsed_us=700000'
    ].join('\n'),100,102);
    check(routes.stale_retry.hit.count===1 && routes.reference.cancelled.p95_us===200000);
    check(routes.reference.ok.count===1 && routes.reference.error===undefined);
    const signals=parseSignals([
        'TOR_FLOW_SIGNAL_SUMMARY epoch_ms=100 days=7 outcome=ok elapsed_us=10000',
        'TOR_FLOW_SIGNAL_SUMMARY epoch_ms=101 days=90 outcome=timeout elapsed_us=951000',
        'TOR_FLOW_SIGNAL_SUMMARY epoch_ms=103 days=1 outcome=error elapsed_us=1000'
    ].join('\n'),100,102);
    check(signals.length===2 && signals[0].days===7 && signals[0].overlaps_start);
    check(signals[1].outcome==='timeout' && signals[1].elapsed_us===951000);
    const c=newCohort();
    c.complete=1;c.incomplete=1;c.dropped=1;c.dropped_capacity=1;
    c.samples.push(10,100);c.complete_samples.push(10);
    const summary=cohortSummary(c,1);
    check(summary.offered===3 && summary.complete_p95_ms===10 && summary.p95_ms===100);
}

module.exports={percentile,parseDiagnostics,newCohort,cohortSummary,statementDelta,selfTest};
if(require.main===module) {selfTest();console.log('HOME_DIAGNOSTICS_SELF_TEST_OK');}
