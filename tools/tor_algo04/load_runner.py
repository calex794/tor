"""Final evidence-only concurrent SQL comparison; synthetic disposable PG only."""
import concurrent.futures
import json
import math
import os
import re
import statistics
import subprocess
import threading
import time
from pathlib import Path

import arena
import cache

VARIANTS = ("a4", "a5")
PROFILES = (
    ("dense100k", 100000, 129, 2),
    ("mixed100k", 100000, 1000, 300),
    ("mixed1m", 1000000, 10000, 3000),
)
CLIENTS = (1, 8, 24)
REQUESTS = 48


def cases(n):
    return (
        ("guest_featured", "guest", "home_featured", None),
        ("member_strip", "member", "home_promo_strip", None),
        ("guest_chapter", "guest", "chapter_end_free", str(n)),
        ("member_featured", "member", "home_featured", None),
        ("guest_strip", "guest", "home_promo_strip", None),
        ("member_related", "member", "book_detail_related", str(n)),
        ("pro_featured", "pro", "home_featured", None),
        ("revoked_featured", "revoked", "home_featured", None),
    )


def sql_args(role, slot, host, users, hosts):
    uid = users[role] if role != "guest" else "NULL"
    digest = (
        f"decode(repeat('{arena.CODES[role]}',32),'hex')" if role != "guest" else "NULL"
    )
    return f"{uid},'{slot}',{hosts[host] if host else 'NULL'},{digest}"


def run_client(worker, name, n, users, hosts, campaigns, barrier, mode="auto"):
    # Prepare a persistent connection before the simultaneous start. Each
    # request gets a fresh transaction; all bind combinations reuse its query.
    args = [
        "psql", "-X", "-A", "-t", "-q", "-v", "ON_ERROR_STOP=1",
        "-P", "pager=off", "-P", "footer=off", "-d", arena.APP,
    ]
    proc = subprocess.Popen(
        args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE, text=True,
        env={**os.environ, "PGCONNECT_TIMEOUT": "5"},
    )
    order = [cases(n)[(i + worker) % len(cases(n))] for i in range(REQUESTS)]
    lines = []
    for trial, (_, role, slot, host) in enumerate(order):
        lines.extend([
            "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;",
            "SET LOCAL statement_timeout='750ms';", "SET LOCAL lock_timeout='75ms';",
            "SELECT floor(extract(epoch FROM now())/300)::bigint AS bucket \\gset",
            "\\echo BUCKET :bucket",
        ])
        arena.emit(lines, name, "timing", trial, sql_args(role, slot, host, users, hosts))
        lines.append("COMMIT;")
    lines.extend([
        "SELECT 'PLAN_COUNTS '||generic_plans||' '||custom_plans "
        f"FROM pg_prepared_statements WHERE name='{name}';",
        "\\q",
    ])
    try:
        proc.stdin.write(
            f"SET plan_cache_mode='{mode}';\n"
            f"PREPARE {name}(bigint,text,bigint,bytea) AS {arena.QUERIES[name]};\n"
            "\\echo READY\n"
        )
        proc.stdin.flush()
        arena.require(proc.stdout.readline().strip() == "READY", "client did not prepare")
        barrier.wait(timeout=45)
        raw, stderr = proc.communicate(input="\n".join(lines)+"\n", timeout=180)
        finished = time.monotonic()
        arena.require(proc.returncode == 0, "psql client exited: " + stderr[-1000:])
        chunks = re.split(r"(?m)^(?=BUCKET \d+$)", raw)[1:]
        arena.require(len(chunks) == REQUESTS, "missing request transcripts")
        samples = []
        for trial, chunk in enumerate(chunks):
            bucket, parsed = arena.decode_output(chunk)
            arena.require(len(parsed) == 1, "unexpected transcript")
            s = parsed[0]
            arena.require(s["variant"] == name and s["trial"] == trial, "wrong sample identity")
            label, role, slot, host = order[trial]
            s.update(worker=worker, case=label, bucket=bucket)
            if s["status"] == "ok":
                expected = arena.oracle(campaigns, role, slot, host, bucket)
                s["equivalent"] = s["rows"] == expected
            else:
                s["equivalent"] = None
            samples.append(s)
        match = re.search(r"(?m)^PLAN_COUNTS (\d+) (\d+)$", raw)
        arena.require(match is not None, "missing prepare counters")
        counts = {"generic": int(match[1]), "custom": int(match[2])}
        arena.require(sum(counts.values()) == REQUESTS, "missing prepared executions")
        return {"worker": worker, "finished": finished, "samples": samples, "plans": counts}
    except BaseException:
        barrier.abort()
        raise
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.communicate()


def quantile(values, q):
    return sorted(values)[math.ceil(len(values)*q)-1] if values else None


def stats(samples):
    ok = [s["client_ms"] for s in samples if s["status"] == "ok"]
    return {
        "attempts": len(samples), "successes": len(ok),
        "timeouts": sum(s["status"] != "ok" and s["sqlstate"] in ("57014", "55P03") for s in samples),
        "unexpected_errors": sum(s["status"] != "ok" and s["sqlstate"] not in ("57014", "55P03") for s in samples),
        "mismatches": sum(s.get("equivalent") is False for s in samples),
        "median_ms": statistics.median(ok) if ok else None,
        "p95_ms": quantile(ok, 0.95) if len(ok) >= 100 else None,
        "p99_ms": quantile(ok, 0.99) if len(ok) >= 500 else None,
        "max_ms": max(ok) if ok else None,
    }


def run_group(name, n, clients, campaigns, users, hosts, mode):
    start = []
    barrier = threading.Barrier(clients, action=lambda: start.append(time.monotonic()))
    with concurrent.futures.ThreadPoolExecutor(max_workers=clients) as pool:
        futures = [
            pool.submit(run_client, i, name, n, users, hosts, campaigns, barrier, mode)
            for i in range(clients)
        ]
        results = [f.result() for f in futures]
    elapsed = max(r.pop("finished") for r in results)-start[0]
    samples = [s for r in results for s in r["samples"]]
    arena.require(len(samples) == clients*REQUESTS, "missing concurrent samples")
    combined = stats(samples)
    combined["wall_seconds"] = elapsed
    combined["successful_queries_per_second"] = combined["successes"]/elapsed
    combined["generic_plans"] = sum(r["plans"]["generic"] for r in results)
    combined["custom_plans"] = sum(r["plans"]["custom"] for r in results)
    return {
        "variant": name, "clients": clients, "mode": mode,
        "stats": combined,
        "by_case": {
            c[0]: stats([s for s in samples if s["case"] == c[0]]) for c in cases(n)
        },
        "workers": results,
    }


def main():
    arena.guard()
    arena.verify_source()
    out = Path(os.environ["RUNNER_TEMP"])/"tor-algo04"
    out.mkdir(exist_ok=True)
    (out/"manifest.json").write_text(json.dumps(arena.MANIFEST,indent=2)+"\n")
    (out/"pg-config.txt").write_text(arena.psql(
        "SELECT version(); SHOW shared_buffers; SHOW max_connections; "
        "SHOW max_parallel_workers; SHOW max_parallel_workers_per_gather; SHOW dynamic_shared_memory_type;"
    )+"\n")
    arena.psql("CREATE DATABASE tor_ci_algo_empty TEMPLATE tor_ci OWNER tor_migrator;", "postgres")
    arena.reset()
    _, small_users, _ = arena.seed(1000,129,2)
    (out/"mutation-checks.json").write_text(json.dumps(cache.mutation_checks(small_users),indent=2)+"\n")
    summary = []
    rejected = False
    for pi, (profile, n, c, u) in enumerate(PROFILES):
        arena.reset()
        campaigns, users, hosts = arena.seed(n, c, u)
        cache.install()
        refresh_ms = cache.refresh()
        (out/f"{profile}-cache.json").write_text(json.dumps({"refresh_ms":refresh_ms,"plan":cache.assert_hit_plan()},indent=2)+"\n")
        groups = [(clients, "auto", VARIANTS) for clients in CLIENTS]
        if profile == "mixed1m":
            # Additional explicit generic-plan sensitivity, not production GUC.
            groups.append((8, "force_generic_plan", ("a4","a5")))
        for gi,(clients,mode,variants) in enumerate(groups):
            offset = (pi+gi)%len(variants)
            for name in variants[offset:]+variants[:offset]:
                report = run_group(name,n,clients,campaigns,users,hosts,mode)
                report["profile"] = profile
                s = report["stats"]
                rejected |= bool(s["mismatches"] or s["unexpected_errors"]
                                 or s["timeouts"])
                (out/f"{profile}-{clients}-{mode}-{name}.json").write_text(
                    json.dumps(report,indent=2)+"\n")
                summary.append({k:v for k,v in report.items() if k != "workers"})
                (out/"summary.json").write_text(json.dumps(summary,indent=2)+"\n")
                print(profile,clients,mode,name,json.dumps(s),flush=True)
    (out/"verdict.json").write_text(json.dumps({"candidate_or_contract_failure":rejected})+"\n")
    arena.require(not rejected,"timeout, unexpected SQL error, or contract mismatch")


if __name__ == "__main__":
    main()
