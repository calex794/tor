"""HOME-PERF-03. Isolated PostgreSQL comparison, never production.

R0 exact original release SQL; R3 ordered live authority; R4 bounded exact
prefix and R5 book-first authority. Retain every measured failure.
"""
import concurrent.futures
import json
import os
import re
import statistics
import subprocess
import threading
import time
from pathlib import Path

ROOT = Path(os.environ["RUNNER_TEMP"])/"tor-load"/"home-release-probe"
MANIFEST = json.loads(Path("tests/load/home_release_queries.json").read_text())
QUERIES = MANIFEST["variants"]
APP = os.environ["TEST_DATABASE_URL"]
OWNER = os.environ["MIGRATOR_URL"]


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def psql(sql, owner=False):
    result = subprocess.run(
        ["psql","-X","-qAt","-v","ON_ERROR_STOP=1",
         "-d",OWNER if owner else APP],
        input=sql,text=True,capture_output=True,timeout=240,
        env={**os.environ,"LC_ALL":"C","PGCONNECT_TIMEOUT":"5"})
    require(result.returncode==0,result.stderr[-1600:])
    return result.stdout.strip()


def save(name, value):
    (ROOT/name).write_text(json.dumps(value,indent=2)+"\n")


def guard():
    expected = {"GITHUB_ACTIONS":"true","GITHUB_EVENT_NAME":"pull_request",
                "GITHUB_REPOSITORY":"calex794/tor","GITHUB_HEAD_REF":"i/tor-home-release-arena-01",
                "PGHOST":"127.0.0.1","PGUSER":"postgres","PGDATABASE":"postgres",
                "PGPASSWORD":"tor-load-ci-superuser",
                "TEST_DATABASE_URL":"postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci",
                "MIGRATOR_URL":"postgresql://tor_migrator:tor-load-ci-migrate@127.0.0.1:5432/tor_ci"}
    require(all(os.environ.get(k)==v for k,v in expected.items()),"refusing non-isolated probe")
    require(os.environ.get("PGPORT","5432")=="5432","wrong port")
    require(psql("SELECT current_database(),current_user;")=="tor_ci|tor_app","wrong DB/role")
    require(psql("SELECT current_database(),current_user;",True)=="tor_ci|tor_migrator","wrong owner")
    source = Path(MANIFEST["source_path"]).read_text()
    require(QUERIES["r0"] in source,"baseline source changed")


def seed(first,last,hot=False):
    # Synthetic first-release facts are inserted explicitly, not mistaken
    # for real publication-workflow acceptance or notification delivery.
    require(1<=first<=last<=303000,"bad fixture range")
    book = "10001" if hot else "10001+((g-1)%30000)"
    ordinal = "100001+g" if hot else "10001+((g-1)/30000)"
    # Ties within each block of 10 books; hot events are later than the
    # dense fixture so R2 must traverse duplicates and not stop early.
    stamp = ("now()-interval '1 minute' + (g-300000)*interval '1 millisecond'"
             if hot else "now()-interval '2 days' + ((g-1)/10)*interval '1 second'")
    sql = f"""
BEGIN;
SET LOCAL statement_timeout='180s';
INSERT INTO chapters(id,book_id,chapter_no,title,visibility,access_level,price_amount)
SELECT 10000000+g,{book},{ordinal},'Release probe','public','free',0
FROM generate_series({first},{last}) g;
INSERT INTO chapter_versions(id,chapter_id,version_no,body_markdown)
SELECT 20000000+g,10000000+g,1,'Isolated first release' FROM generate_series({first},{last}) g;
INSERT INTO chapter_publications(chapter_id,version_id)
SELECT 10000000+g,20000000+g FROM generate_series({first},{last}) g;
INSERT INTO chapter_first_release_events(chapter_id,version_id,creator_user_id,created_at)
SELECT 10000000+g,20000000+g,u.id,{stamp}
FROM generate_series({first},{last}) g CROSS JOIN users u
WHERE u.email_normalized='home-release-probe@example.invalid';
COMMIT;
ANALYZE chapters;
ANALYZE chapter_versions;
ANALYZE chapter_publications;
ANALYZE chapter_first_release_events;
ANALYZE tor_home_release_probe.facts;
"""
    started=time.monotonic()
    psql(sql,True)
    require(psql("SELECT count(*) FROM tor_home_release_probe.facts WHERE chapter_id>=10000001;")==str(last),
            "projected count mismatch")
    # Exact fact parity, not merely row-count equality.
    require(psql("""SELECT count(*) FROM (
 (SELECT e.chapter_id,c.book_id,e.created_at
  FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id
  EXCEPT SELECT chapter_id,book_id,released_at FROM tor_home_release_probe.facts)
 UNION ALL
 (SELECT chapter_id,book_id,released_at FROM tor_home_release_probe.facts
  EXCEPT SELECT e.chapter_id,c.book_id,e.created_at
  FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id)
) missing;""")=="0","projection mismatch")
    return (time.monotonic()-started)*1000


def fetch(variant, cap=12):
    return psql("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;\n"
                "SET LOCAL statement_timeout='15s';\n"
                f"PREPARE shelf(bigint) AS {QUERIES[variant]};\nEXECUTE shelf({cap});\nCOMMIT;").splitlines()


def parity(cap=12):
    expected=fetch("r0",cap)
    require(len(expected)<=cap and len({row.split("|")[0] for row in expected})==len(expected),
            "bad reference shape")
    for v in QUERIES:
        if v == "r0":
            continue
        require(fetch(v,cap)==expected,f"{v} ordered mismatch")
    return expected


def authority():
    baseline=parity(24)
    require(len(baseline)==24,"not enough release books")
    top=int(baseline[0].split("|")[0])
    # Live book hold removes the card and must fill the next valid card.
    psql(f"UPDATE books SET admin_hold=true WHERE id={top};",True)
    after=parity(24)
    require(len(after)==24 and str(top) not in [r.split("|")[0] for r in after],"held book leaked")
    psql(f"UPDATE books SET admin_hold=false WHERE id={top};",True)
    require(parity(24)==baseline,"restored book lost")
    # Invalidate the latest chapter of a multi-release book; prior release
    # of the same book remains eligible, with its original ordering.
    chapter=int(psql(f"""SELECT f.chapter_id FROM tor_home_release_probe.facts f
    WHERE f.book_id={top} ORDER BY f.released_at DESC,f.chapter_id DESC LIMIT 1;"""))
    psql(f"UPDATE chapters SET admin_hold=true WHERE id={chapter};",True)
    parity(24)
    psql(f"UPDATE chapters SET admin_hold=false WHERE id={chapter};",True)
    require(parity(24)==baseline,"chapter restore mismatch")
    psql(f"UPDATE chapters SET reader_released_at=now()+interval '1 hour' WHERE id={chapter};",True)
    parity(24)
    psql(f"UPDATE chapters SET reader_released_at=NULL WHERE id={chapter};",True)
    require(parity(24)==baseline,"scheduled restore mismatch")
    # Change current immutable edition without changing first release date.
    version=int(psql(f"SELECT version_id FROM chapter_publications WHERE chapter_id={chapter};"))
    new=version+10000000
    psql(f"""BEGIN;
INSERT INTO chapter_versions(id,chapter_id,version_no,body_markdown)
VALUES({new},{chapter},2,'Revised isolated chapter');
UPDATE chapter_publications SET version_id={new} WHERE chapter_id={chapter};
COMMIT;""",True)
    require(parity(24)==baseline,"editing reordered first release")
    psql(f"UPDATE chapter_publications SET version_id={version} WHERE chapter_id={chapter};",True)
    # No first-release row or projection data is rewritten by authority changes.
    require(parity(24)==baseline,"edition restore mismatch")
    return {"book_hold_and_refill":True,"chapter_hold":True,"future_release":True,"version_edit":True,
            "exact_order_caps":[1,12,24]}


def client(variant, expected, requests, barrier):
    lines=["SET default_transaction_read_only=on;","SET statement_timeout='750ms';",
           "SET lock_timeout='75ms';",f"PREPARE shelf(bigint) AS {QUERIES[variant]};",
           r"\set ON_ERROR_STOP off"]
    for i in range(requests):
        lines.extend([f"\\echo BEGIN {i}",r"\timing on","EXECUTE shelf(12);",
                      r"\timing off",r"\echo RESULT :ERROR :SQLSTATE",r"\echo END"])
    lines.append(r"\set ON_ERROR_STOP on")
    barrier.wait(timeout=30)
    p=subprocess.run(["psql","-X","-qAt","-v","ON_ERROR_STOP=1","-d",APP],
                     input="\n".join(lines)+"\n",text=True,capture_output=True,timeout=180,
                     env={**os.environ,"LC_ALL":"C","PGCONNECT_TIMEOUT":"5"})
    records=[]
    cur=None
    for line in p.stdout.splitlines():
        if line.startswith("BEGIN "):
            require(cur is None,"nested record")
            cur={"index":int(line.split()[1]),"rows":[]}
        elif cur is not None:
            if line.startswith("Time: "):
                match=re.match(r"Time:\s+([0-9.]+)\s+ms",line)
                require(match,"unknown psql time")
                cur["ms"]=float(match.group(1))
            elif line.startswith("RESULT "):
                _,error,state=line.split()
                cur["error"]=error=="true"
                cur["state"]=state
            elif line=="END":
                require("ms" in cur and "error" in cur,"incomplete record")
                cur["match"]=not cur["error"] and cur["rows"]==expected
                del cur["rows"]
                records.append(cur)
                cur=None
            else:
                cur["rows"].append(line)
    return {"records":records,"returncode":p.returncode,"stderr":p.stderr[-3000:]}


def percentile(values,q):
    if not values:
        return None
    values=sorted(values)
    return values[max(0,min(len(values)-1,int((len(values)-1)*q+0.999999)))]


def measure(stage,variant,workers,expected,round_no):
    requests=16
    barrier=threading.Barrier(workers+1)
    with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
        futures=[pool.submit(client,variant,expected,requests,barrier) for _ in range(workers)]
        started=time.monotonic()
        barrier.wait(timeout=30)
        reports=[f.result() for f in futures]
        elapsed=time.monotonic()-started
    records=[r for report in reports for r in report["records"]]
    require(len(records)==requests*workers and all(r["returncode"]==0 for r in reports),
            "load harness missing records")
    ok=[r for r in records if r["match"]]
    lat=[r["ms"] for r in ok]
    row={"stage":stage,"round":round_no,"variant":variant,"clients":workers,"attempts":len(records),
         "successes":len(ok),"timeouts":sum(r["state"] in ("57014","55P03") for r in records if r["error"]),
         "errors":sum(r["error"] and r["state"] not in ("57014","55P03") for r in records),
         "mismatches":sum(not r["error"] and not r["match"] for r in records),
         "median_ms":statistics.median(lat) if lat else None,"p95_ms":percentile(lat,.95),
         "p99_ms":percentile(lat,.99),"successful_qps":len(ok)/elapsed,
         "wall_seconds":elapsed}
    save(f"{stage}-{round_no}-{variant}-{workers}.json",{"summary":row,"clients":reports})
    print("HOME_RELEASE_ARENA",json.dumps(row),flush=True)
    return row


def plans(stage):
    for name,q in QUERIES.items():
        raw=psql("BEGIN READ ONLY;\nSET LOCAL statement_timeout='15s';\n"
                 f"PREPARE shelf(bigint) AS {q};\n"
                 "EXPLAIN (ANALYZE,BUFFERS,FORMAT JSON,TIMING OFF) EXECUTE shelf(12);\nCOMMIT;")
        plan=json.loads(raw)
        save(f"{stage}-{name}-plan.json",plan)
        def walk(node):
            yield node
            for child in node.get("Plans",[]):
                yield from walk(child)
        nodes=list(walk(plan[0]["Plan"]))
        evidence=[{k:n[k] for k in ("Node Type","Relation Name","Index Name",
                  "Actual Rows","Actual Loops","Shared Hit Blocks","Shared Read Blocks",
                  "Rows Removed by Filter","Rows Removed by Join Filter") if k in n}
                  for n in nodes]
        save(f"{stage}-{name}-plan-nodes.json",evidence)
        print("HOME_RELEASE_PLAN",json.dumps({"stage":stage,"variant":name,
              "execution_ms":plan[0].get("Execution Time"),"nodes":evidence}),flush=True)
        if name=="r3":
            indexed=[n for n in nodes if n.get("Relation Name")=="facts"
                     and n.get("Index Name")=="release_probe_order_idx"]
            require(len(indexed)>=2,"R3 did not use both ordered index paths")


def stage(name, rows, empty=False):
    for cap in (1,12,24):
        parity(cap)
    expected=parity(12)
    require(len(expected)==(0 if empty else 12),"unexpected fixture size")
    plans(name)
    for round_no in (1,2):
        for workers in (3,12):
            names=list(QUERIES) if round_no==1 else list(reversed(QUERIES))
            for variant in names:
                rows.append(measure(name,variant,workers,expected,round_no))
                save("summary.json",rows)


def main():
    guard()
    ROOT.mkdir(parents=True,exist_ok=True)
    save("manifest.json",MANIFEST)
    (ROOT/"commit.txt").write_text(subprocess.check_output(["git","rev-parse","HEAD"],text=True))
    (ROOT/"pg-config.txt").write_text(psql("SELECT version(); SHOW shared_buffers; SHOW max_connections; SHOW max_parallel_workers; SHOW max_parallel_workers_per_gather; SHOW work_mem;")+"\n")
    # Keep the entire comparison on one shared-memory configuration.
    # Record actual container size before the dense profiles.
    service=os.environ["TOR_HOME_RELEASE_PG_CONTAINER"]
    require(re.fullmatch(r"[0-9a-f]{12,64}",service),"invalid isolated service ID")
    shm=int(subprocess.check_output(["docker","inspect","--format","{{.HostConfig.ShmSize}}",service],text=True).strip())
    require(shm>=512*1024*1024,"insufficient shared memory for comparison")
    (ROOT/"container-shm-bytes.txt").write_text(str(shm)+"\n")
    started=time.monotonic()
    psql(Path("tests/load/home_release_projection.sql").read_text(),True)
    init_ms=(time.monotonic()-started)*1000
    rows=[]
    seed_a=seed(1,30000)
    stage("sparse30k",rows)
    seed_b=seed(30001,300000)
    save("authority.json",authority())
    stage("dense300k",rows)
    seed_c=seed(300001,303000,True)
    stage("hot303k",rows)
    # The hot book has 3000 newest facts. Hold it and 95% of the
    # fixture books without altering their release facts.
    psql("UPDATE books SET admin_hold=true WHERE id BETWEEN 10001 AND 38500;", True)
    stage("hot303k-held95pct",rows)
    # All books, including any earlier fixture books, are held. These
    # are disposable records; retain their original holds for cleanup.
    psql("""
        CREATE TABLE tor_home_release_probe.preexisting_holds AS
        SELECT id FROM books WHERE admin_hold;
        UPDATE books SET admin_hold=true WHERE NOT admin_hold;
    """,True)
    try:
        stage("hot303k-all-held",rows,empty=True)
    finally:
        psql("""
            UPDATE books SET admin_hold=false
            WHERE admin_hold AND NOT EXISTS (
                SELECT 1 FROM tor_home_release_probe.preexisting_holds h WHERE h.id=books.id
            );
            DROP TABLE tor_home_release_probe.preexisting_holds;
            UPDATE books SET admin_hold=false WHERE id BETWEEN 10001 AND 38500;
        """,True)
    save("seed-costs.json",{"install_ms":init_ms,"sparse_ms":seed_a,"dense_increment_ms":seed_b,"hot_increment_ms":seed_c})
    require(len(rows)==80 and sum(r["attempts"] for r in rows)==9600,
            "incomplete R4/R5 arena")
    for variant in QUERIES:
        arm=[r for r in rows if r["variant"]==variant]
        print("HOME_RELEASE_ARENA_VERDICT",json.dumps({
            "variant":variant,"attempts":sum(r["attempts"] for r in arm),
            "successes":sum(r["successes"] for r in arm),
            "timeouts":sum(r["timeouts"] for r in arm),
            "errors":sum(r["errors"] for r in arm),
            "mismatches":sum(r["mismatches"] for r in arm),
            "worst_success_p95_ms":max((r["p95_ms"] for r in arm
                                       if r["p95_ms"] is not None),default=None)
        }),flush=True)
    failures=[r for r in rows if r["mismatches"] or r["errors"]]
    require(not failures,"SQL result mismatch or unexpected error")
    # Timeout is a capacity observation for every candidate, not an accepted
    # production gate. Mark each candidate explicitly in the evidence.
    save("verdict.json",{"profiles":len(rows),"timeouts":{v:sum(r["timeouts"] for r in rows if r["variant"]==v)
          for v in QUERIES},"production_accepted":False})


if __name__=="__main__":
    main()
