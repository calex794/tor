#!/usr/bin/env python3
"""Collect Rust coverage from existing isolated PG and MinIO runtime suites.

This collector runs only after successful existing test steps. It neither
starts tests nor changes their arguments. The runner must be fresh, with
coverage instrumentation installed before the first Rust build.
"""
import argparse
import os
from pathlib import Path
import re
import subprocess

from global_coverage_inventory import ROOT, inventory
from global_coverage_rust_tests import collect_evidence, llvm_tools

PROFILES = ("postgres:foundation", "postgres:reading", "postgres:commerce",
            "minio:storage", "minio:cover", "minio:paid", "minio:free", "minio:import",
            "postgres:analytics", "postgres:rec-current", "postgres:rec-historical")
MAP_SECTION = re.compile(r"(?:^|\s)(?:__llvm_covmap|\.llvm_covmap)(?:\s|$)")


def binary_directories(root):
    """Include Cargo's custom build/out test executable locations."""
    target = root / "target"
    if target.is_symlink() or not target.is_dir():
        raise ValueError("invalid coverage target directory")
    for profile in ("debug", "release"):
        base = target / profile
        for directory in (base, base / "deps", base / "examples"):
            if directory.is_dir() and not directory.is_symlink():
                yield directory
        build = base / "build"
        if not build.is_dir() or build.is_symlink():
            continue
        # The repository's test binaries may live under build/<crate>/<hash>/out,
        # as well as Cargo's usual build/<crate>-<hash>/out. Bound traversal to
        # these two layouts; never execute build scripts or follow symlinks.
        for first in sorted(build.iterdir()):
            if first.is_symlink() or not first.is_dir():
                continue
            out = first / "out"
            if out.is_dir() and not out.is_symlink():
                yield out
            for second in sorted(first.iterdir()):
                if second.name == "out" or second.is_symlink() or not second.is_dir():
                    continue
                out = second / "out"
                if out.is_dir() and not out.is_symlink():
                    yield out


def binaries(root):
    result = {}
    target = root / "target"
    for directory in binary_directories(root):
        if not directory.resolve().is_relative_to(target.resolve()):
            raise ValueError("coverage directory escapes target")
        for path in directory.iterdir():
            if path.is_symlink() or not path.is_file() or not os.access(path, os.X_OK):
                continue
            if not path.resolve().is_relative_to(target.resolve()):
                raise ValueError("coverage binary escapes target")
            with path.open("rb") as stream:
                if stream.read(4) != b"\x7fELF":
                    continue
            stat = path.stat()
            key = (stat.st_dev, stat.st_ino)
            if key in result:
                continue
            sections = subprocess.check_output(["readelf", "-SW", str(path)], text=True)
            if MAP_SECTION.search(sections):
                result[key] = path.resolve()
    if not result:
        raise ValueError("no instrumented ELF test/server binaries")
    return sorted(result.values())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", choices=PROFILES, required=True)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    work = args.work.resolve()
    raw = work / "raw"
    if os.environ.get("RUSTFLAGS") != "-C instrument-coverage":
        raise ValueError("instrumentation missing")
    if os.environ.get("LLVM_PROFILE_FILE") != str(raw / "%m-%p.profraw"):
        raise ValueError("unexpected raw profile path")
    if not raw.is_dir() or raw.is_symlink() or (work / "test.profdata").exists():
        raise ValueError("missing or stale coverage work")
    rustc, llvm = llvm_tools()
    collect_evidence(inventory(), "tests:" + args.profile,
                     binaries(ROOT), raw, work, llvm, {
        "rustc": rustc, "runtime_profile": args.profile,
        "suite": "existing disposable runtime acceptance",
        "ignored_tests_included": True,
        "note": "Successful existing isolated PG/MinIO acceptance. Foundation also includes ordinary tests on manual dispatch. Only available instrumented binaries and flushed profiles are measured; env-cleared or forcibly terminated subprocesses may not contribute. No blanket ignored tests or live services.",
    }, args.output)


if __name__ == "__main__":
    main()
