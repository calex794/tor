"""Guarded PG18: exact bounded journal, overlapping commits and reader snapshots."""
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import sys
import threading
import time

root = Path(sys.argv[1]).resolve()
out = root / "retention"
out.mkdir()
assert re.fullmatch(r"[A-Za-z0-9_./-]+", str(out))
scale = int(sys.argv[2])
assert scale in (100_000, 1_000_000)
url = os.environ["TEST_DATABASE_URL"]
assert os.environ["GITHUB_ACTIONS"] == "true"
assert os.environ["GITHUB_EVENT_NAME"] == "pull_request"
assert os.environ["GITHUB_REPOSITORY"] == "calex794/tor"
assert os.environ["GITHUB_HEAD_REF"] == "i/tor-home-delta-retention-01"
assert url == "postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci"
cmd = ["psql", "-X", "-qAt", "-v", "ON_ERROR_STOP=1", url]
WINDOW = 64
MAX_KEYS = 1024
events = []
sessions = []


class Session:
    def __init__(self, name):
        self.name = name
        self.err = (out / f"{name}.stderr").open("w")
        self.proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=self.err, text=True, bufsize=1)
        self.lines = queue.Queue()
        self.counter = 0
        self.pending = None
        self.thread = threading.Thread(target=self.pump, daemon=True)
        self.thread.start()
        sessions.append(self)
        self.run("SET statement_timeout='90s'; SET lock_timeout='10s';")
        assert self.run("SELECT current_database()||'|'||current_user;") == ["tor_ci|tor_app"]
        self.pid = int(self.run("SELECT pg_backend_pid();")[0])

    def pump(self):
        for line in self.proc.stdout:
            self.lines.put(line.rstrip("\n"))
        self.lines.put(None)

    def send(self, sql):
        assert self.pending is None
        self.counter += 1
        self.pending = f"HOME_RETENTION_END_{self.name}_{self.counter}"
        self.proc.stdin.write(sql + "\n\\echo " + self.pending + "\n")
        self.proc.stdin.flush()

    def finish(self, timeout=120):
        marker = self.pending
        assert marker
        rows = []
        end = time.monotonic() + timeout
        while True:
            try:
                line = self.lines.get(timeout=max(0.01, end-time.monotonic()))
            except queue.Empty as err:
                raise RuntimeError(f"{self.name} timed out") from err
            if line is None:
                raise RuntimeError(f"{self.name} psql stopped; inspect stderr")
            if line == marker:
                self.pending = None
                return rows
            rows.append(line)

    def run(self, sql, timeout=120):
        self.send(sql)
        return self.finish(timeout)

    def close(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        self.err.close()


STATE = """
SELECT json_build_object('revision',e.revision,'floor',r.floor_revision,
    'rows',j.rows,'revisions',j.revisions,'min_revision',j.min_rev,'max_revision',j.max_rev,
    'max_keys',j.max_keys)
FROM public.home_rank_epoch e CROSS JOIN public.home_rank_ci_retention r
CROSS JOIN LATERAL (
    SELECT coalesce(sum(n),0)::bigint AS rows,count(*) AS revisions,
        min(revision) AS min_rev,max(revision) AS max_rev,coalesce(max(n),0) AS max_keys
    FROM (SELECT revision,count(*) n FROM public.home_rank_ci_delta GROUP BY revision) t
) j
WHERE e.singleton AND r.singleton;
"""


def state(s):
    v = json.loads(s.run(STATE)[0])
    assert 0 < v["floor"] <= v["revision"]
    assert v["revisions"] == v["revision"]-v["floor"] <= WINDOW
    assert v["rows"] <= WINDOW*MAX_KEYS and v["max_keys"] <= MAX_KEYS
    if v["revisions"]:
        assert v["min_revision"] == v["floor"]+1
        assert v["max_revision"] == v["revision"]
    else:
        assert v["rows"] == 0
    return v


def event(name, **fields):
    row = {"books": scale, "case": name, **fields}
    events.append(row)
    print("HOME_RETENTION_RESULT", json.dumps(row), flush=True)


def edit(book):
    assert isinstance(book, int) and book > 0
    return f"UPDATE books SET created_at=created_at+interval '1 second' WHERE id={book};"


def decision(s, base):
    assert isinstance(base, int) and base >= 0
    # Same revision gates as delta_probe; no time-window claim here.
    sql = f"""
    WITH bounds AS (
      SELECT e.revision,{base}::bigint AS base,r.floor_revision AS floor
      FROM home_rank_epoch e CROSS JOIN home_rank_ci_retention r
      WHERE e.singleton AND r.singleton
    ), journal AS (
      SELECT count(DISTINCT j.revision) AS seen,
             coalesce(bool_or(j.book_id=0),false) AS barrier,
             count(DISTINCT j.book_id) FILTER(WHERE j.book_id>0) AS keys
      FROM home_rank_ci_delta j CROSS JOIN bounds b
      WHERE j.revision>b.base AND j.revision<=b.revision
    )
    SELECT CASE WHEN b.base<b.floor OR b.base>b.revision OR j.seen<>b.revision-b.base THEN 'gap'
                WHEN j.barrier THEN 'barrier'
                WHEN j.keys>1024 THEN 'too_many'
                ELSE 'delta' END
    FROM bounds b CROSS JOIN journal j;
    """
    return s.run(sql)[0]


def wait_blocked(observer, waiting, blocker):
    end = time.monotonic()+3
    while time.monotonic()<end:
        row = observer.run(
            f"SELECT {blocker.pid}=ANY(pg_blocking_pids({waiting.pid}));")
        if row == ["t"]:
            return
        time.sleep(0.025)
    raise AssertionError("second writer was not observed blocked by first writer")


def rows_after(s, revision):
    return s.run(
        "SELECT revision||'|'||book_id FROM home_rank_ci_delta "
        f"WHERE revision>{revision} ORDER BY revision,book_id;")


def expect_denial(sql, code, name):
    result = subprocess.run(cmd, input="\\set VERBOSITY verbose\n"+sql+"\n",
                            text=True, capture_output=True, timeout=15)
    (out / f"{name}.stderr").write_text(result.stderr)
    assert result.returncode != 0 and code in result.stderr, (name,result.stderr)


full = (Path("crates/ads/src/repositories/editorial/home_rank/snapshot.sql")
        .read_text().strip().rstrip(";"))
d2 = (root / "delta" / "keyed_winner.sql").read_text().strip().rstrip(";")
relation = lambda sql: "(" + sql + ") s(id,created,tier,is_public,campaign)"

try:
    observer, a, b, reader = (Session(n) for n in ("observer","writer_a","writer_b","reader"))
    before = state(observer)
    expect_denial("UPDATE public.home_rank_ci_retention SET floor_revision=floor_revision+1;", "42501", "floor-denial")
    expect_denial("DELETE FROM public.home_rank_ci_delta;", "42501", "journal-denial")
    assert state(observer)==before
    event("role_permissions", state=before)

    # Fill the real window with max-size revisions using actual statement
    # triggers; no direct fixture mutation of protected journal/state.
    start = time.monotonic()
    a.run("""
DO $fill$
BEGIN
    FOR i IN 1..64 LOOP
        UPDATE books SET created_at=created_at+interval '1 second'
        WHERE id BETWEEN 20001 AND 21024;
    END LOOP;
END
$fill$;
""", timeout=120)
    full_window = state(observer)
    assert full_window["revision"]==before["revision"]+WINDOW
    assert full_window["floor"]==before["revision"]
    assert full_window["rows"]==WINDOW*MAX_KEYS
    assert decision(observer,full_window["floor"]-1)=="gap"
    assert decision(observer,full_window["floor"])=="delta"  # same 1024 keys repeated
    assert decision(observer,full_window["revision"]+1)=="gap"
    assert decision(observer,full_window["revision"])=="delta"
    event("full_window", elapsed_ms=round((time.monotonic()-start)*1000,3),
          state=full_window, table_bytes=int(observer.run(
              "SELECT pg_total_relation_size('home_rank_ci_delta');")[0]))

    # Capture an exact source cache before the overlapping commits.
    observer.run("BEGIN ISOLATION LEVEL REPEATABLE READ;"
                 "CREATE TEMP TABLE ci_cache AS SELECT * FROM "+relation(full)+";"
                 "ALTER TABLE ci_cache ADD PRIMARY KEY(id);COMMIT;")
    rev = full_window["revision"]

    # Pinned RR reader sees the old epoch and history even after real pruning.
    reader.run("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;")
    assert state(reader)==full_window
    assert decision(reader,full_window["floor"])=="delta"
    a.run("BEGIN;"+edit(301))
    uncommitted = state(a)
    assert uncommitted["revision"]==rev+1
    assert uncommitted["floor"]==full_window["floor"]+1
    assert uncommitted["rows"]==full_window["rows"]-1023
    assert state(observer)==full_window
    b.send("BEGIN;"+edit(302)+"COMMIT;")
    wait_blocked(observer,b,a)
    # A third writer with the actual prior 75ms lock budget must fail without
    # leaving a changed source row, epoch or journal entry.
    expect_denial("SET lock_timeout='75ms';"+edit(305),"55P03","writer-timeout")
    assert state(observer)==full_window
    a.run("COMMIT;")
    b.finish()
    committed = state(observer)
    assert committed["revision"]==rev+2
    assert committed["floor"]==full_window["floor"]+2
    assert committed["rows"]==full_window["rows"]-2046
    assert rows_after(observer,rev)==[f"{rev+1}|301",f"{rev+2}|302"]
    assert state(reader)==full_window
    assert decision(reader,full_window["floor"])=="delta"
    assert decision(observer,full_window["floor"])=="gap"
    reader.run("COMMIT;")
    assert state(reader)==committed
    event("two_commits_old_snapshot", before=full_window, after=committed,
          blocked_writer=True, timed_out_writer_rolled_back=True)

    # A pruning writer rolls back while the second writer is waiting. The
    # committed successor must reuse the next revision, without a hole or
    # the rolled-back key; journal watermark rollback is observed directly.
    a.run("BEGIN;"+edit(303))
    assert state(a)["floor"]==committed["floor"]+1
    assert state(observer)==committed
    b.send("BEGIN;"+edit(304)+"COMMIT;")
    wait_blocked(observer,b,a)
    a.run("ROLLBACK;")
    b.finish()
    after = state(observer)
    assert after["revision"]==rev+3
    assert after["floor"]==committed["floor"]+1
    assert after["rows"]==committed["rows"]-1023
    assert rows_after(observer,rev)==[f"{rev+1}|301",f"{rev+2}|302",f"{rev+3}|304"]
    event("rollback_then_commit", before=committed, after=after)

    # All actual data, including the timed-out and rolled-back keys, must
    # match the full independent snapshot after applying only committed keys.
    assert decision(observer,rev)=="delta"
    observer.run("BEGIN ISOLATION LEVEL REPEATABLE READ;"
        "CREATE TEMP TABLE ci_delta_keys ON COMMIT DROP AS "
        f"SELECT DISTINCT book_id FROM home_rank_ci_delta WHERE revision>{rev} AND book_id>0;")
    assert observer.run("SELECT count(*) FROM ci_delta_keys;")==["3"]
    observer.run("DELETE FROM ci_cache c USING ci_delta_keys k WHERE c.id=k.book_id;"
                 "INSERT INTO ci_cache SELECT * FROM "+relation(d2)+";")
    mismatch = observer.run("SELECT count(*) FROM ci_cache c FULL JOIN "+relation(full)+
        " USING(id) WHERE c.id IS NULL OR s.id IS NULL OR "
        "(c.created,c.tier,c.is_public,c.campaign) IS DISTINCT FROM "
        "(s.created,s.tier,s.is_public,s.campaign);")
    assert mismatch==["0"], mismatch
    observer.run("COMMIT;")
    event("concurrent_source_parity", changed_keys=3, mismatches=0)

    # A transaction whose own append would evict history, then rolls back
    # without a successor, restores the exact state and all journal keys.
    a.run("BEGIN;"+edit(306)+edit(307))
    assert state(a)["revision"]==after["revision"]+2
    a.run("ROLLBACK;")
    assert state(observer)==after
    assert rows_after(observer,rev)==[f"{rev+1}|301",f"{rev+2}|302",f"{rev+3}|304"]
    event("prune_rollback", state=after)

    # Two individually bounded statements can exceed the aggregate key cap.
    base = after["revision"]
    a.run("BEGIN; UPDATE books SET created_at=created_at+interval '1 second' "
          "WHERE id BETWEEN 22001 AND 22512;"
          "UPDATE books SET created_at=created_at+interval '1 second' "
          "WHERE id BETWEEN 22513 AND 23025; COMMIT;")
    assert state(observer)["revision"]==base+2
    assert decision(observer,base)=="too_many"
    assert decision(observer,base+1)=="delta"
    event("aggregate_key_limit", keys=1025, decision="too_many")

    # A single >1024 statement records a global barrier; subsequent history
    # after full capture can resume incrementally, before eventual eviction.
    base = state(observer)["revision"]
    a.run("UPDATE books SET created_at=created_at+interval '1 second' "
          "WHERE id BETWEEN 24001 AND 25025;")
    assert rows_after(observer,base)==[f"{base+1}|0"]
    assert decision(observer,base)=="barrier"
    a.run(edit(308))
    assert decision(observer,base+1)=="delta"
    assert decision(observer,base)=="barrier"
    event("barrier_recovery", state=state(observer))
    print("HOME_RETENTION_PARITY_OK",scale,len(events),flush=True)
    assert len(events)==8
finally:
    (out / "results.json").write_text(json.dumps(events,indent=2)+"\n")
    for session in reversed(sessions):
        session.close()
