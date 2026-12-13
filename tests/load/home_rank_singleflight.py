"""Persistent M9b + bounded singleflight replay; not production HTTP."""
import concurrent.futures
import hashlib
import json
import os
import queue
import subprocess
import threading
import time
from pathlib import Path

import home_organic_parity as legacy
import home_rank_freshness as fresh
import home_rank_pg as rank

OUT = Path(os.environ["HOME_ORGANIC_EVIDENCE"])


class Resident:
    def __init__(self):
        self.proc = subprocess.Popen([str(rank.BIN), "--resident"], stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, text=True, bufsize=1)
        self.lines = queue.Queue()
        self.reader = threading.Thread(target=self.pump, daemon=True)
        self.reader.start()

    def pump(self):
        for line in self.proc.stdout:
            self.lines.put(line.rstrip("\n"))
        self.lines.put(None)

    def send(self, lines):
        self.proc.stdin.write("\n".join(lines)+"\n")
        self.proc.stdin.flush()

    def read(self):
        try:
            line = self.lines.get(timeout=15)
        except queue.Empty as exc:
            raise RuntimeError("resident response deadline") from exc
        legacy.require(line is not None, "resident exited")
        return line.split()

    def load(self, token, books):
        self.send(["LOAD " + " ".join(map(str, [*token, len(books)]))]
                  + [f"{b[0]} {b[1]} {b[4] or 0} {b[2]} {int(b[3])}" for b in books])
        reply = self.read()
        legacy.require(reply[0] == "LOADED" and len(reply) == 5, "invalid load response")
        rev, ns, size, peak = map(int, reply[1:])
        legacy.require(rev == token[0] and size <= peak <= 2*64*1024*1024,
                       "generation memory envelope")
        return {"build_ns": ns, "payload_bytes": size, "peak_payload_bytes": peak}

    def query(self, stamp, state, hidden):
        bucket, _, valid, level = state
        self.send(["QUERY " + " ".join(map(str, [*stamp, int(valid), level, bucket])),
                   " ".join(map(str, sorted(set(hidden))))])
        reply = self.read()
        if reply == ["MISS"]:
            return None
        legacy.require(reply[0] == "OK" and len(reply) == 4, "invalid query response")
        revision, ns, count = map(int, reply[1:])
        legacy.require(revision == stamp[0] and 0 <= count <= 512, "invalid query count")
        return ns, [self.read() for _ in range(count)]

    def close(self):
        if self.proc.poll() is None:
            try:
                self.send(["QUIT"])
                self.proc.wait(timeout=3)
            except (OSError, subprocess.TimeoutExpired):
                self.proc.kill()
                self.proc.wait(timeout=3)
        self.reader.join(timeout=3)
        self.proc.stdin.close()
        self.proc.stdout.close()


def authority(actor, digest):
    # Only small live request inputs. Never scan catalogue or execute M0 here.
    sql = rank.prepared()
    start = sql.index("PREPARE viewer_state")
    end = sql.index("PREPARE book_snapshot", start)
    now = time.monotonic_ns()
    rows = legacy.psql(fresh.BEGIN + sql[start:end] + fresh.STAMP + ";"
        + f"\n\\echo STATE\nEXECUTE viewer_state({actor},{digest});"
        + f"\n\\echo HIDDEN\nEXECUTE hidden_ids({actor});\nROLLBACK;").splitlines()
    legacy.require(rows[1] == "STATE" and rows[3] == "HIDDEN", "authority framing")
    return (json.loads(rows[0]), json.loads(rows[2]),
            [int(row) for row in rows[4:]], time.monotonic_ns()-now)


def oracle(actor, digest):
    # Independent reference, outside measured request path. Compare revisions
    # and rotation bucket before comparing rows; timestamps differ across TXs.
    rows = legacy.psql(fresh.BEGIN + rank.prepared() + fresh.STAMP + ";"
        + f"\n\\echo STATE\nEXECUTE viewer_state({actor},{digest});"
        + f"\n\\echo ORACLE\nEXECUTE m0_json({actor},{digest},256,512,192);"
        + "\nROLLBACK;").splitlines()
    legacy.require(rows[1] == "STATE" and rows[3] == "ORACLE", "oracle framing")
    return (json.loads(rows[0])[0], json.loads(rows[2])[0],
            sorted([json.loads(r)[:9] for r in rows[4:]], key=lambda r:r[0]))


class Coordinator:
    """One refresh/transport owner; do not cache session or Hide authority."""
    def __init__(self, resident):
        self.resident = resident
        self.lock = threading.Lock()
        self.token = None
        self.metadata = {}
        self.loads = 0
        self.attempts = 0
        self.fail_next = False
        self.builds = []

    def refresh(self):
        self.attempts += 1
        if self.fail_next:
            self.fail_next = False
            raise RuntimeError("injected snapshot failure")
        start = time.monotonic_ns()
        token, books = fresh.capture()
        legacy.require(100000 <= len(books) <= 1001000, "unexpected catalogue")
        metadata = {b[0]: b for b in books}
        legacy.require(len(metadata) == len(books), "duplicate book")
        result = self.resident.load(token, books)
        # Publish only a fully built snapshot. Any failure propagates.
        self.token, self.metadata = token, metadata
        self.loads += 1
        self.builds.append({"revision": token[0], **result,
                            "refresh_ns": time.monotonic_ns()-start})

    def request(self, actor, digest):
        started = time.monotonic_ns()
        authority_ns = 0
        for _ in range(4):
            stamp, state, hidden, ns = authority(actor, digest)
            authority_ns += ns
            with self.lock:
                if self.token is None or not fresh.permits(self.token, stamp):
                    # Another thread may already have loaded a generation
                    # newer than this request snapshot. Re-read before building.
                    latest = json.loads(legacy.psql(fresh.STAMP+";"))
                    if self.token is None or not fresh.permits(self.token, latest):
                        self.refresh()
                    continue
                reply = self.resident.query(stamp, state, hidden)
                legacy.require(reply is not None, "resident rejected permitted token")
                select_ns, candidates = reply
                rows = []
                for kind, book, campaign in candidates:
                    b = self.metadata[int(book)]
                    legacy.require((kind == "E" and int(campaign) == b[4])
                                   or (kind == "O" and campaign == "0" and b[4] is None),
                                   "wrong candidate classification")
                    rows.append([b[0],b[9],b[10],b[4],b[5],b[6],b[7],
                                 b[8] if kind == "E" else False,state[0]])
                legacy.require(len(rows) == len({row[0] for row in rows}), "duplicate")
                return {"revision": stamp[0], "bucket": state[0],
                        "rows": sorted(rows, key=lambda row:row[0]),
                        "authority_ns": authority_ns, "select_ns": select_ns,
                        "request_ns": time.monotonic_ns()-started}
        raise RuntimeError("generation repeatedly invalidated")


def wave(coordinator, profiles, label, expected_builds):
    # Oracles run serially; no full scans in the concurrent measured section.
    expected = [oracle(actor,digest) for actor,digest in profiles]
    barrier = threading.Barrier(12)
    start_loads, start_attempts = coordinator.loads, coordinator.attempts

    def request(i):
        barrier.wait(timeout=15)
        return i % len(profiles), coordinator.request(*profiles[i % len(profiles)])

    with concurrent.futures.ThreadPoolExecutor(max_workers=12) as executor:
        results = list(executor.map(request, range(12)))
    legacy.require(coordinator.loads-start_loads == expected_builds
                   and coordinator.attempts-start_attempts == expected_builds,
                   label+": duplicate refresh")
    for profile, row in results:
        rev, bucket, rows = expected[profile]
        legacy.require((rev,bucket) == (row["revision"],row["bucket"]),
                       label+": oracle epoch/bucket changed")
        legacy.require(row["rows"] == rows, label+": candidate mismatch")
    values = [r for _,r in results]
    row = {"case": label, "requests": len(values), "builds": expected_builds,
           "request_max_ms": max(r["request_ns"] for r in values)/1e6,
           "authority_max_ms": max(r["authority_ns"] for r in values)/1e6,
           "select_max_us": max(r["select_ns"] for r in values)/1e3}
    print("HOME_RANK_SINGLEFLIGHT_CASE", json.dumps(row), flush=True)
    return row


def main():
    legacy.check_guard()
    _, uid, digest = legacy.authority_cases()
    other = legacy.psql("SELECT id FROM users WHERE email_normalized='home-load-reader-2@example.invalid';")
    other_digest = "decode('" + hashlib.sha256(str(2).zfill(43).encode()).hexdigest() + "','hex')"
    profiles = [("NULL","NULL"), (other,other_digest), (uid,digest)]
    # Previous freshness test has revoked reader-1; reader-2 is still live.
    legacy.require(len(oracle(uid,digest)[2]) == 0 and len(oracle(other,other_digest)[2]) == 512,
                   "unexpected viewer fixture")
    resident = Resident()
    coordinator = Coordinator(resident)
    evidence = []
    try:
        evidence.append(wave(coordinator, profiles, "cold", 1))
        evidence.append(wave(coordinator, profiles, "warm", 0))
        fresh.change("UPDATE books SET admin_hold=true WHERE id=99962;", commit=False)
        evidence.append(wave(coordinator, profiles, "rollback", 0))
        fresh.change("UPDATE books SET admin_hold=true WHERE id=99962;")
        # Independent guard in the resident must reject a new epoch even
        # before the coordinator refreshes.
        stamp,state,hidden,_ = authority("NULL","NULL")
        legacy.require(resident.query(stamp,state,hidden) is None, "resident stale acceptance")
        evidence.append(wave(coordinator, profiles, "committed-hold", 1))
        fresh.change(f"UPDATE sessions SET revoked_at=now() WHERE user_id={other} AND token_hash={other_digest};")
        evidence.append(wave(coordinator, profiles, "live-revocation", 0))
        fresh.change("UPDATE books SET admin_hold=false WHERE id=99962;")
        coordinator.fail_next = True
        try:
            coordinator.request("NULL","NULL")
        except RuntimeError as exc:
            legacy.require(str(exc) == "injected snapshot failure", "unexpected error")
        else:
            raise RuntimeError("stale response after refresh failure")
        evidence.append(wave(coordinator, profiles, "recover", 1))
        legacy.require(coordinator.loads == 3 and coordinator.attempts == 4,
                       "unexpected total refresh count")
        (OUT/"rank-singleflight.json").write_text(json.dumps(
            {"waves": evidence, "builds": coordinator.builds,
             "attempts": coordinator.attempts}, indent=2)+"\n")
        print("HOME_RANK_SINGLEFLIGHT_PASS 72 exact requests; 3 builds; 1 injected failure", flush=True)
        print("HOME_RANK_SINGLEFLIGHT_BUILDS", json.dumps(coordinator.builds), flush=True)
    finally:
        resident.close()


if __name__ == "__main__":
    main()
