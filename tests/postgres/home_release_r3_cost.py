"""Measure installed R3 migration, source writes and adversarial reads on a disposable clone."""
import json
import os
import re
import statistics
import subprocess
import time
from pathlib import Path

import home_release_r4_probe

DB = "tor_migrations_r3_cost"
UPGRADE = "tor_migrations_upgrade"
MIGRATION = "migrations/202999211808_home_release_ordered_facts.sql"
ARGS = ["psql", "-X", "-qAt", "-w", "-v", "ON_ERROR_STOP=1",
        "-h", "127.0.0.1", "-U", "postgres"]


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def psql(sql, db=DB, extra=(), allow_error=False):
    result = subprocess.run(
        ARGS + ["-d", db, *extra], input=sql, text=True,
        capture_output=True, timeout=120, env={**os.environ, "LC_ALL": "C"},
    )
    if allow_error:
        return result
    require(result.returncode == 0, result.stderr[-3000:])
    return result.stdout.strip()


def emit(kind, row):
    print("HOME_RELEASE_R3_" + kind, json.dumps(row, sort_keys=True), flush=True)


def parity():
    require(psql("""
        SELECT count(*) FROM (
            (SELECT e.chapter_id,c.book_id,e.created_at
             FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id
             EXCEPT SELECT chapter_id,book_id,released_at FROM home_release_facts)
            UNION ALL
            (SELECT chapter_id,book_id,released_at FROM home_release_facts
             EXCEPT SELECT e.chapter_id,c.book_id,e.created_at
             FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id)
        ) delta;
    """) == "0", "R3 cost source/projection mismatch")


def sizes():
    return json.loads(psql("""
        SELECT json_build_object(
            'chapter_bytes',pg_total_relation_size('chapters'),
            'source_bytes',pg_total_relation_size('chapter_first_release_events'),
            'projection_bytes',coalesce(pg_total_relation_size(to_regclass('public.home_release_facts')),0),
            'identity_index_bytes',coalesce(pg_relation_size(to_regclass('public.home_release_chapter_identity_idx')),0),
            'events',(SELECT count(*) FROM chapter_first_release_events));
    """))


def write_sql(kind, count):
    if kind == "release":
        insert = f"""
            INSERT INTO chapter_first_release_events(chapter_id,version_id,creator_user_id)
            SELECT c.id,p.version_id,b.owner_user_id
            FROM r3_cost_books f JOIN chapters c ON c.book_id=f.book_id
            JOIN books b ON b.id=f.book_id JOIN chapter_publications p ON p.chapter_id=c.id
            WHERE f.cohort=61 AND c.chapter_no<={count}
            ORDER BY c.chapter_no;
        """
        cleanup = """
            DELETE FROM chapter_first_release_events e USING chapters c,r3_cost_books f
            WHERE e.chapter_id=c.id AND c.book_id=f.book_id AND f.cohort=61;
        """
        actual = """
            SELECT count(*) FROM chapter_first_release_events e
            JOIN chapters c ON c.id=e.chapter_id JOIN r3_cost_books f ON f.book_id=c.book_id
            WHERE f.cohort=61;
        """
    else:
        insert = f"""
            INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
            SELECT f.book_id,1000+n,'R3 cost new chapter','public','free',0
            FROM r3_cost_books f CROSS JOIN generate_series(1,{count}) n WHERE f.cohort=61;
        """
        cleanup = """
            DELETE FROM chapters c USING r3_cost_books f
            WHERE c.book_id=f.book_id AND f.cohort=61 AND c.chapter_no>1000;
        """
        actual = """
            SELECT count(*) FROM chapters c JOIN r3_cost_books f ON f.book_id=c.book_id
            WHERE f.cohort=61 AND c.chapter_no>1000;
        """
    return insert, cleanup, actual


def writes(phase):
    rows = []
    for kind in ("chapter", "release"):
        for count in (1, 100, 1000):
            insert, cleanup, actual = write_sql(kind, count)
            for repeat in range(3):
                require(psql(actual) == "0", "dirty write batch")
                output = psql(
                    "SELECT pg_current_wal_insert_lsn() AS start_lsn \\gset\n"
                    "BEGIN; SET LOCAL statement_timeout='10s'; SET LOCAL synchronous_commit=on;\n"
                    + "EXPLAIN (ANALYZE, BUFFERS, WAL, FORMAT JSON) " + insert
                    + "\n\\echo COMMIT_TIMING\n\\timing on\nCOMMIT;\n\\timing off\n"
                    + "\\echo WAL_TOTAL\nSELECT pg_wal_lsn_diff(pg_current_wal_insert_lsn(), :'start_lsn')::bigint;\n"
                )
                plan, tail = output.split("COMMIT_TIMING\n", 1)
                timing, total_wal = tail.split("WAL_TOTAL\n", 1)
                report = json.loads(plan)[0]
                commit = re.fullmatch(r"Time: ([0-9.]+) ms(?: \([^\n]*\))?", timing.strip())
                require(commit is not None, "missing commit timing")
                require(psql(actual) == str(count), "committed write batch size")
                if phase == "r3":
                    parity()
                row = {"phase": phase, "kind": kind, "batch": count, "repeat": repeat,
                       "execution_ms": report["Execution Time"], "commit_ms": float(commit[1]),
                       "wal_bytes": report["Plan"].get("WAL Bytes", 0),
                       "wal_lsn_delta_bytes": int(total_wal),
                       "wal_records": report["Plan"].get("WAL Records", 0),
                       "wal_fpi": report["Plan"].get("WAL FPI", 0),
                       "shared_dirtied": report["Plan"].get("Shared Dirtied Blocks", 0)}
                emit("WRITE_SAMPLE", row)
                rows.append(row)
                psql(cleanup)
                require(psql(actual) == "0", "write reset failed")
                if phase == "r3":
                    parity()
    return rows


def read_queries():
    source = Path("crates/search/src/repositories/showcases.rs").read_text()
    # R0/R5 cost measures the guest variants. Reject unknown macro tokens,
    # including a new bind, instead of silently benchmarking different SQL.
    require('(ordered_release_sql!(""), release_sql!(""))' in source, "guest query drift")

    def guest(name, fragments, joiner=""):
        body = re.search(r'macro_rules! ' + name + r' \{.*?concat!\((.*?)\n +\)\n +\};', source, re.S)
        require(body is not None, f"missing query macro {name}")
        expression = body[1].strip()
        if name == "authorized_release":
            # The HOME-FEED ordered path reuses exactly the same predicates
            # as R5. Resolve only the two known zero-argument literal helpers;
            # still reject unknown macro tokens or parameters below.
            for helper in ("authorized_release_book", "authorized_release_live"):
                literal = re.search(
                    r'macro_rules! ' + helper + r' \{\s*\(\) => \{\s*("[^"\\]*")\s*\};\s*\}',
                    source, re.S)
                require(literal is not None, f"missing literal helper {helper}")
                expression = expression.replace(helper + "!()", literal[1])
            # concat! adjacent literals deliberately form one SQL fragment.
            expression = re.sub(r'"\s*,\s*"', '', expression)
        parts = re.split(r'\s*,\s*' + fragments + r'\s*,?\s*', expression)
        require(len(parts) == (3 if joiner else 2), f"unexpected fragments in {name}")
        if name == "authorized_release":
            require(parts.pop() == "", "unexpected authorization suffix")
        require(all(re.fullmatch(r'"[^"\\]*"', p) for p in parts), f"runtime SQL extraction drift in {name}")
        return joiner.join(p[1:-1] for p in parts)

    old = guest("release_sql", r'\$filter')
    live = guest("authorized_release", r'\$filter')
    new = guest("ordered_release_sql", r'authorized_release!\(\$filter\)', live)
    original = Path("tests/postgres/home_release_r3_reference.sql").read_text().rstrip("\n")
    return {"r0": old, "r3": original, "r5-book-first": new}


def detail_oracle(legacy):
    # Independent canonical latest-chapter calculation, only for correctness
    # on the disposable fixture. Never include it in timed runtime SQL.
    source = legacy[legacy.index("FROM books b"):legacy.index("GROUP BY b.id")].strip()
    return f"""
WITH canonical AS (
    SELECT DISTINCT ON (b.id) b.id,c.id AS chapter_id,c.chapter_no::text AS chapter_no,
        c.title AS chapter_title,e.created_at AS released_at
    {source}
    ORDER BY b.id,e.created_at DESC,c.id DESC
)
SELECT id,chapter_id,chapter_no,chapter_title,
       to_char(released_at AT TIME ZONE 'UTC','DD.MM.YYYY HH24:MI')
FROM canonical ORDER BY released_at DESC,id DESC LIMIT $1
"""


def read_case(query, cap, hidden, oracle=None):
    # Every arm uses the exact runtime SQL, forced custom plan and same
    # logical fixture. 750ms is an experimental screen, not an R3 SLA.
    start = "BEGIN; SET LOCAL lock_timeout='75ms'; SET LOCAL statement_timeout='10s';\n"
    if hidden:
        start += "UPDATE books SET admin_hold=true;\n"
    sql = (start + "SET LOCAL statement_timeout='750ms'; SET LOCAL plan_cache_mode='force_custom_plan';\n"
           + "PREPARE shelf(bigint) AS " + query + ";\n"
           + f"EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) EXECUTE shelf({cap});\n"
           + f"\\echo ROWS\n\\pset format csv\nEXECUTE shelf({cap});\n")
    if oracle is not None:
        sql += ("SET LOCAL statement_timeout='10s';\nPREPARE detail_oracle(bigint) AS "
                + oracle + f";\n\\echo DETAILS\nEXECUTE detail_oracle({cap});\n")
    sql += "ROLLBACK;\n"
    result = psql(sql, allow_error=True)
    if result.returncode:
        # Distinguish an exhausted budget from malformed SQL or fixture failure.
        require("canceling statement due to statement timeout" in result.stderr,
                result.stderr[-3000:])
        # An oracle timeout after the runtime result is not a measured runtime
        # timeout and must fail correctness instead of masking the detail gate.
        require("DETAILS\n" not in result.stdout, "R5 detail oracle timed out")
        return {"timeout": True}, None
    plan, rows = result.stdout.split("ROWS\n", 1)
    if oracle is not None:
        rows, detail_rows = re.split(r"^DETAILS\n", rows, maxsplit=1, flags=re.M)
        actual = home_release_r4_probe.csv_rows(rows)
        expected = home_release_r4_probe.csv_rows(detail_rows)
        require(all(len(row) == 11 for row in actual), "R5 metadata shape drift")
        require([[row[0], *row[7:]] for row in actual] == expected,
                "R5 exact selected chapter metadata mismatch")
    report = json.loads(plan)[0]
    return {"timeout": False, "execution_ms": report["Execution Time"],
            "shared_hits": report["Plan"].get("Shared Hit Blocks", 0),
            "shared_reads": report["Plan"].get("Shared Read Blocks", 0)}, home_release_r4_probe.csv_rows(rows)


def reads():
    queries = read_queries()
    oracle = detail_oracle(queries["r0"])
    failures = 0
    for hidden in (False, True):
        for cap in (1, 12, 24):
            for repeat in range(2):
                answers = {}
                for arm in (("r0", "r5-book-first") if repeat == 0 else ("r5-book-first", "r0")):
                    evidence, result = read_case(
                        queries[arm], cap, hidden,
                        oracle if arm == "r5-book-first" else None)
                    answers[arm] = result
                    emit("READ_SAMPLE", {"arm": arm, "all_hidden": hidden, "cap": cap,
                                         "repeat": repeat, **evidence,
                                         "rows": None if result is None else len(result)})
                if any(value is None for value in answers.values()):
                    failures += 1
                    continue
                require(home_release_r4_probe.book_projection(answers["r0"], "r0", require) ==
                        home_release_r4_probe.book_projection(
                            answers["r5-book-first"], "r5-book-first", require),
                        "R5 ordered read parity failed")
                require(len(answers["r5-book-first"]) == (0 if hidden else cap), "wrong read fixture size")
    return failures


def main():
    require(os.environ.get("PGHOST") == "127.0.0.1" and os.environ.get("PGUSER") == "postgres",
            "requires isolated migration CI")
    require(psql("SELECT current_database(),current_user,to_regclass('public.home_release_facts') IS NULL;",
                 db=UPGRADE) == f"{UPGRADE}|postgres|t", "wrong pre-R3 template")
    # CREATE must succeed before the finally block may drop this clone.
    psql(f"CREATE DATABASE {DB} TEMPLATE {UPGRADE};", db="postgres")
    try:
        psql("", extra=("-f", "tests/postgres/home-release-r3-cost-seed.sql"))
        emit("SIZE", {"phase": "r0", **sizes()})
        before = writes("r0")
        psql("VACUUM (ANALYZE) chapters, chapter_first_release_events;")
        started = time.monotonic_ns()
        psql("", extra=("-1", "-f", MIGRATION))
        emit("MIGRATION_COST", {"elapsed_ms": (time.monotonic_ns()-started)/1e6, **sizes()})
        parity()
        after = writes("r3")
        for kind in ("chapter", "release"):
            for count in (1, 100, 1000):
                group = {"kind": kind, "batch": count}
                for phase, values in (("r0", before), ("r3", after)):
                    samples = [v for v in values if v["kind"] == kind and v["batch"] == count]
                    group[phase] = {k: statistics.median(v[k] for v in samples)
                                    for k in ("execution_ms", "commit_ms", "wal_bytes",
                                              "wal_fpi", "wal_lsn_delta_bytes")}
                emit("WRITE_AB", group)
        psql("ANALYZE;")
        failures = reads()
        parity()
        emit("COST_RESULT", {"write_samples": len(before)+len(after), "read_samples": 24,
                             "read_pairs_over_budget": failures})
        require(failures == 0, "R5 adversarial read screen exceeded 750ms; see samples")
        print("HOME_RELEASE_R3_COST_PASS", flush=True)
        home_release_r4_probe.compare(read_queries(), psql, emit, require)
        parity()
    finally:
        psql(f"DROP DATABASE {DB} WITH (FORCE);", db="postgres")


if __name__ == "__main__":
    main()
