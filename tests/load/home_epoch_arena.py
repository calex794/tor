"""E0 broad vs E1 selective candidate-generation invalidation. Disposable only."""
import concurrent.futures
import json
import os
import re
import select
import statistics
import subprocess
import threading
import time
from pathlib import Path

import home_release_arena as arena

ROOT = Path(os.environ["RUNNER_TEMP"])/"tor-load"/"home-epoch-probe"
APP = arena.APP
BASE = Path("tests/load")
REV = "SELECT revision FROM public.home_rank_probe_epoch WHERE singleton"
# The exact numeric snapshot query copied from #1813, not a title/owner cache.
SNAPSHOT = (BASE/"home_epoch_snapshot.sql").read_text().strip().rstrip(";")
FINGERPRINT = ("SELECT md5(coalesce(string_agg(row_to_json(p)::text,"
               "chr(10) ORDER BY p.id),'')) FROM ("+SNAPSHOT+") p")
ADMIN = "SELECT set_config('tor.editorial_session',repeat('a7',32),true);"
TABLES = {"books":"books", "audiences":"book_recommendation_audiences",
          "campaigns":"editorial_campaigns"}


def require(ok, message):
    arena.require(ok, message)


def emit(label, row):
    print("HOME_EPOCH_"+label, json.dumps(row,sort_keys=True),flush=True)


def revision():
    return int(arena.psql(REV+";"))


def install(arm):
    # Reconfigure only our own diagnostic triggers, preserving all actual
    # installed publication/catalogue/security triggers.
    if arm=="e1":
        arena.psql((BASE/"home_epoch_selective.sql").read_text(),True)
    else:
        sql="BEGIN;\n"
        for key,table in TABLES.items():
            sql+=f"""
DROP TRIGGER IF EXISTS home_rank_probe_{key}_update ON public.{table};
DROP TRIGGER home_rank_probe_{key} ON public.{table};
CREATE TRIGGER home_rank_probe_{key}
AFTER INSERT OR UPDATE OR DELETE OR TRUNCATE ON public.{table}
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_probe_bump();
"""
        arena.psql(sql+"COMMIT;",True)


def cases(arm):
    edits=[
        ("title","UPDATE books SET title=title||' edited' WHERE id=80001;",False,False),
        ("title-batch","UPDATE books SET title=title||' edited' WHERE id BETWEEN 80001 AND 81000;",False,False),
        ("no-op","UPDATE books SET created_at=created_at WHERE id=80001;",False,False),
        ("empty-update","UPDATE books SET title='none' WHERE id=-1;",False,False),
        ("created","UPDATE books SET created_at=created_at+interval '1 second' WHERE id=80001;",True,True),
        ("hold","UPDATE books SET admin_hold=true WHERE id=80001;",True,True),
        ("tier","UPDATE books SET access_level='adult' WHERE id=80001;",True,True),
        ("audience","UPDATE book_recommendation_audiences SET audience='adult' WHERE book_id=4052;",True,True),
        ("audience-no-op","UPDATE book_recommendation_audiences SET audience=audience WHERE book_id=4052;",False,False),
        ("campaign-receipt",ADMIN+"""
            UPDATE editorial_campaigns SET daily_view_target=500,revision=revision+1,updated_at=now()
            WHERE id=(SELECT min(id) FROM editorial_campaigns WHERE book_id=4052 AND slot='home_promo_strip');
        """,False,False),
        ("campaign-priority",ADMIN+"""
            UPDATE editorial_campaigns SET priority=0,revision=revision+1,updated_at=now()
            WHERE id=(SELECT id FROM editorial_campaigns WHERE book_id=4052 AND slot='home_promo_strip'
                      ORDER BY priority DESC,id LIMIT 1);
        """,True,True),
        ("campaign-pause",ADMIN+"""
            UPDATE editorial_campaigns SET status='paused',revision=revision+1,updated_at=now()
            WHERE book_id=4052 AND slot='home_promo_strip' AND status='active';
        """,True,True),
        ("campaign-time-edge",ADMIN+"""
            UPDATE editorial_campaigns SET ends_at=ends_at+interval '1 hour',revision=revision+1,updated_at=now()
            WHERE book_id=4052 AND slot='home_promo_strip' AND status='active';
        """,True,False),
    ]
    baseline=revision()
    evidence=[]
    for label,sql,changed,projection_changed in edits:
        lines=arena.psql("BEGIN ISOLATION LEVEL REPEATABLE READ;\n"
            "SET LOCAL statement_timeout='5s'; SET LOCAL lock_timeout='75ms';\n"
            +"\\echo BEFORE\n"+REV+";\n"+FINGERPRINT+";\n"
            +sql+"\n\\echo AFTER\n"+REV+";\n"+FINGERPRINT+";\nROLLBACK;").splitlines()
        a,b=lines.index("BEFORE"),lines.index("AFTER")
        delta=int(lines[b+1])-int(lines[a+1])
        require(delta==(1 if arm=="e0" or changed else 0),label+": revision delta")
        require((lines[a+2]!=lines[b+2])==projection_changed,label+": numeric snapshot fingerprint")
        require(revision()==baseline,label+": rollback escaped")
        row={"arm":arm,"case":label,"delta":delta,
             "numeric_snapshot_changed":projection_changed,"rollback_preserved":True}
        emit("CASE",row)
        evidence.append(row)
    return evidence


def psql_args():
    return ["psql","-X","-qAt","-v","ON_ERROR_STOP=1","-d",APP]


def lock_probe(arm, holder_relevant, contender_relevant):
    # Separate rows, same global epoch. The holder is known to have
    # executed its update before the contender starts; no timing sleeps.
    def update(book,relevant):
        expr=("created_at=created_at+interval '1 microsecond'" if relevant
              else "title=title||' epoch'")
        return f"UPDATE books SET {expr} WHERE id={book};"

    proc=subprocess.Popen(["stdbuf","-oL",*psql_args()],stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,bufsize=1)
    try:
        proc.stdin.write("BEGIN; SET LOCAL statement_timeout='750ms'; "
                         "SET LOCAL lock_timeout='75ms';\n"
                         +update(80001,holder_relevant)+"\n\\echo HELD\n")
        proc.stdin.flush()
        require(bool(select.select([proc.stdout],[],[],10)[0]),"holder deadline")
        require(proc.stdout.readline().strip()=="HELD","holder failed")
        start=time.monotonic_ns()
        other=subprocess.run(psql_args(),input=
            "SET statement_timeout='750ms'; SET lock_timeout='75ms';\n"
            "\\set ON_ERROR_STOP off\n"+update(80002,contender_relevant)
            +"\n\\echo RESULT :ERROR :SQLSTATE\n",
            text=True,capture_output=True,timeout=10)
        elapsed=(time.monotonic_ns()-start)/1e6
        expected_block=arm=="e0" or (holder_relevant and contender_relevant)
        require(other.returncode==0,"contender process failed")
        actual="RESULT true 55P03" in other.stdout
        require(actual==expected_block and
                (actual or "RESULT false 00000" in other.stdout),"unexpected lock outcome")
        if actual:
            require("home_rank_probe_" in other.stderr,"timeout not attributed to epoch")
        row={"arm":arm,"holder_relevant":holder_relevant,
             "contender_relevant":contender_relevant,"epoch_lock_timeout":actual,
             "elapsed_ms_including_psql":elapsed}
        emit("LOCK",row)
        return row
    finally:
        if proc.poll() is None:
            proc.stdin.write("ROLLBACK;\n\\q\n")
            proc.stdin.flush()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=3)


def client(worker,barrier):
    # Disjoint book IDs isolate the epoch from same-book row contention.
    sql=["SET statement_timeout='750ms';","SET lock_timeout='75ms';",
         r"\set ON_ERROR_STOP off"]
    for i in range(20):
        relevant=i%10==0
        expr=("created_at=created_at+interval '1 microsecond'" if relevant
              else f"title='Epoch probe {worker} sample {i}'")
        sql.extend([f"\\echo BEGIN {i} {int(relevant)}",r"\timing on",
                    f"UPDATE books SET {expr} WHERE id={81001+worker};",
                    r"\timing off",r"\echo RESULT :ERROR :SQLSTATE",r"\echo END"])
    barrier.wait(timeout=10)
    p=subprocess.run(psql_args(),input="\n".join(sql)+"\n",text=True,
                     capture_output=True,timeout=60)
    records=[]
    cur=None
    for line in p.stdout.splitlines():
        if line.startswith("BEGIN "):
            require(cur is None,"nested record")
            _,index,relevant=line.split()
            cur={"index":int(index),"relevant":bool(int(relevant))}
        elif cur is not None and line.startswith("Time: "):
            m=re.match(r"Time:\s+([0-9.]+)\s+ms",line)
            require(m is not None,"unknown psql time")
            cur["ms"]=float(m.group(1))
        elif cur is not None and line.startswith("RESULT "):
            _,error,state=line.split()
            cur.update(error=error=="true",state=state)
        elif line=="END":
            require(cur is not None and "ms" in cur and "error" in cur,"incomplete sample")
            records.append(cur)
            cur=None
    require(p.returncode==0 and len(records)==20 and cur is None,"incomplete writer")
    return records


def measure(arm,workers,round_no):
    before=revision()
    barrier=threading.Barrier(workers+1)
    with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
        futures=[pool.submit(client,i,barrier) for i in range(workers)]
        started=time.monotonic()
        barrier.wait(timeout=10)
        records=[row for f in futures for row in f.result()]
        elapsed=time.monotonic()-started
    ok=[row for row in records if not row["error"]]
    relevant=sum(row["relevant"] for row in ok)
    delta=revision()-before
    require(delta==(len(ok) if arm=="e0" else relevant),"committed epoch delta")
    row={"arm":arm,"round":round_no,"writers":workers,"attempts":len(records),
         "successes":len(ok),"epoch_increments":delta,"relevant_successes":relevant,
         "lock_timeouts":sum(r["state"]=="55P03" for r in records if r["error"]),
         "other_errors":sum(r["state"]!="55P03" for r in records if r["error"]),
         "median_ms":statistics.median(r["ms"] for r in ok) if ok else None,
         "p95_ms":arena.percentile([r["ms"] for r in ok],.95),
         "committed_writes_per_s":len(ok)/elapsed}
    require(row["other_errors"]==0,"unexpected writer error")
    (ROOT/f"writers-{round_no}-{arm}-{workers}.json").write_text(
        json.dumps({"summary":row,"records":records},indent=2)+"\n")
    emit("WRITERS",row)
    return row


def main():
    arena.guard()
    ROOT.mkdir(parents=True,exist_ok=True)
    require(arena.psql("SELECT count(*) FROM books WHERE id BETWEEN 1 AND 100000 "
                       "AND source_identity='ci:load:book:'||id;")=="100000","wrong 100k fixture")
    # The historical arena branch predates the pacing migration. On a
    # checkout without it, install the exact current additive DDL only
    # inside this already guarded disposable fixture.
    has_target=arena.psql("""SELECT EXISTS(
        SELECT 1 FROM information_schema.columns WHERE table_schema='public'
        AND table_name='editorial_campaigns' AND column_name='daily_view_target');""")
    if has_target=="f":
        arena.psql("BEGIN;\n"+(BASE/"home_epoch_pacing_schema.sql").read_text()+"\nCOMMIT;",True)
    else:
        require(has_target=="t","could not inspect pacing schema")
    require(arena.psql("""SELECT count(*) FROM pg_constraint
        WHERE conrelid='public.editorial_campaigns'::regclass
        AND conname='editorial_daily_view_target_check' AND convalidated;""")=="1",
        "missing installed pacing target constraint")
    arena.psql((BASE/"home_epoch_seed.sql").read_text())
    arena.psql("ANALYZE books; ANALYZE editorial_campaigns; ANALYZE book_recommendation_audiences;",True)
    arena.psql("INSERT INTO book_recommendation_audiences(book_id,audience) VALUES(4052,'general') "
               "ON CONFLICT(book_id) DO UPDATE SET audience=excluded.audience;")
    arena.psql((BASE/"home_epoch_broad.sql").read_text(),True)
    require(arena.psql("SELECT has_table_privilege('tor_app','public.home_rank_probe_epoch','SELECT'),"
                       "has_table_privilege('tor_app','public.home_rank_probe_epoch','UPDATE'),"
                       "has_function_privilege('tor_app','public.home_rank_probe_bump()','EXECUTE');")
            =="t|f|f","epoch grants")
    checks=cases("e0")
    locks=[lock_probe("e0",False,False)]
    install("e1")
    checks.extend(cases("e1"))
    locks.extend(lock_probe("e1",a,b) for a,b in
                 ((False,False),(True,False),(True,True)))
    rows=[]
    for round_no,order in ((1,("e0","e1")),(2,("e1","e0"))):
        for arm in order:
            install(arm)
            for workers in (3,12):
                rows.append(measure(arm,workers,round_no))
    require(len(checks)==26 and len(locks)==4 and
            sum(r["attempts"] for r in rows)==1200,"missing evidence")
    (ROOT/"summary.json").write_text(json.dumps({"checks":checks,"locks":locks,"writers":rows},indent=2)+"\n")
    print("HOME_EPOCH_COMPARE_COMPLETE 26 rollback cases; 4 lock probes; 1200 writes",flush=True)


if __name__=="__main__":
    main()
