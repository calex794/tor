"""R3 committed/rolled-back identity and overlapping readers on upgrade CI only."""
import os
import queue
import subprocess
import threading
import time
from contextlib import ExitStack

ARGS = ["stdbuf", "-oL", "-eL", "psql", "-X", "-qAt", "-w",
        "-v", "ON_ERROR_STOP=1", "-h", "127.0.0.1",
        "-U", "postgres", "-d", "tor_migrations_upgrade"]
MARK = "__R3_COMMAND_DONE__"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


class Session:
    def __init__(self):
        self.proc = subprocess.Popen(
            ARGS, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, text=True, bufsize=1,
        )
        self.lines = queue.Queue()
        threading.Thread(target=self.pump, daemon=True).start()

    def pump(self):
        for line in self.proc.stdout:
            self.lines.put(line.rstrip("\n"))
        self.lines.put(None)

    def send(self, sql):
        self.proc.stdin.write(sql + "\n\\echo " + MARK + "\n")
        self.proc.stdin.flush()

    def finish(self):
        deadline = time.monotonic() + 15
        output = []
        while time.monotonic() < deadline:
            try:
                line = self.lines.get(timeout=max(0.01, deadline - time.monotonic()))
            except queue.Empty:
                break
            if line == MARK:
                return "\n".join(output)
            require(line is not None, "psql exited: " + "\n".join(output))
            output.append(line)
        raise RuntimeError("psql command deadline: " + "\n".join(output))

    def run(self, sql):
        self.send(sql)
        return self.finish()

    def __enter__(self):
        try:
            self.run("SET statement_timeout='10s'; SET lock_timeout='8s'; "
                     "SET idle_in_transaction_session_timeout='30s';")
            self.pid = int(self.run("SELECT pg_backend_pid();"))
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def __exit__(self, *_):
        # Termination closes any outstanding transaction, including failures.
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=3)


def blocked(observer, waiter, blocker):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        if observer.run(
            f"SELECT {blocker.pid}=ANY(pg_blocking_pids({waiter.pid}));"
        ) == "t":
            return
        time.sleep(0.025)
    raise RuntimeError("expected overlapping writes did not contend on the FK")


def identity(session, chapter):
    return session.run(
        "SELECT c.book_id,f.book_id,(e.created_at=f.released_at) "
        "FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id "
        "LEFT JOIN home_release_facts f ON f.chapter_id=e.chapter_id "
        f"WHERE e.chapter_id={chapter};"
    )


def parity(session):
    require(session.run("""
        SELECT count(*) FROM (
            (SELECT e.chapter_id,c.book_id,e.created_at
             FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id
             EXCEPT SELECT chapter_id,book_id,released_at FROM home_release_facts)
            UNION ALL
            (SELECT chapter_id,book_id,released_at FROM home_release_facts
             EXCEPT SELECT e.chapter_id,c.book_id,e.created_at
             FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id)
        ) delta;
    """) == "0", "committed source/projection mismatch")


def reset_fixture(observer, chapter, source, destination):
    expected = f"{destination}|{destination}|t"
    require(identity(observer, chapter) == expected, "committed identity mismatch")
    observer.run("BEGIN;")
    observer.run(f"DELETE FROM chapter_first_release_events WHERE chapter_id={chapter};")
    require(observer.run(f"SELECT count(*) FROM home_release_facts WHERE chapter_id={chapter};") == "0",
            "source delete did not cascade")
    observer.run("ROLLBACK;")
    require(identity(observer, chapter) == expected, "rollback lost source or projection")
    observer.run(f"BEGIN; DELETE FROM chapter_first_release_events WHERE chapter_id={chapter}; "
                 f"UPDATE chapters SET book_id={source},chapter_no=3 WHERE id={chapter}; COMMIT;")
    require(identity(observer, chapter) == "", "fixture release survived cleanup")
    require(observer.run(f"SELECT count(*) FROM home_release_facts WHERE chapter_id={chapter};") == "0",
            "orphan fact after committed delete")
    parity(observer)


def overlap(observer, fixture, insert_first):
    chapter, source, version, owner, destination = fixture
    insert = ("INSERT INTO chapter_first_release_events(chapter_id,version_id,creator_user_id) "
              f"VALUES({chapter},{version},{owner});")
    move = f"UPDATE chapters SET book_id={destination},chapter_no=4 WHERE id={chapter};"
    with ExitStack() as stack:
        reader, first, second = [stack.enter_context(Session()) for _ in range(3)]
        reader.run("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;")
        require(identity(reader, chapter) == "", "reader did not start before first release")
        first.run("BEGIN;")
        first.run(insert if insert_first else move)
        if insert_first:
            require(identity(first, chapter) == f"{source}|{source}|t",
                    "writer cannot see its own projection")
        require(identity(observer, chapter) == "", "uncommitted source escaped")
        second.run("BEGIN;")
        second.send(move if insert_first else insert)
        blocked(observer, second, first)
        first.run("COMMIT;")
        second.finish()
        expected = f"{destination}|{destination}|t"
        require(identity(second, chapter) == expected, "concurrent writer produced wrong identity")
        require(identity(observer, chapter) == (f"{source}|{source}|t" if insert_first else ""),
                "second writer escaped before commit")
        second.run("COMMIT;")
        require(identity(reader, chapter) == "", "repeatable-read snapshot changed")
        reader.run("COMMIT;")
        require(identity(observer, chapter) == expected, "reader missed committed projection")
        parity(observer)
    reset_fixture(observer, chapter, source, destination)
    print("HOME_RELEASE_R3_OVERLAP_PASS", "insert-first" if insert_first else "move-first", flush=True)


def main():
    require(os.environ.get("PGHOST") == "127.0.0.1" and os.environ.get("PGUSER") == "postgres",
            "requires isolated migration CI")
    with Session() as observer:
        require(observer.run("SELECT current_database(),current_user;") ==
                "tor_migrations_upgrade|postgres", "wrong database or role")
        row = observer.run("""
            SELECT c.id,b.id,p.version_id,b.owner_user_id,d.id
            FROM books b JOIN chapters c ON c.book_id=b.id
            JOIN chapter_publications p ON p.chapter_id=c.id
            JOIN books d ON d.source_identity='ci:r3-upgrade:1'
            WHERE b.source_identity='ci:r3-upgrade:2' AND c.chapter_no=3
            AND d.owner_user_id=b.owner_user_id
            AND NOT EXISTS(SELECT 1 FROM chapters WHERE book_id=d.id AND chapter_no=4)
            AND NOT EXISTS(SELECT 1 FROM chapter_first_release_events WHERE chapter_id=c.id)
            AND NOT EXISTS(SELECT 1 FROM home_release_facts WHERE chapter_id=c.id);
        """)
        fixture = tuple(int(value) for value in row.split("|"))
        require(len(fixture) == 5 and all(value > 0 for value in fixture), "wrong fixture")
        parity(observer)
        for insert_first in (True, False):
            overlap(observer, fixture, insert_first)
        print("HOME_RELEASE_R3_CONCURRENCY_PASS", flush=True)


if __name__ == "__main__":
    main()
