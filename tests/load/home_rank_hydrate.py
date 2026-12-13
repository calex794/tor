"""Exact live metadata A/B on selected M0 IDs; isolated HTTP fixture only."""
import json
import re
import statistics
from pathlib import Path

import home_organic_parity as legacy
import home_rank_pg as rank
import home_feed_parity as feed

ROOT = legacy.OUT.parent
SRC = Path("crates/ads/src/repositories/editorial/home_rank")
QUERIES = {name: (SRC/file).read_text() for name,file in
           (("h0","hydrate.sql"),("h1","hydrate_h1.sql"),("h2","hydrate_h2.sql"))}
COLUMNS = ",".join("p."+name for name in rank.FIELDS)
TX = "BEGIN ISOLATION LEVEL REPEATABLE READ;\nSET LOCAL statement_timeout='5s'; SET LOCAL lock_timeout='75ms';\n"


def require(condition, message):
    legacy.require(condition, message)


def m0(actor, digest):
    values = {"1": actor, "2": digest, "3": "256", "4": "512", "5": "192"}
    return re.sub(r"\$([1-5])\b", lambda m: values[m[1]], rank.M0)


def prepare():
    return "\n".join(
        f"PREPARE {name}(bigint,bytea,bigint[]) AS "
        f"SELECT json_build_array({COLUMNS}) FROM ({sql}) p;"
        for name,sql in QUERIES.items())


def case_rows(label, actor, digest, mutation="", fixed=None):
    if fixed is None:
        select_ids = (f"SELECT coalesce(array_agg(book_id ORDER BY book_id),ARRAY[]::bigint[])::text AS ids "
                      f"FROM ({m0(actor,digest)}) pool \\gset\n")
        ref = f"SELECT json_build_array({COLUMNS}) FROM ({m0(actor,digest)}) p;"
        arg = ":'ids'"
    else:
        select_ids = ""
        ref = f"EXECUTE h0({actor},{digest},{fixed});"
        arg = fixed
    sql = TX + mutation + "\n" + prepare() + "\n" + select_ids + "\\echo REF\n"+ref+"\n"
    for arm in QUERIES:
        sql += f"\\echo {arm}\nEXECUTE {arm}({actor},{digest},{arg});\n"
    lines = legacy.psql(sql+"ROLLBACK;").splitlines()
    markers = [lines.index(name) for name in ("REF",*QUERIES)]
    groups = [sorted([json.loads(r) for r in lines[a+1:b]],key=lambda r:r[0])
              for a,b in zip(markers,markers[1:]+[len(lines)])]
    expected=groups[0]
    require(all(g == expected for g in groups), label+": full row mismatch")
    require(len(expected)==len({r[0] for r in expected}), label+": duplicate IDs")
    if fixed is None:
        invalid=label in ("bad-digest","revoked","expired")
        require(len(expected)==(0 if invalid else 512),label+": fill")
    elif label=="empty":
        require(not expected,"empty input returned rows")
    elif label=="explicit-rejected":
        require(not expected,"invalid authority returned rows")
    elif label=="mixed-ids":
        require(0<len(expected)<8,"fixture should contain allowed and rejected IDs")
    row={"case":label,"rows":len(expected),"columns":len(rank.FIELDS)}
    print("HOME_HYDRATE_PARITY",json.dumps(row),flush=True)
    return row


def selected_ids(actor,digest):
    raw=legacy.psql("SELECT coalesce(array_agg(book_id ORDER BY book_id),ARRAY[]::bigint[])::text "
                    f"FROM ({m0(actor,digest)}) pool;")
    require(raw.startswith("{") and raw.endswith("}") and len(raw[1:-1].split(","))==512,
            "missing profile candidate IDs")
    require(all(value.isdecimal() for value in raw[1:-1].split(",")),"invalid ID array")
    return "'"+raw+"'::bigint[]"


def measure(label,actor,digest,mode,ids):
    rows=[]
    for repeat in range(3):
        names=list(QUERIES)
        order=names[repeat:]+names[:repeat]
        for arm in order:
            plan=json.loads(legacy.psql(
                "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;\n"
                "SET LOCAL statement_timeout='5s'; SET LOCAL lock_timeout='75ms';\n"
                f"SET LOCAL plan_cache_mode='{mode}';\n"+prepare()
                +f"\nEXPLAIN (ANALYZE,BUFFERS,FORMAT JSON,TIMING OFF) EXECUTE {arm}({actor},{digest},{ids});\nROLLBACK;"))
            report=plan[0]
            require(report["Plan"]["Actual Rows"]==512,"screen fixture fill changed")
            row={"profile":label,"mode":mode,"arm":arm,"repeat":repeat,
                 "ms":report["Execution Time"],"hits":report["Plan"].get("Shared Hit Blocks",0)}
            rows.append(row)
            (ROOT/f"hydrate-{label}-{mode}-{arm}-{repeat}.json").write_text(json.dumps(plan,indent=2)+"\n")
    return rows


def main():
    legacy.check_guard()
    # Both HTTP arms use the already selected G0i index. The old REC SQL
    # and panel oracle remain independent of hydration implementation.
    legacy.psql(feed.DDL+"\nANALYZE books;",True)
    feed.oracle()
    cases,uid,digest=legacy.authority_cases()
    parity=[case_rows(*case) for case in cases]
    explicit="ARRAY[4001,4052,4060,99901,99961,99999,9223372036854775807,99999]::bigint[]"
    parity.extend([
        case_rows("empty",uid,digest,fixed="ARRAY[]::bigint[]"),
        case_rows("mixed-ids",uid,digest,fixed=explicit),
        case_rows("explicit-rejected",uid,"decode(repeat('00',32),'hex')",fixed=explicit),
    ])
    require(len(parity)==17,"missing exact hydration cases")
    records=[]
    for label,actor,token in (("guest","NULL","NULL"),("member",uid,digest)):
        ids=selected_ids(actor,token)
        for mode in ("force_custom_plan","force_generic_plan"):
            records.extend(measure(label,actor,token,mode,ids))
    comparisons=[]
    for label in ("guest","member"):
        for mode in ("force_custom_plan","force_generic_plan"):
            subset=[r for r in records if r["profile"]==label and r["mode"]==mode]
            comparisons.append({"profile":label,"mode":mode,**{
                arm:statistics.median(r["ms"] for r in subset if r["arm"]==arm)
                for arm in QUERIES}})
    qualified=[a for a in ("h1","h2") if all(
        c[a]<=min(5,0.8*c["h0"]) for c in comparisons)]
    winner=min(qualified,key=lambda a:max(c[a] for c in comparisons)) if qualified else None
    evidence={"parity":parity,"comparisons":comparisons,"samples":records,"winner":winner}
    (ROOT/"hydrate-screen.json").write_text(json.dumps(evidence,indent=2)+"\n")
    print("HOME_HYDRATE_SCREEN",json.dumps({k:v for k,v in evidence.items() if k!="samples"}),flush=True)
    # Even if neither candidate improves, measure R5 with H0 against R3
    # in the complete homepage; never silently promote a rejected query.
    (ROOT/"hydrate-winner.txt").write_text((winner or "h0")+"\n")


if __name__=="__main__":
    main()
