"""HOME-05F4 exact whole-candidate SQL, ordered topic probes, disposable PG18."""
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys

out = Path(sys.argv[1]).resolve() / "topic-postings"
out.mkdir()
scale = int(sys.argv[2])
assert scale in (100_000, 1_000_000)
assert re.fullmatch(r"[A-Za-z0-9_./-]+", str(out))
assert os.environ["GITHUB_ACTIONS"] == "true"
assert os.environ["GITHUB_EVENT_NAME"] == "pull_request"
assert os.environ["GITHUB_REPOSITORY"] == "calex794/tor"
assert os.environ["GITHUB_HEAD_REF"] == "i/tor-home-topic-postings-01"
url = os.environ["TEST_DATABASE_URL"]
assert url == "postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci"
cmd = ["psql", "-X", "-qAt", "-F", "\t", "-v", "ON_ERROR_STOP=1", url]


def query(sql):
    return subprocess.check_output(cmd, input=sql, text=True, timeout=60).strip()


assert query("SELECT current_database(),current_user;") == "tor_ci\ttor_app"
assert query("SELECT count(*) FROM books;") == str(scale)
assert query(
    "SELECT has_table_privilege(current_user,'public.diag_home_topic_postings','INSERT')"
) == "f"
root = Path("crates/ads/src/repositories/editorial")
visibility = re.findall(
    r'VISIBLE_CTE: &str = r#"(.*?)"#;', (root / "visibility.rs").read_text(), re.S
)
source = re.findall(
    r'let sql = format!\(\s*"\{VISIBLE_CTE\}(.*?)"\s*\);',
    (root / "home.rs").read_text(),
    re.S,
)
assert len(visibility) == len(source) == 1
original = visibility[0] + source[0]
start = original.index("strong_metadata AS NOT MATERIALIZED (")
end = original.index("preferred AS MATERIALIZED (", start)
assert all(original.count(name) == 1 for name in (
    "strong_after AS MATERIALIZED (", "strong_before AS (",
    "matched_after AS MATERIALIZED (", "matched_before AS (",
))


def terms(indices):
    return " UNION ".join(
        f"SELECT {kind}::smallint AS kind,unnest(${index}::text[]) AS term"
        for kind, index in enumerate(indices)
    )


def overlap(alias, indices):
    return " OR ".join(
        f"{alias}.{field} && ${idx}::text[]"
        for field, idx in zip(("genres", "tags", "fandoms"), indices)
    )


def stage(name, indices, before, strong, budget, arm):
    """First K eligible keys per term contains first K eligible keys of union."""
    materialized = "MATERIALIZED " if not before else ""
    side = "<" if before else ">="
    strong_exclusion = "" if strong else (
        "AND b.relevant AND NOT EXISTS(SELECT 1 FROM strong_pool s WHERE s.id=b.id)"
    )
    columns = "b.id,b.title,b.owner_user_id,b.relevant"
    inner = (
        "SELECT b.id,b.title,b.owner_user_id,b.relevant FROM eligible_organic b "
        "WHERE b.id={key} OFFSET 0"
    )
    limit = f"(SELECT {budget} FROM budget)"
    if arm == "id_range":
        body = f"""SELECT {columns}
          FROM books m CROSS JOIN LATERAL ({inner.format(key='m.id')}) b
          WHERE m.id{side}(SELECT id FROM pivot)
            AND m.visibility='public' AND NOT m.admin_hold AND NOT m.is_deleted
            AND ({overlap('m',indices)})
            {strong_exclusion}
          ORDER BY m.id LIMIT {limit}"""
    else:
        assert arm == "postings"
        body = f"""SELECT DISTINCT picked.id,picked.title,picked.owner_user_id,picked.relevant
          FROM ({terms(indices)}) topics
          CROSS JOIN LATERAL (
            SELECT {columns}
            FROM public.diag_home_topic_postings p
            CROSS JOIN LATERAL ({inner.format(key='p.book_id')}) b
            WHERE p.kind=topics.kind AND p.term=topics.term
              AND p.book_id{side}(SELECT id FROM pivot)
              {strong_exclusion}
            ORDER BY p.book_id LIMIT {limit}
          ) picked
          ORDER BY picked.id LIMIT {limit}"""
    return f"{name} AS {materialized}(\n{body}\n),\n"


def variant(arm):
    stages = [
        stage("strong_after", (9,10,11), False, True, "slots/4", arm),
        stage("strong_before", (9,10,11), True, True,
              "slots/4-(SELECT count(*) FROM strong_after)", arm),
        "strong_pool AS MATERIALIZED (SELECT * FROM strong_after UNION ALL SELECT * FROM strong_before),\n",
        stage("matched_after", (6,7,8), False, False,
              "slots/2-(SELECT count(*) FROM strong_pool)", arm),
        stage("matched_before", (6,7,8), True, False,
              "slots/2-(SELECT count(*) FROM strong_pool)-(SELECT count(*) FROM matched_after)", arm),
    ]
    return original[:start] + "".join(stages) + original[end:]


variants = {"original": original, "id_range": variant("id_range"), "postings": variant("postings")}
for name, sql in variants.items():
    (out / f"{name}.sql").write_text(sql + "\n")
actor1 = int(query("SELECT id FROM users WHERE email_normalized='home-load-reader-1@example.invalid';"))
actor2 = int(query("SELECT id FROM users WHERE email_normalized='home-load-reader-2@example.invalid';"))
d1 = "sha256(convert_to(lpad('1',43,'0'),'UTF8'))"
d2 = "sha256(convert_to(lpad('2',43,'0'),'UTF8'))"


def arr(values):
    assert all(re.fullmatch(r"[a-z0-9-]+", value) for value in values)
    return "ARRAY[" + ",".join("'" + value + "'" for value in values) + "]::text[]"


def args(actor, digest, dims, strong, reserved=()):
    assert len(dims) == len(strong) == 3
    assert all(set(s) <= set(a) for a, s in zip(dims, strong))
    return ",".join([str(actor), digest, "256", "512", "192",
                     *(arr(x) for x in dims), *(arr(x) for x in strong),
                     "ARRAY[" + ",".join(map(str,reserved)) + "]::bigint[]"])


none = ([], [], [])
def tag(t):
    return ([], [t], [])


def profile_case(actor,digest,label):
    return args(actor,digest,tag(label),tag(label))


overlap_dims = (["diag-genre"], ["diag-dense","diag-ten","diag-overlap"], ["diag-fandom"])
overlap_strong = (["diag-genre"], ["diag-ten"], ["diag-fandom"])
reserved = tuple(range(4001,4051)) + tuple(range(scale-49,scale+1))
wide = ([], ["diag-dense"] + [f"diag-absent-{n}" for n in range(127)], [])
cases = [
    ("guest_neutral", args("NULL","NULL",none,none), None),
    ("member_neutral",args(actor1,d1,none,none),None),
    ("rare_001pct",profile_case(actor2,d2,"diag-rare"),None),
    ("medium_1pct",profile_case(actor2,d2,"diag-medium"),None),
    ("ten_10pct",profile_case(actor2,d2,"diag-ten"),None),
    ("dense_80pct",profile_case(actor2,d2,"diag-dense"),None),
    ("overlap_three_dimensions",args(actor2,d2,overlap_dims,overlap_strong),None),
    ("excluded_topics_owners_hide_reserved",args(actor1,d1,overlap_dims,overlap_strong,reserved),None),
    ("many_terms",args(actor2,d2,wide,tag("diag-dense")),None),
    ("no_match",profile_case(actor1,d1,"diag-absent"),None),
    ("wrong_session",args(actor1,d2,overlap_dims,overlap_strong),0),
]
# Verify exact fixture densities rather than merely trusting label names.
for label, count in (("diag-rare",scale//10000),("diag-medium",scale//100),
                     ("diag-ten",scale//10),("diag-dense",scale*4//5)):
    actual = int(query(f"SELECT count(*) FROM books WHERE tags && ARRAY['{label}'];"))
    assert actual == count, (label, actual, count)
    print("HOME_TOPIC_FIXTURE", label, actual, flush=True)

types = "bigint,bytea,bigint,bigint,bigint,text[],text[],text[],text[],text[],text[],bigint[]"
names = list(variants)
repeats = 5
results = []
failures = 0
for case, binds, expected in cases:
    dest = out / case
    dest.mkdir()
    sql = [
        "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;",
        "SET LOCAL statement_timeout='15s';",
        "SET LOCAL lock_timeout='75ms';",
        "SET LOCAL plan_cache_mode='auto';",
        r"\pset null <NULL>",
    ]
    for name in names:
        sql.append(f"PREPARE {name}({types}) AS {variants[name].rstrip(';')};")
    for name in names:
        sql.extend([f"\\o {dest}/{name}.rows",f"EXECUTE {name}({binds});"])
    sql.append(r"\o /dev/null")
    for _ in range(6):
        for name in names:
            sql.append(f"EXECUTE {name}({binds});")
    for i in range(repeats):
        order = names[i % len(names):] + names[:i % len(names)]
        if i % 2:
            order.reverse()
        for name in order:
            sql.extend([
                f"\\o {dest}/{name}-{i}.json",
                "EXPLAIN (ANALYZE, BUFFERS, SETTINGS, TIMING OFF, FORMAT JSON) "
                f"EXECUTE {name}({binds});",
            ])
    sql.extend([
        f"\\o {dest}/prepared.tsv",
        "SELECT name,generic_plans,custom_plans FROM pg_prepared_statements ORDER BY name;",
        r"\o",
        "ROLLBACK;",
    ])
    row = {"books":scale,"case":case,"ok":False}
    try:
        proc = subprocess.run(cmd,input="\n".join(sql)+"\n",text=True,
                              capture_output=True,timeout=650)
        (dest / "stderr.txt").write_text(proc.stderr)
        if proc.returncode:
            raise RuntimeError(f"psql exit {proc.returncode}: {proc.stderr[-400:]}")
        def values(name):
            return sorted((dest / f"{name}.rows").read_text().splitlines())
        baseline = values("original")
        if expected is not None:
            assert len(baseline) == expected
        else:
            assert len(baseline) == 512, (case,len(baseline))
        assert len({line.split("\t")[0] for line in baseline}) == len(baseline)
        for name in names[1:]:
            assert values(name) == baseline, f"exact whole-candidate mismatch: {name}"
        if case == "excluded_topics_owners_hide_reserved":
            assert not ({int(line.split("\t")[0]) for line in baseline} & set(reserved))
        measured = {}
        for name in names:
            plans = [json.loads((dest / f"{name}-{i}.json").read_text())[0] for i in range(repeats)]
            assert all(int(p["Plan"]["Actual Rows"]) == len(baseline) for p in plans)
            totals = [p["Planning Time"]+p["Execution Time"] for p in plans]
            measured[name] = {
                "median_total_ms":statistics.median(totals),
                "median_execution_ms":statistics.median(p["Execution Time"] for p in plans),
                "max_total_ms":max(totals),
                "median_buffers":statistics.median(
                    p["Plan"].get("Shared Hit Blocks",0)+p["Plan"].get("Shared Read Blocks",0)
                    for p in plans),
            }
        row.update(ok=True,rows=len(baseline),variants=measured,
                   prepared=(dest / "prepared.tsv").read_text().splitlines())
    except (subprocess.TimeoutExpired,RuntimeError,AssertionError,OSError,ValueError,KeyError) as error:
        row["error"] = str(error)[:500]
        failures += 1
    results.append(row)
    print("HOME_TOPIC_QUERY",json.dumps(row),flush=True)
(out / "results.json").write_text(json.dumps(results,indent=2)+"\n")
assert len(results) == len(cases) and failures == 0,(len(results),failures)
print("HOME_TOPIC_PARITY_OK",scale,len(results),flush=True)
