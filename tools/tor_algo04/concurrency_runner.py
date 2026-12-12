"""ALGO-05: exact interleavings and refresh under concurrent read load.

Runs only inside the ALGO-04 disposable PG18 job. No application deployment.
"""
import json
import os
import select
import statistics
import subprocess
import threading
import time
from pathlib import Path

import arena
import cache
import load_runner


class Session:
    """A small psql harness with explicit completion markers, no guessed sleeps."""
    def __init__(self, db):
        self.proc = subprocess.Popen(
            ["psql", "-X", "-A", "-t", "-q", "-v", "ON_ERROR_STOP=1",
             "-P", "pager=off", "-P", "footer=off", "-d", db],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            bufsize=0, env={**os.environ, "PGCONNECT_TIMEOUT": "5"},
        )
        self.buf = b""
        self.sequence = 0

    def execute(self, sql):
        self.sequence += 1
        marker = f"ALGO05_DONE_{self.sequence}".encode()
        self.proc.stdin.write((sql.rstrip() + "\n\\echo " + marker.decode() + "\n").encode())
        self.proc.stdin.flush()
        deadline = time.monotonic()+15
        rows = []
        while time.monotonic() < deadline:
            while b"\n" in self.buf:
                line, self.buf = self.buf.split(b"\n", 1)
                if line == marker:
                    return [row.decode() for row in rows]
                rows.append(line)
            ready, _, _ = select.select([self.proc.stdout], [], [], max(0, deadline-time.monotonic()))
            if not ready:
                break
            block = os.read(self.proc.stdout.fileno(), 65536)
            if not block:
                raise RuntimeError("psql session ended before barrier: "
                                   + self.proc.stderr.read().decode()[-1000:])
            self.buf += block
        raise RuntimeError("psql completion barrier timed out")

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc, tb):
        if self.proc.poll() is None:
            # Close the connection and release its transaction, including locks,
            # even if a failed assertion occurred midway through the experiment.
            self.proc.kill()
        self.proc.communicate(timeout=10)


def acquire(session):
    result = session.execute(cache.REFRESH_BEGIN + "\n" + cache.REFRESH_LOCK + ";")
    arena.require(result == ["t"], "refresh owner failed to acquire lock")


def pause(ident):
    cache.admin_write(
        f"UPDATE editorial_campaigns SET status='paused',revision=revision+1,"
        f"updated_at=clock_timestamp() WHERE id={int(ident)}"
    )


def deterministic():
    cache.install()
    cache.refresh()
    initial = cache.compare(True)
    built = arena.psql("SELECT built_at FROM tor_algo04_cache.state;", "tor_ci")
    arena.require(cache.try_refresh_if_due()["outcome"]=="current", "valid cache was rebuilt")
    arena.require(arena.psql("SELECT built_at FROM tor_algo04_cache.state;", "tor_ci")==built,
                  "no-op changed cache build time")
    arena.require(len(initial)==2, "wrong interleaving fixture")
    old_winner = initial[0].split("|")[0]
    with Session("tor_ci") as writer:
        acquire(writer)
        skipped = cache.try_refresh_if_due()
        arena.require(skipped["outcome"]=="skipped", "duplicate builder did not skip")
        # Populate the cache without committing; old committed readers must
        # still see a complete old snapshot, never a partial replacement.
        writer.execute(cache.REFRESH_BODY)
        arena.require(cache.compare(True)==initial, "partial rebuild exposed")
        # The refresh transaction has already captured the old generation.
        # Commit a real campaign mutation before publishing those old rows.
        pause(old_winner)
        changed = cache.compare(False)
        arena.require(all(row.split("|")[0]!=old_winner for row in changed),
                      "fallback missed committed pause")
        writer.execute("COMMIT;")
    arena.require(cache.compare(False)==changed, "stale refresh was accepted")
    arena.require(cache.try_refresh_if_due()["outcome"]=="built", "invalidated cache not rebuilt")
    arena.require(cache.compare(True)==changed, "next refresh not current")

    # A rolled-back replacement leaves the old committed rows intact and its
    # transaction lock must be available to another worker.
    with Session("tor_ci") as writer:
        acquire(writer)
        writer.execute(cache.REFRESH_BODY)
        writer.execute("ROLLBACK;")
    arena.require(cache.compare(True)==changed, "rollback damaged committed cache")
    cache.refresh()

    # Real separate cache gate/card statements must share a reader snapshot:
    # pause another winning campaign after the gate but before fetching cards.
    next_winner = changed[0].split("|")[0]
    with Session(arena.APP) as reader:
        arena.require(reader.execute(
            "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;\n"
            "SET LOCAL statement_timeout='750ms'; SET LOCAL lock_timeout='75ms';\n"
            + cache.HIT + ";") == ["t"], "reader did not capture valid cache")
        pause(next_winner)
        result = reader.execute(
            "\n".join(f"PREPARE {name}(bigint,text,bigint,bytea) AS {arena.QUERIES[name]};"
                      for name in ("a4","a5b"))
            + "\n\\echo A4\nEXECUTE a4(NULL,'home_featured',NULL,NULL);"
            + "\n\\echo A5B\nEXECUTE a5b(NULL,'home_featured',NULL,NULL);"
        )
        i, j = result.index("A4"), result.index("A5B")
        arena.require(result[i+1:j] == changed == result[j+1:],
                      "split read lost repeatable-read contract")
        reader.execute("COMMIT;")
    new = cache.compare(False)
    arena.require(all(row.split("|")[0]!=next_winner for row in new),
                  "subsequent read used stale gate")
    arena.require(cache.try_refresh_if_due()["outcome"]=="built", "new generation not rebuilt")
    arena.require(cache.compare(True)==new, "post-race refresh incorrect")
    arena.require(cache.try_refresh_if_due()["outcome"]=="current", "fresh cache rebuilt twice")
    return {"single_flight": True, "current_snapshot_noop": True, "invalidated_snapshot_rebuilt": True, "skipped_writer_ms": skipped["ms"],
            "uncommitted_rows_hidden": True, "mutation_during_rebuild": True,
            "stale_refresh_rejected": True, "rollback": True,
            "split_gate_snapshot": True, "new_request_fresh": True}


def validate_readers(report, allow_miss=False):
    s = report["stats"]
    arena.require(s["attempts"]==1152 and s["successes"]==1152
                  and s["cache_hits"]+s["cache_misses"]==1152
                  and (allow_miss or s["cache_misses"]==0)
                  and s["mismatches"]==0 and s["timeouts"]==0 and s["unexpected_errors"]==0,
                  "refresh/read contract or latency budget failure")


def poll_during_reads(n, campaigns, users, hosts):
    stop = threading.Event()
    entered = threading.Event()
    reports = []

    def refresh_loop():
        if not entered.wait(45):
            reports.append({"outcome":"error","error_type":"reader barrier timeout"})
            return
        while not stop.is_set():
            started = time.monotonic()
            try:
                entry = cache.try_refresh_if_due()
            except Exception as error:
                entry = {"outcome":"error","error_type":type(error).__name__}
            entry["started"] = started
            entry["finished"] = time.monotonic()
            reports.append(entry)
            # Deliberately aggressive checking to distinguish polling cost
            # from the earlier destructive rebuild-every-100ms experiment.
            stop.wait(0.10)

    thread = threading.Thread(target=refresh_loop, name="algo05-due-refresh")
    thread.start()
    try:
        report = load_runner.run_group("a5b", n, 24, campaigns, users, hosts, "auto",
                                       on_start=entered.set)
    finally:
        stop.set()
        entered.set()
        thread.join(timeout=20)
    arena.require(not thread.is_alive(), "refresh thread did not stop")
    summary = {"attempts":len(reports),
               "built":sum(r["outcome"]=="built" for r in reports),
               "current":sum(r["outcome"]=="current" for r in reports),
               "skipped":sum(r["outcome"]=="skipped" for r in reports),
               "errors":sum(r["outcome"]=="error" for r in reports),
               "records":reports}
    return report, summary


def overlap(out):
    n, c, u = 1000000, 10000, 3000
    arena.reset()
    campaigns, users, hosts = arena.seed(n, c, u)
    cache.install()
    initial_refresh_ms = cache.refresh()
    baseline = load_runner.run_group("a5b", n, 24, campaigns, users, hosts, "auto")
    (out/"steady-no-refresh.json").write_text(json.dumps(baseline,indent=2)+"\n")

    stable, stable_refresh = poll_during_reads(n, campaigns, users, hosts)
    (out/"steady-due-poll.json").write_text(json.dumps(stable,indent=2)+"\n")
    (out/"steady-due-poll-refreshes.json").write_text(json.dumps(stable_refresh,indent=2)+"\n")

    # Invalidate precisely one non-winning duplicate; the exact independent
    # fixture oracle remains valid because the winning assignments don't
    # change. Commit before the next reader group, start one rebuilding
    # writer at its barrier, and verify fallback while the cache is stale.
    before = cache.compare(True)
    duplicate = arena.psql("""
SELECT id FROM (
    SELECT id,row_number() OVER(PARTITION BY book_id ORDER BY priority DESC,id) AS pos
    FROM editorial_campaigns
    WHERE slot='home_featured' AND status='active' AND starts_at<=now() AND ends_at>now()
) ranked WHERE pos>1 ORDER BY id DESC LIMIT 1;
""")
    arena.require(duplicate.isdigit(), "missing non-winning campaign")
    pause(duplicate)
    arena.require(cache.compare(False)==before, "duplicate mutation changed the oracle")
    changed, changed_refresh = poll_during_reads(n, campaigns, users, hosts)
    (out/"one-invalidation.json").write_text(json.dumps(changed,indent=2)+"\n")
    (out/"one-invalidation-refreshes.json").write_text(json.dumps(changed_refresh,indent=2)+"\n")
    arena.require(cache.compare(True)==before, "one invalidation not repaired")

    result = {"initial_refresh_ms":initial_refresh_ms,
              "without_refresh":baseline["stats"],
              "current_only_poll":stable["stats"],
              "one_invalidation":changed["stats"],
              "stable_refresh":{k:v for k,v in stable_refresh.items() if k!="records"},
              "changed_refresh":{k:v for k,v in changed_refresh.items() if k!="records"}}
    (out/"overlap-summary.json").write_text(json.dumps(result,indent=2)+"\n")
    print("ALGO05_DUE_REFRESH", json.dumps(result), flush=True)
    validate_readers(baseline)
    validate_readers(stable)
    validate_readers(changed, allow_miss=True)
    arena.require(stable_refresh["built"]==0 and stable_refresh["current"]>=2
                  and stable_refresh["errors"]==0, "valid-cache polling rebuilt or failed")
    arena.require(changed_refresh["built"]==1 and changed_refresh["current"]>=1
                  and changed_refresh["errors"]==0, "one invalidation did not coalesce")



def main():
    arena.guard()
    arena.verify_source()
    out = Path(os.environ["RUNNER_TEMP"])/"tor-algo04"
    out.mkdir(exist_ok=True)
    (out/"manifest.json").write_text(json.dumps(arena.MANIFEST,indent=2)+"\n")
    (out/"pg-config.txt").write_text(arena.psql(
        "SELECT version(); SHOW shared_buffers; SHOW max_connections; SHOW max_parallel_workers;"
    )+"\n")
    arena.psql("CREATE DATABASE tor_ci_algo_empty TEMPLATE tor_ci OWNER tor_migrator;", "postgres")
    arena.reset()
    arena.seed(1000,129,2)
    result = deterministic()
    (out/"concurrency-checks.json").write_text(json.dumps(result,indent=2)+"\n")
    print("ALGO05_INTERLEAVINGS", json.dumps(result), flush=True)
    overlap(out)
    (out/"verdict.json").write_text(json.dumps({"candidate_or_contract_failure":False})+"\n")


if __name__ == "__main__":
    main()
