#!/usr/bin/python3 -I
"""Fixed post-commit V2 retention. Never an activation or database tool."""

import os
from pathlib import Path
import pwd
import re
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time

NAMESPACE = "tor-release-retention-v1"
HELPER = Path("/usr/local/sbin/tor-release-retention")
MODULES = Path("/usr/local/lib/tor-release-v2")
SIGNERS = Path("/etc/tor/tor-release-allowed-signers")
APP = Path("/opt/tor/releases")
EDGE = Path("/var/lib/tor-edge/releases")
INCOMING = Path("/opt/tor/incoming")
SHA = re.compile(r"[0-9a-f]{40}")
MAX_PLAN = 8192
INCOMING_TIMEOUT = 30
INCOMING_BUDGET = 180
COMPARE_CHUNK = 1024 * 1024
ENV = {"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "LC_ALL": "C", "HOME": "/root"}
APP_FILES = frozenset((
    "tor-web", "tor-migrate", "tor-trace-store", "tor-web.sha256",
    "tor-migrate.sha256", "tor-trace-store.sha256", "tor-release-manifest",
    "tor-release-manifest.sig", "tor-release-manifest-v2",
    "tor-release-manifest-v2.sig", "fallback-index.html", "fallback-style.css",
    "fallback-game.js", "fallback-plain.txt", "fallback-config.example.json",
    "nginx-http.conf", "nginx-server.conf", "nginx-proxy.conf",
    "systemd-web-release.conf", "go-live-postgres-vps.sh",
    "apply-tor-migrations-vps.sh", "init-tor-database.sh",
    "install-nginx.conf", "install-tor-web.service", "install-postgres.conf",
))
EDGE_FILES = frozenset((
    "nginx-http.conf", "nginx-server.conf", "nginx-proxy.conf",
    "source-manifest", "edge-checksums.json", "site",
))
SITE_FILES = frozenset(("index.html", "style.css", "game.js", "plain.txt"))


class Refused(ValueError):
    pass


def require(condition, reason):
    if not condition:
        raise Refused(reason)


def parse_plan(data):
    require(0 < len(data) <= MAX_PLAN and data.endswith(b"\n"), "plan_size")
    rows = data.decode("ascii").split("\n")[:-1]
    require(len(rows) >= 3 and rows[0] == "TOR_RELEASE_RETENTION 1", "plan_header")
    target, *prior = rows[1:]
    require(1 <= len(prior) <= 100 and
            all(SHA.fullmatch(x) for x in (target, *prior)) and
            len(set((target, *prior))) == len(prior) + 1, "plan_shas")
    return target, prior


def receive(stream):
    size = stream.readline(6)
    require(re.fullmatch(rb"[1-9][0-9]{0,3}\n", size) and int(size) <= 8192,
            "signature_size")
    signature = stream.read(int(size))
    require(len(signature) == int(size), "signature_truncated")
    plan = stream.read(MAX_PLAN + 1)
    parse_plan(plan)
    return signature, plan


def trusted(path, uid=0, gid=0, *, directory=False):
    info = path.lstat()
    require(path.resolve(strict=True) == path and info.st_uid == uid
            and info.st_gid == gid and not info.st_mode & 0o022, "unsafe_path")
    require(stat.S_ISDIR(info.st_mode) if directory else
            stat.S_ISREG(info.st_mode) and info.st_nlink == 1, "unsafe_type")
    return info


def verify_signature(signature, plan):
    trusted(SIGNERS)
    with tempfile.TemporaryDirectory(prefix=".tor-retention-", dir="/root") as tmp:
        sig = Path(tmp) / "signature"
        sig.write_bytes(signature)
        result = subprocess.run(
            ["/usr/bin/ssh-keygen", "-Y", "verify", "-f", str(SIGNERS),
             "-I", "tor-release", "-n", NAMESPACE, "-s", str(sig)],
            input=plan, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            timeout=15, env=ENV, check=False,
        )
        require(result.returncode == 0, "signature")


def mountpoints():
    return {
        re.sub(r"\\([0-7]{3})", lambda m: chr(int(m.group(1), 8)), line.split()[4])
        for line in Path("/proc/self/mountinfo").read_text().splitlines()
    }


def no_mounts(path, mounts):
    name = str(path)
    require(not any(p == name or p.startswith(name + "/") for p in mounts),
            "mounted_release")


def flat_tree(path, allowed, mounts, uid=0, gid=0, *, required=()):
    info = trusted(path, uid, gid, directory=True)
    no_mounts(path, mounts)
    names = {p.name for p in path.iterdir()}
    require(set(required) <= names <= allowed, "unknown_release_files")
    for name in names:
        item = trusted(path / name, uid, gid)
        require(item.st_dev == info.st_dev, "foreign_filesystem")
    return names


def app_tree(path, mounts, uid=0, gid=0):
    require(SHA.fullmatch(path.name), "release_name")
    names = flat_tree(path, APP_FILES, mounts, uid, gid, required=("tor-web",))
    require((path / "tor-web").stat().st_mode & stat.S_IXUSR, "non_executable")
    return names


def edge_tree(path, mounts):
    require(SHA.fullmatch(path.name), "release_name")
    info = trusted(path, directory=True)
    no_mounts(path, mounts)
    require({p.name for p in path.iterdir()} == EDGE_FILES, "unknown_edge_files")
    for name in EDGE_FILES - {"site"}:
        require(trusted(path / name).st_dev == info.st_dev, "foreign_filesystem")
    require(trusted(path / "site", directory=True).st_dev == info.st_dev,
            "foreign_filesystem")
    flat_tree(path / "site", SITE_FILES, mounts, required=SITE_FILES)


def select_keep(target, previous, previous_edge, prior, verified, live=()):
    require(target in verified and previous in verified, "missing_active_or_rollback")
    ordered = list(dict.fromkeys((target, previous, *prior)))
    keep = [sha for sha in ordered if sha in verified][:3]
    require(len(keep) == 3, "three_confirmed_releases_required")
    return set(keep) | {previous_edge} | set(live)


def live_app_references():
    found = set()
    for pid in Path("/proc").iterdir():
        if not pid.name.isdecimal():
            continue
        for leaf in ("exe", "cwd", "root"):
            try:
                value = os.readlink(pid / leaf)
            except (FileNotFoundError, ProcessLookupError, NotADirectoryError):
                continue
            prefix = str(APP) + "/"
            if value.startswith(prefix):
                sha = value[len(prefix):].split("/", 1)[0].split(" ", 1)[0]
                if SHA.fullmatch(sha):
                    found.add(sha)
    return found


def delete_tree(path):
    require(shutil.rmtree.avoids_symlink_attacks, "unsafe_rmtree")
    shutil.rmtree(path)


def inventory(root, mounts):
    trusted(root, directory=True)
    known = {}
    skipped = 0
    for path in sorted(root.iterdir()):
        if not SHA.fullmatch(path.name):
            continue
        try:
            known[path.name] = app_tree(path, mounts)
        except (OSError, Refused):
            skipped += 1
    return known, skipped


def prune_apps(root, keep, known, mounts):
    count = 0
    for sha in sorted(set(known) - set(keep)):
        path = root / sha
        app_tree(path, mounts)
        delete_tree(path)
        count += 1
    return count


def prune_edge(store, keep, mounts):
    count = skipped = 0
    for path in sorted(store.releases.iterdir()):
        if not SHA.fullmatch(path.name) or path.name in keep:
            continue
        try:
            edge_tree(path, mounts)
            store.inspect(path.name)
        except (OSError, ValueError):
            skipped += 1
            continue
        delete_tree(path)
        count += 1
    return count, skipped


def same_bytes(left, right):
    # Compare real bytes, not timestamps, cached results or untrusted checksums.
    if left.stat().st_size != right.stat().st_size:
        return False
    with left.open("rb") as a, right.open("rb") as b:
        while True:
            chunk = a.read(COMPARE_CHUNK)
            if chunk != b.read(COMPARE_CHUNK):
                return False
            if not chunk:
                return True


def cleanup_incoming(known, account, root=INCOMING):
    require(os.geteuid() == account.pw_uid != 0 and
            os.getegid() == account.pw_gid, "incoming_identity")
    trusted(root, account.pw_uid, account.pw_gid, directory=True)
    mounts = mountpoints()
    removed = skipped = 0
    for parent in (root, root / "v2"):
        if not os.path.lexists(parent):
            continue
        trusted(parent, account.pw_uid, account.pw_gid, directory=True)
        for sha in sorted(set(known)):
            require(SHA.fullmatch(sha), "incoming_sha")
            path = parent / sha
            if not os.path.lexists(path):
                continue
            try:
                names = app_tree(path, mounts, account.pw_uid, account.pw_gid)
                installed = APP / sha
                # A partially published or changed copy is not a duplicate.
                # This comparison is also unprivileged; root never traverses
                # a writable incoming tree.
                if (app_tree(installed, mounts) != names or
                        not all(same_bytes(path / name, installed / name)
                                for name in sorted(names))):
                    skipped += 1
                    continue
                delete_tree(path)
                removed += 1
            except Refused:
                skipped += 1
            # An I/O error is not proof of a non-duplicate. Let the parent
            # defer this SHA and keep the installed comparison source.
    print(f"TOR_RETENTION_INCOMING removed={removed} skipped={skipped}", flush=True)


def clean_incoming_as_deploy(known, deadline):
    if not known:
        return set()
    account = pwd.getpwnam("tor-deploy")
    require(account.pw_uid != 0 and account.pw_gid != 0, "incoming_account")
    deferred = set()
    for sha in sorted(known):
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            deferred.add(sha)
            print(f"TOR_RETENTION_INCOMING_DEFERRED sha={sha} reason=budget", flush=True)
            continue
        try:
            result = subprocess.run(
                ["/usr/bin/python3", "-I", "-B", str(HELPER), "--incoming", sha],
                user=account.pw_uid, group=account.pw_gid, extra_groups=[],
                env=ENV, stdin=subprocess.DEVNULL,
                timeout=min(INCOMING_TIMEOUT, remaining), check=False,
            )
            require(result.returncode == 0, "incoming_cleanup")
        except (OSError, Refused, subprocess.SubprocessError) as exc:
            deferred.add(sha)
            reason = str(exc) if isinstance(exc, Refused) else type(exc).__name__
            print(f"TOR_RETENTION_INCOMING_DEFERRED sha={sha} reason={reason}", flush=True)
    return deferred


def prune_releases(known, keep, mounts, store):
    deadline = time.monotonic() + INCOMING_BUDGET
    # Prioritize outgoing releases. Keep only the individual comparison
    # sources whose incoming check could not finish; never orphan a duplicate
    # by deleting its sole trusted installed reference before comparison.
    deferred_old = clean_incoming_as_deploy(set(known) - keep, deadline)
    protected = keep | deferred_old
    removed = prune_apps(APP, protected, known, mounts)
    edge_removed, edge_skipped = prune_edge(store, protected, mounts)
    # A slow copy of the active or rollback release cannot block pruning.
    deferred_kept = clean_incoming_as_deploy(set(known) & keep, deadline)
    return removed, edge_removed, edge_skipped, deferred_old | deferred_kept


def committed(record, target):
    require(record is not None and record.state == "committed" and
            record.phase == "verify" and record.candidate == target and
            record.mode == "normal", "not_committed_normal_release")


def maintenance(target, prior):
    # Reuse the independent, already installed root-owned V2 verifier.
    for path in (MODULES, *MODULES.parents, APP, *APP.parents, EDGE, *EDGE.parents):
        trusted(path, directory=True)
    for path in MODULES.iterdir():
        trusted(path)
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(MODULES))
    import release_executor_v2 as executor
    import coordinated_release as coordinated
    import managed_edge_release as edge
    import managed_systemd_release as unit
    import release_bundle_v2 as bundle

    with executor.release_lock() as fd:
        apps = executor.AppStore()
        store = edge.EdgeStore(edge.ROOT)
        journal = coordinated.Journal()
        with store.locked():
            record = journal.load()
            committed(record, target)
            app = executor.Application(apps, edge.SIGNERS, fd)
            coordinator = coordinated.Coordinator(
                journal, store, edge.ProductionNginx(), unit.UnitPolicy(), unit.Systemd(), app)
            coordinator.verify(record)
            require(app.current() == store.active_sha() == target, "active_pointer")
            mounts = mountpoints()
            known, skipped = inventory(APP, mounts)
            verified = set()
            # Require three complete, independently signed V2 copies. A legacy
            # or damaged reserve never authorizes removal of other versions.
            for sha in dict.fromkeys((target, record.previous_app, *prior)):
                if known.get(sha) != bundle.FILES:
                    continue
                try:
                    apps.release(sha)
                    bundle.verify(APP / sha, sha, edge.SIGNERS)
                    store.inspect(record.previous_edge if sha == record.previous_app else sha)
                except (OSError, ValueError):
                    continue
                verified.add(sha)
                if len(verified) == 3:
                    break
            keep = select_keep(target, record.previous_app, record.previous_edge,
                               prior, verified, live_app_references())
            print("TOR_RETENTION_KEEP " + " ".join(sorted(keep)), flush=True)
            removed, edge_removed, edge_skipped, deferred = prune_releases(
                known, keep, mounts, store)
            coordinator.verify(record)
            marker = "TOR_RELEASE_RETENTION_PARTIAL" if deferred else "TOR_RELEASE_RETENTION_OK"
            print(f"{marker} app_removed={removed} edge_removed={edge_removed} "
                  f"skipped={skipped + edge_skipped} deferred={len(deferred)}", flush=True)
            return not deferred


def timeout(_signum, _frame):
    raise Refused("stdin_timeout")


def main():
    try:
        if len(sys.argv) > 1 and sys.argv[1] == "--incoming":
            require(2 < len(sys.argv) <= 102, "incoming_args")
            cleanup_incoming(sys.argv[2:], pwd.getpwnam("tor-deploy"))
            return 0
        require(os.geteuid() == 0 and len(sys.argv) == 1, "root_no_arguments")
        os.umask(0o077)
        os.environ.clear()
        os.environ.update(ENV)
        signal.signal(signal.SIGALRM, timeout)
        signal.alarm(25)
        try:
            signature, plan = receive(sys.stdin.buffer)
        finally:
            signal.alarm(0)
        verify_signature(signature, plan)
        target, prior = parse_plan(plan)
        return 0 if maintenance(target, prior) else 1
    except (OSError, ValueError, UnicodeError, KeyError, subprocess.SubprocessError) as exc:
        reason = str(exc) if isinstance(exc, Refused) else type(exc).__name__
        print("TOR_RELEASE_RETENTION_REFUSED " + reason, flush=True)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
