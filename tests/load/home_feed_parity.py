"""Same-snapshot REC catalogue fallback screen, then exact HTTP panel oracle."""
import json
import re
import statistics
import time
from pathlib import Path

import home_organic_parity as legacy

ROOT = legacy.OUT.parent
SRC = Path("crates/recommendations/src/repositories/feedback")
INDEX = "home_feed_probe_recent_idx"
DDL = f"""CREATE INDEX {INDEX} ON public.books(created_at DESC,id DESC)
WHERE visibility='public' AND visibility_status='active'
  AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted;"""
CTE = (SRC/"discovery.rs").read_text().split('r#"',1)[1].split('"#;',1)[0]
BASE = re.search(r'const CATALOG_FEED_SELECTION: &str = "([^"]+)";',
                 (SRC/"serving.rs").read_text())[1]
QUERIES = {"g0": CTE+BASE, "g1": CTE+(SRC/"home_feed_probe.sql").read_text()}
STRIDE = 1_000_000_000


def prepare():
    return "\n".join(f"PREPARE {name}(bigint,bigint,bigint,bigint) AS {sql};"
                     for name,sql in QUERIES.items())


def cases():
    source, uid, _ = legacy.authority_cases()
    # feed accepts an already verified actor ID (not a cookie); do not
    # incorrectly impose a new session predicate on the old SQL contract.
    rows = [(label, actor, mutation[0] if mutation else "")
            for label,actor,_,*mutation in source
            if label not in ("bad-digest","revoked","expired")]
    top = "SELECT id FROM books WHERE id BETWEEN 1 AND 100000 ORDER BY created_at DESC,id DESC"
    updated = []
    for label, actor, mutation in rows:
        if "tier" in label:
            mutation += """
                UPDATE books SET created_at=now()+interval '1 minute'
                WHERE id BETWEEN 4060 AND 4065;
            """
        updated.append((label,actor,mutation))
    updated.extend([
        ("missing-actor","9223372036854775807",""),
        ("suspended-actor",uid,f"UPDATE users SET account_state='suspended' WHERE id={uid};"),
        ("held-prefix","NULL",f"UPDATE books SET admin_hold=true WHERE id IN ({top} LIMIT 1000);"),
        ("hide-prefix",uid,f"""
            INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision,expires_at)
            SELECT {uid},id,true,7,now()+interval '1 day' FROM ({top} LIMIT 1000) q
            ON CONFLICT(user_id,book_id) DO UPDATE SET hidden=true,revision=7,expires_at=excluded.expires_at;
        """),
        ("expired-hide-revision",uid,f"""
            UPDATE rec_preference_accounts SET feedback_epoch=4 WHERE user_id={uid};
            INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision,expires_at)
            SELECT {uid},id,true,9,now()-interval '1 day' FROM ({top} LIMIT 10) q
            ON CONFLICT(user_id,book_id) DO UPDATE SET hidden=true,revision=9,expires_at=excluded.expires_at;
        """),
        ("unhide-revision",uid,f"""
            INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision,expires_at)
            SELECT {uid},id,false,8,now()+interval '1 day' FROM ({top} LIMIT 10) q
            ON CONFLICT(user_id,book_id) DO UPDATE SET hidden=false,revision=8,expires_at=excluded.expires_at;
        """),
    ])
    return updated, uid


def compare(label, actor, mutation):
    # The mutation and both statements share one snapshot and roll back.
    lines = legacy.psql("BEGIN ISOLATION LEVEL REPEATABLE READ;\n"
        "SET LOCAL statement_timeout='5s'; SET LOCAL lock_timeout='75ms';\n"
        + mutation+"\n"+prepare()
        + f"\n\\echo G0\nEXECUTE g0({actor},NULL,10,{STRIDE});"
        + f"\n\\echo G1\nEXECUTE g1({actor},NULL,10,{STRIDE});\nROLLBACK;").splitlines()
    a,b=lines.index("G0"),lines.index("G1")
    old,new=lines[a+1:b],lines[b+1:]
    legacy.require(old==new,label+": ordered full row parity")
    count=0 if label in ("missing-actor","suspended-actor") else 10
    legacy.require(len(old)==count,label+": wrong fill")
    row={"case":label,"rows":len(old)}
    print("HOME_FEED_PARITY",json.dumps(row),flush=True)
    return row


def measure(label, actor, mode, variants):
    records=[]
    for repeat in range(3):
        order=variants if repeat%2==0 else list(reversed(variants))
        for variant in order:
            plan=json.loads(legacy.psql("BEGIN READ ONLY; SET LOCAL statement_timeout='5s';\n"
                + f"SET LOCAL plan_cache_mode='{mode}';\n"+prepare()
                + f"\nEXPLAIN (ANALYZE,BUFFERS,FORMAT JSON,TIMING OFF) EXECUTE {variant}({actor},NULL,10,{STRIDE});\nROLLBACK;"))
            path=ROOT/f"rec-feed-{label}-{mode}-{variant}-{repeat}.json"
            path.write_text(json.dumps(plan,indent=2)+"\n")
            records.append({"label":label,"variant":variant,"mode":mode,
                            "repeat":repeat,"execution_ms":plan[0]["Execution Time"],
                            "shared_hits":plan[0]["Plan"].get("Shared Hit Blocks",0)})
    return records


def oracle():
    # Build independent exact baseline rows for every HTTP actor while
    # the fixture is static. Retain only public IDs and feedback revisions.
    users=legacy.psql("""SELECT split_part(email_normalized,'-',4)::text,id
       FROM users WHERE email_normalized LIKE 'home-load-reader-%@example.invalid'
       ORDER BY id;""").splitlines()
    actors=[("guest","NULL")]
    for line in users:
        key,uid=line.split("|")
        actors.append((key.split("@")[0],uid))
    legacy.require(len(actors)==501 and len({key for key,_ in actors})==501,
                   "wrong HTTP actors")
    # JSON rows make the evidence independent of any title delimiters.
    sql=("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;\n"
         "SET LOCAL statement_timeout='5s';\n"
         "PREPARE ref(bigint,bigint,bigint,bigint) AS "
         "SELECT json_build_array(id,revision) FROM ("+QUERIES["g0"]+") q;\n")
    for key,actor in actors:
        sql+=f"\\echo ACTOR {key}\nEXECUTE ref({actor},NULL,10,{STRIDE});\n"
    lines=legacy.psql(sql+"ROLLBACK;").splitlines()
    result={}
    for line in lines:
        if line.startswith("ACTOR "):
            key=line[6:]
            result[key]=[]
        else:
            result[key].append(json.loads(line))
    legacy.require(len(result)==501 and all(len(v)==10 for v in result.values()),
                   "incomplete REC oracle")
    (ROOT/"rec-feed-oracle.json").write_text(json.dumps(result)+"\n")


def main():
    legacy.check_guard()
    scenarios, uid=cases()
    profiles=[("guest","NULL"),("member",uid)]
    modes=("force_custom_plan","force_generic_plan")
    records=[]
    for profile,actor in profiles:
        for mode in modes:
            records.extend(measure("before-"+profile,actor,mode,["g0"]))
    started=time.monotonic_ns()
    legacy.psql(DDL+"\nANALYZE books;",True)
    size=int(legacy.psql(f"SELECT pg_relation_size('public.{INDEX}');"))
    index_ms=(time.monotonic_ns()-started)/1e6
    parity=[compare(*case) for case in scenarios]
    for profile,actor in profiles:
        for mode in modes:
            records.extend(measure("after-"+profile,actor,mode,["g0","g1"]))
    comparisons=[]
    for profile,_ in profiles:
        for mode in modes:
            def med(label,variant):
                return statistics.median(r["execution_ms"] for r in records
                    if r["label"]==label and r["variant"]==variant and r["mode"]==mode)
            comparisons.append({"profile":profile,"plan":mode,
                 "g0":med("before-"+profile,"g0"),"g0i":med("after-"+profile,"g0"),
                 "g1":med("after-"+profile,"g1")})
    # Require improvement across both identities and both planning modes,
    # not just a lucky guest custom plan. Pick the simpler SQL on a tie.
    qualified=[v for v in ("g0i","g1") if all(
        c[v]<=min(10,0.8*c["g0"]) for c in comparisons)]
    winner=min(qualified,key=lambda v:max(c[v] for c in comparisons)) if qualified else None
    evidence={"parity":parity,"samples":records,"comparisons":comparisons,
              "index_bytes":size,"index_build_analyze_ms":index_ms,"winner":winner}
    (ROOT/"rec-feed-screen.json").write_text(json.dumps(evidence,indent=2)+"\n")
    print("HOME_FEED_SCREEN",json.dumps({k:v for k,v in evidence.items() if k!="samples"}),flush=True)
    legacy.require(winner is not None,"REC feed SQL screen failed; no HTTP comparison")
    oracle()
    # HTTP baseline must not benefit from the candidate index. Install
    # it only for candidate arms, before process start; not timed as a request.
    legacy.psql(f"DROP INDEX public.{INDEX}; ANALYZE books;",True)
    (ROOT/"rec-feed-winner.txt").write_text(winner+"\n")


if __name__=="__main__":
    main()
