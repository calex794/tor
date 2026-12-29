#!/usr/bin/env python3
"""DEPLOY-PERF-02: immutable, exact-main CI production artifact transport.

The existing full CI and signed V2 deployment gates remain authoritative.
Absence alone permits a fresh isolated rebuild. Contradictory provenance,
malformed metadata, a failed download or any digest mismatch is fatal.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import zipfile

from audit_release_candidate import EvidenceError, GitHub, REPO, collect

SITE_BINARIES = ("tor-web", "tor-migrate", "tor-trace-store")
BINARIES = (*SITE_BINARIES, "tor-security")
SCHEMA = "tor.production_ci.v2"
V1_PRODUCER = "adf9bec5a4f15e98fef702bc0e990d772e61a15c994e3841fb0a55a58294522a"
MANIFEST = "production-manifest.json"
FILES = set(BINARIES) | {MANIFEST}
PROFILE = "s3-covers,s3-free,s3-paid,s3-chapter-import"
TOOLCHAIN = "1.100.1"
HOST = "x86_64-unknown-linux-gnu"
CI_PATH = ".github/workflows/tor-integration.yml"
CI_NAME = "TOR integration CI"
JOB = "s3-cover-build"
UPLOAD_STEP = "Upload immutable production executables"
CAPABILITIES = ("TOR_RELEASE_CAPABILITIES s3-covers=true s3-free=true "
                "s3-paid=true s3-chapter-import=true")
SHA = re.compile(r"[a-f0-9]{40}\Z")
HASH = re.compile(r"[a-f0-9]{64}\Z")
MAX_BINARY = 512 * 1024 * 1024
MAX_MANIFEST = 16384
MAX_ARCHIVE = len(BINARIES) * MAX_BINARY + 1024 * 1024


def require(condition, reason):
    if not condition:
        raise EvidenceError(reason)


def number(value):
    require(type(value) is int and value > 0, "invalid numeric Actions identity")
    return value


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def regular(path, maximum, *, single_link=True):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and (not single_link or info.st_nlink == 1)
            and 0 < info.st_size <= maximum, "unsafe artifact file")
    return info.st_size


def checkout(root, sha):
    require(isinstance(sha, str) and SHA.fullmatch(sha), "invalid release SHA")
    require(subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root,
                                    text=True).strip() == sha, "checkout SHA differs")
    subprocess.run(["git", "ls-files", "--error-unmatch", "Cargo.lock"],
                   cwd=root, stdout=subprocess.DEVNULL, check=True)
    subprocess.run(["git", "diff", "--exit-code", "HEAD", "--", "Cargo.lock"],
                   cwd=root, stdout=subprocess.DEVNULL, check=True)
    regular(root / "Cargo.lock", 16 * 1024 * 1024)
    return digest(root / "Cargo.lock")


def platform_check():
    require(platform.machine() == "x86_64", "unexpected artifact architecture")
    require(platform.freedesktop_os_release().get("ID") == "ubuntu"
            and platform.freedesktop_os_release().get("VERSION_ID") == "24.04",
            "production ABI requires Ubuntu 24.04")
    version = subprocess.check_output(["rustc", "-vV"], text=True, timeout=15)
    require(f"release: {TOOLCHAIN}" in version.splitlines()
            and f"host: {HOST}" in version.splitlines(), "unexpected Rust toolchain")


def identity(sha, run, attempt, event, lock):
    require(isinstance(sha, str) and SHA.fullmatch(sha)
            and isinstance(lock, str) and HASH.fullmatch(lock), "invalid source identity")
    require(event in ("push", "pull_request"), "unsupported artifact event")
    return {"schema": SCHEMA, "repository": REPO, "sha": sha,
            "run_id": number(run), "run_attempt": number(attempt), "event": event,
            "job": JOB, "os": "ubuntu-24.04", "host": HOST, "rust": TOOLCHAIN,
            "profile": PROFILE, "cargo_lock_sha256": lock}


def artifact_name(expected):
    return "tor-production-" + expected["event"] + "-" + expected["sha"] + "-" + str(expected["run_attempt"])


def historical_maintenance(root, sha):
    # Only non-activating maintenance of a previous checkout can consume a
    # three-file archive. Pin the known DEPLOY-PERF-01 producer from git.
    # Never infer the expected inventory from the ZIP or the receipt.
    dispatch = os.environ.get("DISPATCH_SHA", "")
    caller = f"{REPO}/.github/workflows/tor-release-maintenance.yml@refs/heads/main"
    if (os.environ.get("CALLER_WORKFLOW") != caller or not SHA.fullmatch(dispatch)
            or sha == dispatch or not any(os.environ.get(key) == "true"
                                          for key in ("STAGE_ONLY", "PREPARE_V2", "EXPORT_V2"))):
        return False
    producer = subprocess.check_output(
        ["git", "show", "HEAD:tools/release_ci_artifact.py"], cwd=root, timeout=10)
    return hashlib.sha256(producer).hexdigest() == V1_PRODUCER


def inventory(expected):
    if expected["schema"] == "tor.production_ci.v1":
        return SITE_BINARIES
    require(expected["schema"] == SCHEMA, "unknown production manifest")
    return BINARIES


def binary_record(path, *, built=False):
    # Cargo may hard-link its trusted build output into target/release.
    # Downloaded and staged copies must still be independent regular files.
    size = regular(path, MAX_BINARY, single_link=not built)
    with path.open("rb") as f:
        header = f.read(20)
    # ELF64 little-endian x86-64, not a script or a foreign target.
    require(len(header) == 20 and header[:6] == b"\x7fELF\x02\x01"
            and header[18:20] == b"\x3e\x00", "non-production ELF")
    return {"bytes": size, "sha256": digest(path)}


def verify_files(directory, expected):
    names = inventory(expected)
    require(directory.is_dir() and not directory.is_symlink()
            and {p.name for p in directory.iterdir()} == {*names, MANIFEST},
            "unexpected artifact inventory")
    path = directory / MANIFEST
    regular(path, MAX_MANIFEST)
    data = json.loads(path.read_text(encoding="utf-8"))
    require(isinstance(data, dict) and set(data) == set(expected) | {"binaries"}
            and all(data[k] == v for k, v in expected.items()), "artifact manifest identity differs")
    records = {name: binary_record(directory / name) for name in names}
    require(data["binaries"] == records, "artifact binary digest differs")
    return records


def verify_web(directory, sha):
    # Execute only AFTER archive provenance and all checksums are verified.
    path = directory / "tor-web"
    for flag, expected in (("--release-capabilities", CAPABILITIES), ("--release-sha", sha)):
        result = subprocess.run([str(path.resolve()), flag], env={"PATH": "/usr/bin:/bin"},
                                capture_output=True, text=True, timeout=10, check=True)
        require(result.stdout.strip() == expected, "embedded web release identity differs")


def local_identity(root, sha):
    require(os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
            and os.environ.get("GITHUB_REPOSITORY") == REPO
            and os.environ.get("GITHUB_JOB") == JOB
            and os.environ.get("GITHUB_WORKFLOW") == CI_NAME
            and os.environ.get("GITHUB_SHA") == sha, "not the reviewed CI producer")
    event = os.environ.get("GITHUB_EVENT_NAME")
    if event == "push":
        require(os.environ.get("GITHUB_REF") == "refs/heads/main", "producer not on main")
    require(not any(os.environ.get(key) for key in
                    ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET",
                     "CARGO_TARGET_DIR")), "instrumented or redirected production build")
    require(not any(key.startswith("CARGO_PROFILE_RELEASE_") for key in os.environ),
            "overridden release profile")
    platform_check()
    return identity(sha, int(os.environ["GITHUB_RUN_ID"]), int(os.environ["GITHUB_RUN_ATTEMPT"]),
                    event, checkout(root, sha))


def pack(root, sha, directory):
    started = time.monotonic()
    expected = local_identity(root, sha)
    directory.mkdir(mode=0o700)
    for name in BINARIES:
        source = root / "target/release" / name
        record = binary_record(source, built=True)
        shutil.copyfile(source, directory / name)
        require(binary_record(directory / name) == record, "copy changed built executable")
        (directory / name).chmod(0o755)
    records = {name: binary_record(directory / name) for name in BINARIES}
    (directory / MANIFEST).write_text(json.dumps({**expected, "binaries": records},
                                                sort_keys=True) + "\n", encoding="utf-8")
    verify_files(directory, expected)
    verify_web(directory, sha)
    print("TOR_PRODUCTION_ARTIFACT_PACKED " + json.dumps(
        {"sha": sha, "run_id": expected["run_id"], "attempt": expected["run_attempt"],
         "binaries": records, "pack_ms": round((time.monotonic() - started) * 1000)},
        sort_keys=True), flush=True)


def complete_rows(payload, key):
    rows = payload.get(key)
    require(isinstance(rows, list) and len(rows) <= 100
            and type(payload.get("total_count")) is int
            and payload["total_count"] == len(rows)
            and all(isinstance(row, dict) for row in rows), "incomplete Actions pagination")
    return rows


def select(api, sha, lock):
    # Reuse the existing full exact-SHA, every-job CI auditor. Do not select
    # artifacts from PRs, older green runs, manual jobs, or another repository.
    report = collect(api, sha, pinned_main=True)
    require(report.get("ci_complete") is True, "full main CI incomplete")
    check = report["checks"][CI_NAME]
    require(check.get("state") == "verified" and check.get("workflow") == "tor-integration.yml",
            "unexpected verified workflow")
    run_id = number(check["run_id"])
    prefix = f"/repos/{REPO}/actions"
    run = api.get(f"{prefix}/runs/{run_id}")
    require(run.get("id") == run_id and run.get("name") == CI_NAME
            and run.get("path") == CI_PATH and run.get("event") == "push"
            and run.get("head_branch") == "main" and run.get("head_sha") == sha
            and run.get("status") == "completed" and run.get("conclusion") == "success",
            "wrong production workflow origin")
    repository = run.get("repository") or {}
    head_repository = run.get("head_repository") or {}
    repo_id = number(repository.get("id"))
    require(repository.get("full_name") == REPO and head_repository.get("full_name") == REPO
            and head_repository.get("id") == repo_id, "foreign workflow repository")
    attempt = number(run.get("run_attempt"))
    jobs = complete_rows(api.get(f"{prefix}/runs/{run_id}/jobs",
                                 {"filter": "latest", "per_page": 100}), "jobs")
    producer = [row for row in jobs if row.get("name") == JOB]
    require(len(producer) == 1 and producer[0].get("status") == "completed"
            and producer[0].get("conclusion") == "success", "missing successful producer")
    # When a different job alone is retried, GitHub may retain this job's
    # earlier successful attempt. Never guess an earlier attempt from a name.
    job_attempt = number(producer[0].get("run_attempt", attempt))
    require(job_attempt <= attempt, "producer attempt is newer than verified workflow")
    expected = identity(sha, run_id, job_attempt, "push", lock)
    rows = complete_rows(api.get(f"{prefix}/runs/{run_id}/artifacts",
                                 {"per_page": 100}), "artifacts")
    matches = [row for row in rows if row.get("name") == artifact_name(expected)]
    require(len(matches) <= 1, "duplicate production artifact")
    if not matches:
        return None, expected
    item = matches[0]
    validate_metadata(item, expected, repo_id)
    steps = producer[0].get("steps")
    require(isinstance(steps, list) and sum(
        isinstance(step, dict) and step.get("name") == UPLOAD_STEP
        and step.get("status") == "completed" and step.get("conclusion") == "success"
        for step in steps) == 1, "missing producer upload evidence")
    if item["expired"]:
        return None, expected
    return item, expected


def validate_metadata(item, expected, repo_id, *, diagnostic_head=None, diagnostic_branch=None):
    require(item.get("name") == artifact_name(expected), "artifact name differs")
    number(item.get("id"))
    require(0 < number(item.get("size_in_bytes")) <= MAX_ARCHIVE
            and type(item.get("expired")) is bool, "invalid artifact bounds")
    run = item.get("workflow_run") or {}
    if expected["event"] == "push":
        require(diagnostic_head is None and diagnostic_branch is None
                and run.get("head_sha") == expected["sha"]
                and run.get("head_branch") == "main", "artifact not from exact main push")
    else:
        # GitHub's PR run metadata may name the head commit while the actual
        # checkout/compiled binary is the synthetic merge commit (GITHUB_SHA).
        require(isinstance(diagnostic_head, str) and SHA.fullmatch(diagnostic_head)
                and isinstance(diagnostic_branch, str) and diagnostic_branch
                and run.get("head_sha") in (diagnostic_head, expected["sha"])
                and run.get("head_branch") == diagnostic_branch, "foreign PR diagnostic")
    require(run.get("id") == expected["run_id"]
            and run.get("repository_id") == repo_id and run.get("head_repository_id") == repo_id,
            "artifact workflow provenance differs")
    value = item.get("digest")
    require(isinstance(value, str) and value.startswith("sha256:")
            and HASH.fullmatch(value.removeprefix("sha256:")), "missing archive digest")


def extract(archive, directory, expected, expected_digest):
    require(regular(archive, MAX_ARCHIVE) > 0 and digest(archive) == expected_digest,
            "archive SHA256 mismatch")
    with zipfile.ZipFile(archive) as source:
        entries = source.infolist()
        allowed = {*inventory(expected), MANIFEST}
        require(len(entries) == len(allowed) and {e.filename for e in entries} == allowed,
                "unexpected ZIP inventory or duplicate")
        for entry in entries:
            limit = MAX_MANIFEST if entry.filename == MANIFEST else MAX_BINARY
            mode = (entry.external_attr >> 16) & 0xFFFF
            require(not entry.is_dir() and 0 < entry.file_size <= limit
                    and stat.S_IFMT(mode) in (0, stat.S_IFREG)
                    and not entry.flag_bits & 1, "unsafe ZIP entry")
        directory.mkdir(mode=0o700)
        for entry in entries:
            path = directory / entry.filename
            remaining = entry.file_size
            with source.open(entry) as reader, path.open("xb") as writer:
                while remaining:
                    chunk = reader.read(min(remaining, 1024 * 1024))
                    require(bool(chunk), "truncated archive entry")
                    writer.write(chunk)
                    remaining -= len(chunk)
                require(not reader.read(1), "oversized archive entry")
            path.chmod(0o600 if entry.filename == MANIFEST else 0o755)
    return verify_files(directory, expected)


def download(item, token, archive):
    # curl strips Authorization on cross-host redirects; never use
    # --location-trusted, arbitrary metadata URLs, or HTTP redirects.
    url = f"https://api.github.com/repos/{REPO}/actions/artifacts/{number(item['id'])}/zip"
    subprocess.run(["curl", "--disable", "--fail", "--silent", "--show-error",
                    "--location", "--proto", "=https", "--proto-redir", "=https",
                    "--connect-timeout", "10", "--max-time", "300", "--retry", "2",
                    "--max-filesize", str(MAX_ARCHIVE), "--header",
                    "Authorization: Bearer " + token, "--header",
                    "Accept: application/vnd.github+json", "--header",
                    "X-GitHub-Api-Version: 2022-11-28", "--output", str(archive), url],
                   check=True)
    require(regular(archive, MAX_ARCHIVE) == item["size_in_bytes"], "archive size differs")


def restore_binaries(root, verified, expected):
    target = root / "target/release"
    target.mkdir(parents=True, exist_ok=True)
    require(target.resolve() == target, "unsafe target directory")
    for name in inventory(expected):
        dest = target / name
        require(not dest.is_symlink() and (not dest.exists() or dest.is_file()),
                "unsafe binary destination")
        # No cross-filesystem rename assumptions for RUNNER_TEMP.
        with tempfile.NamedTemporaryFile(dir=target, prefix=".tor-artifact-", delete=False) as f:
            temporary = Path(f.name)
            try:
                with (verified / name).open("rb") as source:
                    shutil.copyfileobj(source, f)
                f.flush()
                temporary.chmod(0o755)
                os.replace(temporary, dest)
            finally:
                temporary.unlink(missing_ok=True)
        require(binary_record(dest) == binary_record(verified / name), "copied binary differs")


def fetch(root, sha, receipt):
    started = time.monotonic()
    platform_check()
    lock = checkout(root, sha)
    token = os.environ["GITHUB_TOKEN"]
    item, expected = select(GitHub(token), sha, lock)
    if item is None:
        print("TOR_PRODUCTION_ARTIFACT_MISSING: isolated rebuild required", flush=True)
        data = {"source": "rebuild", "sha": sha, "run_id": expected["run_id"]}
    else:
        if historical_maintenance(root, sha):
            expected["schema"] = "tor.production_ci.v1"
        with tempfile.TemporaryDirectory(prefix="tor-production-download-") as work:
            folder = Path(work)
            archive = folder / "artifact.zip"
            download(item, token, archive)
            verified = folder / "verified"
            records = extract(archive, verified, expected, item["digest"].removeprefix("sha256:"))
            verify_web(verified, sha)
            restore_binaries(root, verified, expected)
        data = {"source": "artifact", **expected, "artifact_id": item["id"],
                "archive_digest": item["digest"], "archive_bytes": item["size_in_bytes"],
                "fetch_ms": round((time.monotonic() - started) * 1000),
                "binaries": records}
        print("TOR_PRODUCTION_ARTIFACT_REUSED " + json.dumps(data, sort_keys=True), flush=True)
    receipt.write_text(json.dumps(data, sort_keys=True) + "\n", encoding="utf-8")
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
        out.write("source=" + data["source"] + "\n")


def roundtrip(root, sha, artifact_id, upload_digest):
    # Explicit same-run diagnostic only; not a production selection bypass.
    expected = local_identity(root, sha)
    require(expected["event"] == "pull_request", "roundtrip is PR diagnostic only")
    token = os.environ["GITHUB_TOKEN"]
    item = GitHub(token).get(f"/repos/{REPO}/actions/artifacts/{number(artifact_id)}")
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
    head = event["pull_request"]["head"]
    require(head["repo"]["full_name"] == REPO, "foreign diagnostic PR")
    validate_metadata(item, expected, int(os.environ["GITHUB_REPOSITORY_ID"]),
                      diagnostic_head=head["sha"], diagnostic_branch=head["ref"])
    require(item["id"] == artifact_id and not item["expired"]
            and item["digest"] == "sha256:" + upload_digest, "upload metadata digest differs")
    with tempfile.TemporaryDirectory(prefix="tor-production-roundtrip-") as work:
        folder = Path(work)
        archive = folder / "artifact.zip"
        download(item, token, archive)
        verified = folder / "verified"
        records = extract(archive, verified, expected, upload_digest)
        require(records == {name: binary_record(root / "target/release" / name, built=True)
                            for name in BINARIES}, "roundtrip changed tested executables")
        verify_web(verified, sha)
    print("TOR_PRODUCTION_ARTIFACT_ROUNDTRIP_OK", flush=True)


def verify_ready(root, sha, receipt):
    lock = checkout(root, sha)
    platform_check()
    data = json.loads(receipt.read_text(encoding="utf-8"))
    require(isinstance(data, dict) and data.get("sha") == sha
            and data.get("source") in ("artifact", "rebuild"), "missing release source receipt")
    legacy = data["source"] == "artifact" and historical_maintenance(root, sha)
    names = SITE_BINARIES if legacy else BINARIES
    records = {name: binary_record(root / "target/release" / name,
                                  built=data["source"] == "rebuild")
               for name in names}
    if data["source"] == "artifact":
        require(data.get("schema") == ("tor.production_ci.v1" if legacy else SCHEMA)
                and data.get("cargo_lock_sha256") == lock
                and data.get("binaries") == records, "artifact changed before signing")
    else:
        # Workflow reaches this only after the isolated rebuild tests pass.
        data.update(schema=SCHEMA, cargo_lock_sha256=lock, binaries=records, rebuild_tested=True)
        receipt.write_text(json.dumps(data, sort_keys=True) + "\n", encoding="utf-8")
    verify_web(root / "target/release", sha)
    print("TOR_PRODUCTION_ARTIFACT_READY source=" + data["source"], flush=True)


def verify_security(directory, sha, receipt):
    """Recheck the staged companion against the pre-cutover receipt."""
    data = json.loads(receipt.read_text(encoding="utf-8"))
    require(isinstance(data, dict) and SHA.fullmatch(sha) and data.get("sha") == sha
            and data.get("schema") == SCHEMA
            and (data.get("source") == "artifact" or
                 (data.get("source") == "rebuild" and data.get("rebuild_tested") is True))
            and isinstance(data.get("binaries"), dict) and set(data["binaries"]) == set(BINARIES)
            and data["binaries"]["tor-security"] == binary_record(directory / "tor-security"),
            "staged security executable differs from verified release")
    print("TOR_SECURITY_ARTIFACT_READY", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("pack", "fetch", "roundtrip", "verify-web", "verify-security"))
    parser.add_argument("--sha", required=True)
    parser.add_argument("--repo-root", type=Path, default=Path.cwd())
    parser.add_argument("--directory", type=Path)
    parser.add_argument("--receipt", type=Path)
    parser.add_argument("--artifact-id", type=int)
    parser.add_argument("--upload-digest")
    opts = parser.parse_args()
    try:
        root = opts.repo_root.resolve()
        if opts.command == "pack":
            pack(root, opts.sha, opts.directory)
        elif opts.command == "fetch":
            fetch(root, opts.sha, opts.receipt)
        elif opts.command == "roundtrip":
            roundtrip(root, opts.sha, opts.artifact_id, opts.upload_digest)
        elif opts.command == "verify-security":
            require(opts.directory and opts.receipt, "missing security verification inputs")
            verify_security(opts.directory, opts.sha, opts.receipt)
        else:
            verify_ready(root, opts.sha, opts.receipt)
        return 0
    except (EvidenceError, OSError, ValueError, KeyError, TypeError,
            zipfile.BadZipFile, subprocess.SubprocessError) as exc:
        # Never print token-bearing subprocess argv, signed URL or archive data.
        print("TOR_PRODUCTION_ARTIFACT_REFUSED: " +
              (str(exc) if isinstance(exc, EvidenceError) else type(exc).__name__),
              file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
