"""Diagnostic alternatives to R3 on the existing disposable cost clone."""
import csv
import io
import json
import statistics


def csv_rows(text):
    return list(csv.reader(io.StringIO(text)))


def book_projection(rows, arm, require):
    # The legacy/reference arms expose seven book fields. The runtime R0
    # fallback has four NULL detail fields, and R5 has four real details.
    width = 11 if arm in ("r0", "r5-book-first") else 7
    require(all(len(row) == width for row in rows), f"{arm} row shape drift")
    if arm == "r0":
        require(all(row[7:] == ["", "", "", ""] for row in rows),
                "legacy fallback invented release details")
    if arm == "r5-book-first":
        require(all(row[7].isdigit() and int(row[7]) > 0
                    and row[8].isdigit() and row[10] for row in rows),
                "ordered release metadata absent")
    return [row[:7] for row in rows]


def variants(queries):
    r0, r3 = queries["r0"], queries["r3"]
    start = r0.index("FROM books b")
    stop = r0.index("GROUP BY b.id", start)
    canonical = r0[start:stop]
    authority = canonical[canonical.index("WHERE b.visibility"):].strip()
    book_filter, chapter_filter = authority.split("AND c.visibility=", 1)
    book_filter = book_filter.removeprefix("WHERE ").strip()
    chapter_filter = "c.visibility=" + chapter_filter
    chapter_join = """
        JOIN chapter_publications p ON p.chapter_id=c.id
        JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
    """

    def prefix(width):
        # If the raw ordered prefix contains K distinct authorized books, no
        # omitted fact can outrank the Kth result, including timestamp ties.
        # Otherwise discard the partial fast result and run exact R0.
        return f"""
WITH head AS MATERIALIZED (
    SELECT chapter_id,book_id,released_at FROM public.home_release_facts
    ORDER BY released_at DESC,book_id DESC,chapter_id DESC LIMIT {width}
), fast AS MATERIALIZED (
    SELECT b.id AS book_id,MAX(f.released_at) AS released_at
    FROM head f
    JOIN books b ON b.id=f.book_id
    JOIN chapters c ON c.id=f.chapter_id AND c.book_id=f.book_id
    {chapter_join}
    WHERE {book_filter} AND {chapter_filter}
    GROUP BY b.id ORDER BY MAX(f.released_at) DESC,b.id DESC LIMIT $1
), gate AS MATERIALIZED (
    SELECT count(*)<$1 AS need_full FROM fast
), slow AS MATERIALIZED (
    SELECT b.id AS book_id,MAX(e.created_at) AS released_at
    {canonical} AND (SELECT need_full FROM gate)
    GROUP BY b.id ORDER BY MAX(e.created_at) DESC,b.id DESC LIMIT $1
), chosen AS (
    SELECT * FROM fast WHERE NOT (SELECT need_full FROM gate)
    UNION ALL SELECT * FROM slow
)
SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms
FROM chosen w JOIN books b ON b.id=w.book_id
ORDER BY w.released_at DESC,w.book_id DESC
"""

    # R5 retains the recursive ordered walk but permits a different join
    # order/memoization of book eligibility independently of chapter identity.
    # This is a plan experiment, not a promise of PostgreSQL join order.
    old_join = """JOIN LATERAL (
 SELECT 1 AS authorized
 FROM chapters c
JOIN books b ON b.id=c.book_id
JOIN chapter_publications p ON p.chapter_id=c.id
JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
WHERE c.id=f.chapter_id AND c.book_id=f.book_id AND """
    needle = old_join + book_filter + "\n               AND " + chapter_filter
    if r3.count(needle) != 2:
        raise RuntimeError("R3 live authority shape changed")
    new_join = f"""JOIN books b ON b.id=f.book_id AND {book_filter}
JOIN LATERAL (
 SELECT 1 AS authorized FROM chapters c
 {chapter_join}
 WHERE c.id=f.chapter_id AND c.book_id=f.book_id AND {chapter_filter}"""
    r5 = r3.replace(needle, new_join)
    old_tail = """SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms
FROM chosen r JOIN books b ON b.id=r.book_id
WHERE $1>0"""
    new_tail = """SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms,
       r.chapter_id AS release_chapter_id,c.chapter_no::text AS release_chapter_no,
       c.title AS release_chapter_title,
       to_char(r.released_at AT TIME ZONE 'UTC','DD.MM.YYYY HH24:MI') AS released_utc
FROM chosen r JOIN books b ON b.id=r.book_id
JOIN chapters c ON c.id=r.chapter_id AND c.book_id=b.id
WHERE $1>0"""
    if r5.count(old_tail) != 1:
        raise RuntimeError("R3 projection shape changed")
    r5 = r5.replace(old_tail, new_tail)
    # The two Rust macro expansions have different indentation in the CTE.
    if r5.split() != queries["r5-book-first"].split():
        raise RuntimeError("runtime R5 differs from the measured transformation")
    return {"r0": r0, "r3": r3, "r4-128": prefix(128),
            "r4-512": prefix(512), "r5-book-first": r5}


def scan_nodes(node):
    if node.get("Relation Name"):
        yield node
    for child in node.get("Plans", []):
        yield from scan_nodes(child)


def slow_work(node):
    if node.get("Subplan Name") == "CTE slow":
        return sum(n.get("Actual Loops", 0) for n in scan_nodes(node))
    return sum(slow_work(child) for child in node.get("Plans", []))


def sample(psql, require, query, cap, profile, generic):
    mutation = {
        "hidden-prefix": "",
        "all-visible": "UPDATE books SET admin_hold=false;",
        "all-hidden": "UPDATE books SET admin_hold=true;",
        "one-hot-book": """UPDATE books SET admin_hold=false WHERE id IN
                           (SELECT book_id FROM r3_cost_books WHERE cohort=1);""",
    }[profile]
    sql = ("BEGIN; SET LOCAL statement_timeout='10s'; SET LOCAL lock_timeout='75ms';\n"
           + mutation + "\nSET LOCAL statement_timeout='750ms';\n"
           + "SET LOCAL plan_cache_mode='force_" + ("generic" if generic else "custom")
           + "_plan';\nPREPARE shelf(bigint) AS " + query + ";\n"
           + f"EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) EXECUTE shelf({cap});\n"
           + f"\\echo ROWS\n\\pset format csv\nEXECUTE shelf({cap});\nROLLBACK;\n")
    result = psql(sql, allow_error=True)
    if result.returncode:
        require("canceling statement due to statement timeout" in result.stderr,
                result.stderr[-3000:])
        return {"timeout": True}, None
    raw, rows = result.stdout.split("ROWS\n", 1)
    report = json.loads(raw)[0]
    return {"timeout": False, "execution_ms": report["Execution Time"],
            "shared_hits": report["Plan"].get("Shared Hit Blocks", 0),
            "slow_relation_loops": slow_work(report["Plan"])}, csv_rows(rows)


def compare(queries, psql, emit, require):
    arms = variants(queries)
    evidence = []
    for profile in ("all-visible", "hidden-prefix", "one-hot-book", "all-hidden"):
        for cap in (1, 12, 24):
            for generic in (False, True):
                order = list(arms) if not generic else list(reversed(arms))
                answers = {}
                for arm in order:
                    report, rows = sample(psql, require, arms[arm], cap, profile, generic)
                    answers[arm] = rows
                    row = {"arm": arm, "profile": profile, "cap": cap,
                           "plan": "generic" if generic else "custom",
                           "rows": None if rows is None else len(rows), **report}
                    if arm.startswith("r4-") and profile == "all-visible" and rows is not None:
                        # Top 30 facts cover 30 distinct visible books; the
                        # fast branch must suffice and the slow branch must
                        # do no relation work, not merely return no rows.
                        require(row["slow_relation_loops"] == 0,
                                "R4 evaluated fallback despite sufficient prefix")
                    evidence.append(row)
                    emit("ADAPTIVE_SAMPLE", row)
                expected = answers["r0"]
                require(expected is not None, "reference timeout on small fixture")
                require(len(expected) == (0 if profile == "all-hidden" else cap),
                        "wrong adaptive fixture")
                for arm, rows in answers.items():
                    if rows is not None:
                        require(book_projection(rows, arm, require) ==
                                book_projection(expected, "r0", require),
                                f"{arm} ordered parity failure: {profile}")
    for arm in arms:
        subset = [r for r in evidence if r["arm"] == arm]
        row = {"arm": arm, "samples": len(subset),
               "timeouts": sum(r["timeout"] for r in subset)}
        for profile in ("all-visible", "hidden-prefix", "one-hot-book", "all-hidden"):
            selected = [r["execution_ms"] for r in subset
                        if r["profile"] == profile and not r["timeout"]]
            row[profile + "_median_ms"] = statistics.median(selected) if selected else None
        emit("ADAPTIVE_SUMMARY", row)
    require(len(evidence) == 120, "missing adaptive samples")
    print("HOME_RELEASE_R4_COMPARISON_COMPLETE 120 samples; timeout evidence retained", flush=True)
