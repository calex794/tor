"""ALGO-06 per-key invalidation and live fallback evidence."""
import json
import os
import time
from pathlib import Path

import arena
import cache
import key_cache as kc
import load_runner as load
from concurrency_runner import Session, pause


def require_rows(rows):
    arena.require(len(rows)==2,"expected two fixture cards")
    return rows[0].split("|")[0]


def check_contract(users):
    kc.install()
    initial=kc.compare()
    winner=require_rows(initial)
    arena.require(len(kc.dirty())>0,"empty projection did not fall back")
    kc.initialize()
    arena.require(kc.compare()==initial,"warm result changed")
    kc.plan()
    # A rollback may not dirty any key.
    sql=f"UPDATE editorial_campaigns SET status='paused',revision=revision+1,updated_at=clock_timestamp() WHERE id={int(winner)}"
    cache.admin_write(sql,rollback=True)
    arena.require(not kc.dirty() and kc.compare()==initial,"rollback changed projection")
    pause(winner)
    affected=kc.dirty()
    arena.require(len(affected)==1 and affected[0][0]=="home_featured","pause invalidated more than one key")
    changed=kc.compare()
    arena.require(all(row.split("|")[0]!=winner for row in changed),"paused winner leaked")
    kc.plan(expect_dirty=1)
    kc.plan("home_promo_strip",expect_dirty=0)

    # Publish a stale rebuild while another mutation changes the same key.
    current=require_rows(changed)
    with Session("tor_ci") as writer:
        arena.require(writer.execute(kc.REFRESH_BEGIN+"\n"+kc.REFRESH_LOCK+";")==["t"],
                      "builder did not acquire lock")
        arena.require(writer.execute(kc.refresh_body(128))==["1"],"builder touched more than one key")
        arena.require(kc.refresh()["rows"] is None,"second builder did not skip")
        pause(current)
        newest=kc.compare()
        arena.require(all(row.split("|")[0]!=current for row in newest),"second pause leaked")
        writer.execute("COMMIT;")
    arena.require(len(kc.dirty())==1 and kc.compare()==newest,"stale refresh was accepted")
    arena.require(kc.refresh()["rows"]==1 and not kc.dirty(),"repair touched wrong number of keys")
    arena.require(kc.compare()==newest,"repair changed result")
    arena.require(kc.refresh()["rows"]==0,"current keys unnecessarily rewritten")

    # New key and actual time boundaries: before start it must be absent,
    # after start it must appear, at expiry it must disappear. No worker runs
    # at either boundary until the live fallback has been checked.
    new_id=int(arena.psql("""BEGIN;
SELECT set_config('tor.editorial_session',repeat('11',32),true);
INSERT INTO editorial_campaigns(book_id,slot,status,starts_at,ends_at,priority,revision,created_by)
SELECT b.id,'home_featured','active',now()+interval '8 seconds',now()+interval '16 seconds',100,2,u.id
FROM books b,users u WHERE b.source_identity='ci:algo:12'
AND u.email_normalized='algo-admin@example.invalid' RETURNING id;
COMMIT;""").splitlines()[-1])
    arena.require(len(kc.dirty())==1,"new key not tracked")
    arena.require(kc.refresh()["rows"]==1,"future sentinel not rebuilt")
    arena.require(all(r.split("|")[0]!=str(new_id) for r in kc.compare()),"future campaign leaked")
    cache.wait_boundary(new_id,"starts_at")
    arena.require(len(kc.dirty())==1,"scheduled start did not dirty exactly one key")
    arena.require(any(r.split("|")[0]==str(new_id) for r in kc.compare()),"scheduled start lost")
    arena.require(kc.refresh()["rows"]==1,"scheduled start not rebuilt")
    cache.wait_boundary(new_id,"ends_at")
    arena.require(len(kc.dirty())==1,"scheduled expiry did not dirty exactly one key")
    arena.require(all(r.split("|")[0]!=str(new_id) for r in kc.compare()),"expired campaign leaked")
    arena.require(kc.refresh()["rows"]==1 and not kc.dirty(),"expiry not rebuilt")
    # Insert another currently-live previously absent key, then delete it.
    inserted=int(arena.psql("""BEGIN;
SELECT set_config('tor.editorial_session',repeat('11',32),true);
INSERT INTO editorial_campaigns(book_id,slot,status,starts_at,ends_at,priority,revision,created_by)
SELECT b.id,'home_featured','active',now()-interval '1 hour',now()+interval '1 hour',100,2,u.id
FROM books b,users u WHERE b.source_identity='ci:algo:11'
AND u.email_normalized='algo-admin@example.invalid' RETURNING id;
COMMIT;""").splitlines()[-1])
    arena.require(any(r.split("|")[0]==str(inserted) for r in kc.compare()),"new live campaign lost")
    arena.require(kc.refresh()["rows"]==1,"new live key not rebuilt")
    # Pause exercises the supported admin path; no assumptions about a
    # production campaign's ability to delete its immutable audit history.
    pause(inserted)
    arena.require(all(r.split("|")[0]!=str(inserted) for r in kc.compare()),"paused new key leaked")
    arena.require(kc.refresh()["rows"]==1,"paused new key not rebuilt")

    # Current book and session authority remain downstream of cache selection.
    current_rows=kc.compare()
    book=current_rows[0].split("|")[2]
    arena.psql(f"UPDATE books SET admin_hold=true WHERE id={int(book)};")
    arena.require(not kc.dirty() and all(r.split("|")[2]!=book for r in kc.compare()),"held book leaked")
    arena.psql(f"UPDATE books SET admin_hold=false WHERE id={int(book)};")
    uid=int(users["member"])
    digest="decode(repeat('22',32),'hex')"
    arena.require(kc.compare(user=uid,digest=digest),"live member lost cards")
    arena.psql(f"UPDATE sessions SET revoked_at=now() WHERE user_id={uid};","tor_ci")
    arena.require(not kc.dirty() and kc.compare(user=uid,digest=digest)==[],"revoked session leaked")
    return {"unbuilt_fallback":True,"rollback":True,"one_key_pause":True,
            "other_slot_untouched":True,"single_flight":True,"stale_publish":True,
            "new_key":True,"scheduled_start":True,"scheduled_expiry":True,
            "held_book":True,"revoked_session":True}


def run_profile(out,profile,n,c,u,clients):
    arena.reset()
    campaigns,users,hosts=arena.seed(n,c,u)
    # A4 and A6 share the exact same database and diagnostic index.
    kc.install()
    init=kc.initialize()
    (out/f"{profile}-initialization.json").write_text(json.dumps(init,indent=2)+"\n")
    results=[]
    def measured(name,variant,workers,mode="auto"):
        report=load.run_group(variant,n,workers,campaigns,users,hosts,mode)
        (out/f"{profile}-{name}.json").write_text(json.dumps(report,indent=2)+"\n")
        row={"profile":profile,"stage":name,"variant":variant,"clients":workers,"mode":mode,**report["stats"]}
        results.append(row)
        print("ALGO06",json.dumps(row),flush=True)
    # Warm key cache and live query: alternate order by profile/size.
    for j,workers in enumerate(clients):
        names=("a4","a6") if j%2==0 else ("a6","a4")
        for name in names:
            measured(f"warm-{workers}-{name}",name,workers)
    if n==1000000:
        (out/"warm-plan.json").write_text(json.dumps(kc.plan(),indent=2)+"\n")
        duplicate=arena.psql("""
SELECT id FROM (
 SELECT id,row_number() OVER(PARTITION BY book_id ORDER BY priority DESC,id) AS pos
 FROM editorial_campaigns WHERE slot='home_featured' AND status='active'
 AND starts_at<=now() AND ends_at>now()
) ranked WHERE pos>1 ORDER BY id DESC LIMIT 1;
""")
        arena.require(duplicate.isdigit(),"missing duplicate")
        before=kc.compare()
        pause(duplicate)
        # Non-winning mutation leaves the independent oracle unchanged.
        arena.require(len(kc.dirty())==1 and kc.compare()==before,"dirty fixture drift")
        (out/"dirty-plan.json").write_text(json.dumps(kc.plan(expect_dirty=1),indent=2)+"\n")
        # No worker at all: all 24 clients see the dirty key for all requests,
        # not just for a short cache-miss window.
        measured("one-dirty-24","a6",24)
        measured("one-dirty-generic-8","a6",8,"force_generic_plan")
        arena.require(len(kc.dirty())==1,"unexpected dirty set changed")
        refresh=kc.refresh()
        arena.require(refresh["rows"]==1 and not kc.dirty(),"repair was not one-key")
        (out/"one-key-repair.json").write_text(json.dumps(refresh,indent=2)+"\n")
        print("ALGO06_REPAIR",json.dumps(refresh),flush=True)
        measured("repaired-24","a6",24)
    return results


def main():
    arena.guard()
    arena.verify_source()
    out=Path(os.environ["RUNNER_TEMP"])/"tor-algo04"
    out.mkdir(exist_ok=True)
    (out/"manifest.json").write_text(json.dumps(arena.MANIFEST,indent=2)+"\n")
    arena.psql("CREATE DATABASE tor_ci_algo_empty TEMPLATE tor_ci OWNER tor_migrator;","postgres")
    arena.reset()
    _,users,_=arena.seed(1000,129,2)
    result=check_contract(users)
    (out/"key-contract.json").write_text(json.dumps(result,indent=2)+"\n")
    print("ALGO06_CONTRACT",json.dumps(result),flush=True)
    rows=[]
    for args in (("dense100k",100000,129,2,(1,8,24)),
                 ("mixed1m",1000000,10000,3000,(1,8,24))):
        rows.extend(run_profile(out,*args))
        (out/"key-summary.json").write_text(json.dumps(rows,indent=2)+"\n")
    bad=[r for r in rows if r["variant"]=="a6" and
         (r["successes"]!=r["attempts"] or r["mismatches"] or
          r["timeouts"] or r["unexpected_errors"])]
    # Retain A4 errors as baseline evidence; any A6 contract failure rejects.
    (out/"key-verdict.json").write_text(json.dumps({"candidate_failures":bad},indent=2)+"\n")
    arena.require(not bad,"A6 timeout, error or result mismatch")


if __name__=="__main__":
    main()
