"""Deterministic allocation of unpublished SQLx files; no database or ref writes."""
from __future__ import annotations

from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from check_frozen_migrations import MIGRATION, migration_tree

LIMIT = 999_999_999_999
TEXT_SUFFIXES = {".rs", ".py", ".sh", ".json", ".toml", ".yml", ".yaml", ".md", ".tsv",
                 ".txt", ".csv", ".js", ".cjs", ".mjs", ".html", ".css"}


class AllocationError(ValueError):
    """Unsafe or ambiguous allocation; leave all refs unchanged."""


def git(repo, *args, data=None, index=None, allowed=(0,)):
    env = os.environ.copy()
    if index is not None:
        env["GIT_INDEX_FILE"] = str(index)
    result = subprocess.run(
        ["git", "-C", str(repo), "--no-replace-objects", *args],
        input=data, capture_output=True, env=env, check=False,
    )
    if result.returncode not in allowed:
        # Remote errors may contain private transport details.
        raise AllocationError(f"git {args[0]} failed (exit {result.returncode})")
    return result.stdout


def revision(repo, ref):
    sha = git(repo, "rev-parse", "--verify", "--end-of-options", ref + "^{commit}").decode().strip()
    if not re.fullmatch(r"[0-9a-f]{40,64}", sha):
        raise AllocationError("Invalid commit identity")
    return sha


def version(path):
    match = MIGRATION.fullmatch(path)
    if not match:
        raise AllocationError("Invalid migration path")
    return int(match.group("version"))


def frozen_and_pending(repo, base, head, *, provisional=False):
    git(repo, "merge-base", "--is-ancestor", base, head)
    frozen = migration_tree(repo, base)
    proposed = migration_tree(repo, head, allow_provisional_collisions=provisional)
    if any(proposed.get(path) != blob for path, blob in frozen.items()):
        raise AllocationError("Published migration removed, renamed or modified")
    if len(set(proposed.values())) != len(proposed):
        raise AllocationError("Identical SQL blobs under different migration identities")
    pending = {path: blob for path, blob in proposed.items() if path not in frozen}
    return frozen, pending


def check_append_only(repo, base, head):
    frozen, pending = frozen_and_pending(repo, base, head)
    maximum = max(map(version, frozen))
    if any(version(path) <= maximum for path in pending):
        raise AllocationError("New migration must append above published maximum; run allocator")
    return len(frozen), len(pending)


def allocate(frozen, pending, dependencies=()):
    ordered = sorted(pending, key=version)
    if len({version(path) for path in ordered}) != len(ordered):
        raise AllocationError("Two unpublished migrations share a provisional version; resolve their order")
    position = {path: i for i, path in enumerate(ordered)}
    for dependent, required in dependencies:
        if dependent not in position or (required not in frozen and required not in position):
            raise AllocationError("Dependency must name a pending migration and an existing prerequisite")
        if required in position and position[required] >= position[dependent]:
            raise AllocationError("Provisional order violates declared migration dependency")
    maximum = max(map(version, frozen))
    if maximum + len(ordered) > LIMIT:
        raise AllocationError("Twelve-digit migration version space exhausted")
    return {
        path: f"migrations/{maximum + i:012d}_{path.split('_', 1)[1]}"
        for i, path in enumerate(ordered, 1)
    }


def tree_blobs(repo, ref):
    result = {}
    for entry in git(repo, "ls-tree", "-r", "-z", ref).split(b"\0"):
        if not entry:
            continue
        metadata, raw_path = entry.split(b"\t", 1)
        mode, kind, sha = metadata.decode("ascii").split()
        if kind == "blob":
            result[raw_path.decode("utf-8")] = (mode, sha)
    return result


@dataclass(frozen=True)
class ReferenceEdit:
    mode: str
    before: str
    data: bytes


def reference_edits(repo, base, head, frozen, names):
    changed = {old: new for old, new in names.items() if old != new}
    if not changed:
        return {}
    full = {Path(old).name.encode(): Path(new).name.encode() for old, new in changed.items()}
    numbers = {f"{version(old):012d}".encode(): f"{version(new):012d}".encode()
               for old, new in changed.items()}
    ambiguous = {f"{version(path):012d}".encode() for path in frozen} & numbers.keys()
    # Full filenames take precedence over bare versions. One substitution pass
    # prevents a cascade when a destination is another pending source number.
    full_pattern = b"(?<![A-Za-z0-9_])(?:" + b"|".join(map(re.escape, full)) + b")(?![A-Za-z0-9_.])"
    number_pattern = b"(?<![0-9])(?:" + b"|".join(numbers) + b")(?![0-9])"
    pattern = re.compile(full_pattern + b"|" + number_pattern)
    old_tree, new_tree = tree_blobs(repo, base), tree_blobs(repo, head)
    for path in new_tree:
        if path not in changed and pattern.search(path.encode()):
            if old_tree.get(path) != new_tree[path]:
                raise AllocationError(f"Version in a non-migration filename requires review: {path}")
    args = ["grep", "-I", "-l", "-z", "-F"]
    for number in numbers:
        args.extend(["-e", number.decode()])
    hits = git(repo, *args, head, "--", allowed=(0, 1))
    edits = {}
    for item in hits.split(b"\0"):
        if not item:
            continue
        prefix, raw_path = item.split(b":", 1)
        if prefix.decode() != head:
            raise AllocationError("Unexpected Git reference search result")
        path = raw_path.decode("utf-8")
        mode, sha = new_tree[path]
        data = git(repo, "cat-file", "blob", sha)
        if not pattern.search(data):
            continue
        if old_tree.get(path) == (mode, sha):
            # References to a published colliding version are frozen in place.
            if any(m.group() not in ambiguous for m in pattern.finditer(data)):
                raise AllocationError(f"Unchanged base file mentions provisional version: {path}")
            continue
        if mode not in {"100644", "100755"} or Path(path).suffix not in TEXT_SUFFIXES:
            raise AllocationError(f"Reference requires manual review (SQL/binary/unsupported file): {path}")
        data.decode("utf-8")

        def substitute(match):
            token = match.group()
            if token in full:
                return full[token]
            if token in ambiguous:
                raise AllocationError(f"Ambiguous bare version in {path}; use exact filename or reconcile manually")
            return numbers[token]

        replacement = pattern.sub(substitute, data)
        if replacement != data:
            edits[path] = ReferenceEdit(mode, sha, replacement)
    return edits


def make_plan(repo, base, head, dependencies=()):
    base, head = revision(repo, base), revision(repo, head)
    frozen, pending = frozen_and_pending(repo, base, head, provisional=True)
    names = allocate(frozen, pending, dependencies)
    edits = reference_edits(repo, base, head, frozen, names)
    report = {
        "base": base,
        "head": head,
        "frozen": len(frozen),
        "pending": len(pending),
        "migrations": [{"old": old, "new": new, "sql_blob": pending[old]}
                       for old, new in names.items()],
        "references": [{"path": path, "before_blob": edit.before,
                        "after_sha256": hashlib.sha256(edit.data).hexdigest()}
                       for path, edit in sorted(edits.items())],
        "dependencies": sorted([list(pair) for pair in dependencies]),
    }
    digest = hashlib.sha256(json.dumps(report, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    report["plan_sha256"] = digest
    return report, edits


def create_allocation_commit(repo, report, edits):
    """Create one immutable commit with a private temporary index; no checkout/ref mutation."""
    base, head = report["base"], report["head"]
    frozen, pending = frozen_and_pending(repo, base, head, provisional=True)
    expected = dict(frozen)
    changes = {}
    rows = report["migrations"]
    for row in rows:
        old, new, blob = row["old"], row["new"], row["sql_blob"]
        if pending.get(old) != blob:
            raise AllocationError("Plan SQL blob no longer matches pinned source")
        if new in expected:
            raise AllocationError("Plan destination is not unique")
        expected[new] = blob
        if old != new:
            changes[old] = None
    for row in rows:
        if row["old"] != row["new"]:
            changes[row["new"]] = ("100644", row["sql_blob"])
    for path, edit in edits.items():
        if path in changes or path.startswith("migrations/"):
            raise AllocationError("Reference edit overlaps migration payload")
        sha = git(repo, "hash-object", "-w", "--stdin", data=edit.data).decode().strip()
        changes[path] = (edit.mode, sha)
    if not changes:
        return head
    with tempfile.TemporaryDirectory(prefix="tor-migration-index-") as directory:
        index = Path(directory) / "index"
        git(repo, "read-tree", head, index=index)
        zeros = "0" * len(head)
        records = []
        # All old paths are removed before any destination is inserted.
        for row in rows:
            if row["old"] != row["new"]:
                records.append(f"0 {zeros}\t{row['old']}".encode() + b"\0")
        for path, entry in sorted(changes.items()):
            if entry is not None:
                mode, sha = entry
                records.append(f"{mode} {sha}\t{path}".encode() + b"\0")
        git(repo, "update-index", "-z", "--index-info", data=b"".join(records), index=index)
        tree = git(repo, "write-tree", index=index).decode().strip()
    if migration_tree(repo, tree) != expected:
        raise AllocationError("Resulting migration tree differs from frozen + allocated SQL blobs")
    wanted = tree_blobs(repo, head)
    for row in rows:
        if row["old"] != row["new"]:
            wanted.pop(row["old"])
    for path, entry in changes.items():
        if entry is not None:
            wanted[path] = entry
    if tree_blobs(repo, tree) != wanted:
        raise AllocationError("Temporary Git index changed an unplanned path")
    commit = git(repo, "commit-tree", tree, "-p", head, "-m",
                 "Allocate unpublished SQLx migration versions",
                 "-m", f"Base: {base}\nReviewed plan: {report['plan_sha256']}").decode().strip()
    check_append_only(repo, base, commit)
    return commit
