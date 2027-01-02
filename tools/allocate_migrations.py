#!/usr/bin/env python3
"""Plan or prepare a reviewed SQLx allocation commit; never runs migrations."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import sys

from audit_sqlx_history import AuditError, evaluate_history, parse_inventory, migration_identity
from check_frozen_migrations import MIGRATION, MigrationHistoryError, migration_tree
from migration_allocation import (
    AllocationError, LIMIT, check_append_only, create_allocation_commit, git, make_plan, revision, version,
)

ROOT = Path(__file__).resolve().parents[1]
MAX_HISTORY_BYTES = 8 * 1024 * 1024


def verify_remote_main(repo, base):
    current = git(repo, "ls-remote", "--exit-code", "origin", "refs/heads/main").decode().split()
    if current != [base, "refs/heads/main"]:
        raise AllocationError("Remote main advanced; fetch, integrate and regenerate the plan")


def private_inventory(repo, path):
    path = path.resolve(strict=True) if not path.is_symlink() else path
    if path.is_symlink() or path.is_relative_to(repo.resolve()):
        raise AllocationError("Keep retained database evidence outside the checkout")
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as source:
        info = os.fstat(source.fileno())
        if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.geteuid()
                or info.st_mode & 0o077 or info.st_size > MAX_HISTORY_BYTES):
            raise AllocationError("Retained inventory must be a private operator-owned regular CSV")
        raw = source.read(MAX_HISTORY_BYTES + 1)
    if len(raw) > MAX_HISTORY_BYTES:
        raise AllocationError("Retained inventory exceeds the bounded size")
    return parse_inventory(raw.decode("utf-8"))


def verify_retained_histories(repo, base, paths):
    if not paths:
        raise AllocationError("No retained history evidence supplied")
    expected = {}
    for path, blob in migration_tree(repo, base).items():
        version, description = migration_identity(path)
        sql = git(repo, "cat-file", "blob", blob)
        sql.decode("utf-8")
        expected[version] = {
            "description": description,
            "checksum": hashlib.sha384(sql).hexdigest(),
        }
    for path in paths:
        name, installed = private_inventory(repo, path)
        report = evaluate_history(expected, name, installed)
        if report["status"] != "NO_APPLIED_DRIFT_DETECTED":
            # Never print database names, installed checksums or ledger rows.
            raise AllocationError("Retained inventory differs from published history; private audit required")


def next_provisional(repo, base, slug):
    """Suggest a local provisional path, not a reservation in main or a file write."""
    if not slug or not re.fullmatch(r"[a-z0-9_]+", slug):
        raise AllocationError("Migration slug must use lowercase letters, digits and underscores")
    directory = repo / "migrations"
    if not directory.is_dir() or directory.is_symlink():
        raise AllocationError("Migration directory unavailable")
    local = set()
    for path in directory.glob("*.sql"):
        relative = f"migrations/{path.name}"
        if path.is_symlink() or not path.is_file() or not MIGRATION.fullmatch(relative):
            raise AllocationError("Unsafe provisional migration path")
        number = version(relative)
        if number in local:
            raise AllocationError("Resolve current local migration collisions first")
        local.add(number)
    maximum = max(local | {version(path) for path in migration_tree(repo, base)})
    if maximum >= LIMIT:
        raise AllocationError("Twelve-digit migration version space exhausted")
    return f"migrations/{maximum + 1:012d}_{slug}.sql"


def dependency(value):
    pair = value.split("=", 1)
    if len(pair) != 2 or not all(pair):
        raise argparse.ArgumentTypeError("Use migrations/DEPENDENT.sql=migrations/PREREQUISITE.sql")
    return tuple(pair)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["next", "plan", "commit", "check"])
    parser.add_argument("--slug", help="Provisional filename slug for next")
    parser.add_argument("--repo", type=Path, default=ROOT)
    parser.add_argument("--base-ref", default="refs/remotes/origin/main")
    parser.add_argument("--head-ref", default="HEAD")
    parser.add_argument("--depends", action="append", type=dependency, default=[])
    parser.add_argument("--accept-plan", help="Exact plan_sha256 produced by plan")
    parser.add_argument("--history-csv", action="append", type=Path, default=[])
    parser.add_argument("--confirm-all-retained-histories", action="store_true")
    args = parser.parse_args(argv)
    try:
        if args.command == "next":
            base = revision(args.repo, args.base_ref)
            print(next_provisional(args.repo, base, args.slug))
            return 0
        if args.command == "check":
            base, head = revision(args.repo, args.base_ref), revision(args.repo, args.head_ref)
            frozen, pending = check_append_only(args.repo, base, head)
            print(f"SQLx append-only OK: {frozen} frozen, {pending} new")
            return 0
        report, edits = make_plan(args.repo, args.base_ref, args.head_ref, args.depends)
        if args.command == "plan":
            print(json.dumps(report, indent=2))
            return 0
        if args.accept_plan != report["plan_sha256"]:
            raise AllocationError("Plan changed or was not accepted; review the new exact plan")
        verify_remote_main(args.repo, report["base"])
        if any(row["old"] != row["new"] for row in report["migrations"]):
            if not args.history_csv or not args.confirm_all_retained_histories:
                raise AllocationError("Renumbering requires private inventories of all retained databases and confirmation")
            verify_retained_histories(args.repo, report["base"], args.history_csv)
        commit = create_allocation_commit(args.repo, report, edits)
        verify_remote_main(args.repo, report["base"])
        print(json.dumps({"base": report["base"], "parent": report["head"], "commit": commit,
                          "plan_sha256": report["plan_sha256"],
                          "notice": "Commit object only; no ref changed. Integrate with fast-forward and rerun full CI."}, indent=2))
        return 0
    except (AllocationError, MigrationHistoryError, AuditError, OSError, UnicodeError) as error:
        # OSError can reveal private inventory paths; do not emit its filename.
        detail = "Local Git or inventory file unavailable" if isinstance(error, OSError) else str(error)
        print(f"SQLx allocation BLOCK: {detail}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
