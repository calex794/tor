#!/usr/bin/env python3
"""Instrument the existing workspace test command with the pinned Rust LLVM."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess

from global_coverage_inventory import ROOT, inventory
from global_coverage_report import line_rows, llvm_summary, make_evidence, parse_lcov

PROFILES = {
    "default": [],
    "s3": ["--features", "tor-web/s3-covers,tor-web/s3-paid,tor-web/s3-free,tor-web/s3-chapter-import"],
}


def capture(args, **kwargs):
    return subprocess.check_output(args, cwd=ROOT, text=True, **kwargs)


def test_run(command, env, package_ids):
    objects = {}
    summaries = []
    with subprocess.Popen(command, cwd=ROOT, env=env, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8") as process:
        assert process.stdout is not None
        for line in process.stdout:
            try:
                data = json.loads(line)
            except ValueError:
                print(line, end="", flush=True)
                if line.startswith("test result:"):
                    summaries.append(line.strip())
                continue
            if not isinstance(data, dict):
                continue
            if data.get("reason") == "compiler-message":
                rendered = data.get("message", {}).get("rendered")
                if rendered:
                    print(rendered, end="", flush=True)
            if (data.get("reason") == "compiler-artifact" and data.get("package_id") in package_ids
                    and data.get("executable")):
                path = Path(data["executable"]).resolve()
                if not path.is_relative_to(ROOT / "target") or not path.is_file():
                    raise ValueError("unexpected test binary path")
                stat = path.stat()
                objects[(stat.st_dev, stat.st_ino)] = path
        if process.wait():
            raise RuntimeError("instrumented workspace tests failed")
    if not objects or not summaries or not any("test result: ok." in line for line in summaries):
        raise ValueError("missing test execution or binary evidence")
    return sorted(objects.values()), summaries


def collect_evidence(inv, profile, objects, raw, work, llvm, provenance, output):
    allowed = {row["path"] for row in inv["files"] if row["category"] == "rust_src"}
    profiles = sorted(raw.glob("*.profraw"))
    if not objects or not profiles or any(not path.is_file() for path in profiles):
        raise ValueError("missing coverage binaries or raw profiles")
    merged = work / "test.profdata"
    subprocess.run([str(llvm / "llvm-profdata"), "merge", "-sparse",
                    *map(str, profiles), "-o", str(merged)], cwd=ROOT, check=True)
    command_cov = [str(llvm / "llvm-cov"), "export", str(objects[0]),
                   "-instr-profile=" + str(merged)]
    command_cov.extend(arg for path in objects[1:] for arg in ("-object", str(path)))
    command_cov.append("-ignore-filename-regex=/.cargo/registry/|/.cargo/git/|/rustc/")
    summary_aliases, lcov_aliases = {}, {}
    summary = llvm_summary(json.loads(capture(command_cov + ["-summary-only"])),
                           ROOT, allowed, summary_aliases)
    lines = line_rows(parse_lcov(capture(command_cov + ["-format=lcov"]),
                                ROOT, allowed, lcov_aliases))
    if not any(row["covered"] for row in lines.values()):
        raise ValueError("no executed TOR source lines")
    provenance = {
        **provenance, "source_sha": inv["source_sha"],
        "llvm_cov": capture([str(llvm / "llvm-cov"), "--version"]).strip(),
        "lock_sha256": hashlib.sha256((ROOT / "Cargo.lock").read_bytes()).hexdigest(),
        "workflow_run_id": os.environ.get("GITHUB_RUN_ID"),
        "binary_count": len(objects), "raw_profile_count": len(profiles),
        "llvm_summary_aliases": summary_aliases, "lcov_aliases": lcov_aliases,
    }
    output.parent.mkdir(parents=True, exist_ok=True)
    evidence = make_evidence(inv, profile, lines, summary, provenance)
    output.write_text(json.dumps(evidence, indent=2, ensure_ascii=False) + "\n")
    subprocess.run(["git", "diff", "--exit-code", "HEAD"], cwd=ROOT, check=True)
    print("GLOBAL_TEST_COVERAGE " + json.dumps({
        "profile": profile, "test_binaries": len(objects), "raw_profiles": len(profiles),
        "mapped_files": len(lines), "summary_alias_files": len(summary_aliases),
        "lcov_alias_files": len(lcov_aliases),
        "test_summaries": len(provenance.get("test_summaries", [])),
    }, sort_keys=True), flush=True)


def llvm_tools():
    rustc = capture(["rustc", "--version", "--verbose"])
    host = re.search(r"^host: (\S+)$", rustc, re.MULTILINE).group(1)
    sysroot = capture(["rustc", "--print", "sysroot"]).strip()
    return rustc, Path(sysroot) / "lib/rustlib" / host / "bin"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", choices=PROFILES, required=True)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    work = args.work.resolve()
    if work.exists():
        raise ValueError("refusing stale coverage work")
    work.mkdir(parents=True)
    raw = work / "raw"
    raw.mkdir()
    inv = inventory()
    meta = json.loads(capture(["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"]))
    if Path(meta["target_directory"]).resolve() != ROOT / "target":
        raise ValueError("unexpected Cargo target directory")
    rustc, llvm = llvm_tools()
    env = dict(os.environ, RUSTFLAGS="-C instrument-coverage",
               LLVM_PROFILE_FILE=str(raw / "%m-%p.profraw"), CARGO_INCREMENTAL="0",
               CARGO_PROFILE_DEV_DEBUG="0", CARGO_PROFILE_TEST_DEBUG="0", CARGO_TERM_COLOR="never")
    env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    command = ["cargo", "test", "--workspace", "--all-targets", "--locked",
               "--message-format=json", *PROFILES[args.profile]]
    objects, summaries = test_run(command, env, set(meta["workspace_members"]))
    collect_evidence(inv, "tests:" + args.profile, objects, raw, work, llvm, {
        "command": command, "rustc": rustc, "test_summaries": summaries,
        "ignored_tests_included": False,
        "note": "All-targets nonignored Rust tests; no PG/MinIO/browser acceptance claimed.",
    }, args.output)


if __name__ == "__main__":
    main()
