#!/usr/bin/env python3
"""Replay the same-run synthetic corpus and report TOR-owned source coverage.

Never infer whole-project coverage from linked code or sum overlapping
targets as if they were disjoint. No dependency source is exported.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[2]
METRICS = ("functions", "regions", "lines", "branches")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def owned_source(filename, root):
    root = root.resolve()
    raw = Path(filename)
    candidates = [raw] if raw.is_absolute() else [root / raw, root / "fuzz" / raw]
    matches = set()
    for candidate in candidates:
        resolved = candidate.resolve()
        if not resolved.is_relative_to(root) or not resolved.is_file():
            continue
        rel = resolved.relative_to(root)
        if len(rel.parts) >= 4 and rel.parts[0] == "crates" and rel.parts[2] == "src" and rel.suffix == ".rs":
            matches.add(rel.as_posix())
    if len(matches) > 1:
        raise ValueError(f"ambiguous coverage source: {filename}")
    return next(iter(matches), None)


def counts(summary):
    result = {}
    for metric in METRICS:
        if metric not in summary:
            if metric == "branches":
                continue
            raise ValueError(f"missing LLVM metric: {metric}")
        item = summary[metric]
        count, covered = item["count"], item["covered"]
        if type(count) is not int or type(covered) is not int or not 0 <= covered <= count:
            raise ValueError(f"invalid LLVM counts: {metric}")
        result[metric] = {"covered": covered, "count": count}
    return result


def aggregate(rows):
    result = {}
    for metric in METRICS:
        if not rows or any(metric not in row["metrics"] for row in rows):
            result[metric] = None
            continue
        count = sum(row["metrics"][metric]["count"] for row in rows)
        covered = sum(row["metrics"][metric]["covered"] for row in rows)
        result[metric] = {"covered": covered, "count": count,
                          "percent": round(covered * 100 / count, 3) if count else None}
    return result


def summarize(export, scope, root):
    if export.get("type") != "llvm.coverage.json.export" or len(export.get("data", [])) != 1:
        raise ValueError("unexpected LLVM export format")
    owned = {}
    excluded = 0
    for entry in export["data"][0]["files"]:
        path = owned_source(entry["filename"], root)
        if path is None:
            excluded += 1
            continue
        if path in owned:
            raise ValueError(f"duplicate normalized LLVM source: {path}")
        owned[path] = {"path": path, "metrics": counts(entry["summary"])}
    expected = sorted(set(scope))
    if not expected or any(owned_source(path, root) != path for path in expected):
        raise ValueError("invalid passport coverage scope")
    selected = [owned[path] for path in expected if path in owned]
    if not selected or not any(row["metrics"]["lines"]["covered"] for row in selected):
        raise ValueError("no executed TOR source lines in target scope")
    return {
        "llvm_export_version": export["version"],
        "owned_files": [owned[path] for path in sorted(owned)],
        "excluded_non_owned_files": excluded,
        "linked_tor_totals": aggregate(list(owned.values())),
        "passport_scope": expected,
        "scope_totals": aggregate(selected),
        "scope_files_without_llvm_mapping": [path for path in expected if path not in owned],
        "scope_files_without_executable_lines": [
            row["path"] for row in selected if not row["metrics"]["lines"]["count"]
        ],
    }


def filter_lcov(raw, root):
    result = []
    seen = set()
    record = []
    for line in raw.splitlines():
        if line.startswith("TN:") and not record:
            continue
        record.append(line)
        if line != "end_of_record":
            continue
        filenames = [part[3:] for part in record if part.startswith("SF:")]
        if len(filenames) != 1:
            raise ValueError("invalid LCOV source record")
        path = owned_source(filenames[0], root)
        if path is not None:
            if path in seen:
                raise ValueError(f"duplicate LCOV source: {path}")
            seen.add(path)
            result.extend("SF:" + path if part.startswith("SF:") else part for part in record)
        record = []
    if record or not seen:
        raise ValueError("incomplete or empty owned LCOV export")
    return "\n".join(result) + "\n"


def corpus_info(directory, maximum):
    if directory.is_symlink() or not directory.is_dir():
        raise ValueError("missing or unsafe corpus directory")
    files = sorted(directory.iterdir())
    if not files or len(files) > 14_150:
        raise ValueError("empty or oversized corpus")
    fingerprints = []
    total = 0
    for file in files:
        if file.is_symlink() or not file.is_file():
            raise ValueError("corpus contains nonregular input")
        if not re.fullmatch(r"(?:seed-\d{3}|[0-9a-f]{40})", file.name):
            raise ValueError("unexpected corpus filename")
        size = file.stat().st_size
        if not 0 <= size <= maximum:
            raise ValueError("corpus input exceeds smoke cap")
        total += size
        if total > 128 * 1024 * 1024:
            raise ValueError("corpus aggregate exceeds replay budget")
        fingerprints.append({"name": file.name, "bytes": size, "sha256": digest(file)})
    return {"files": len(files), "bytes": total, "inputs": fingerprints}


def run(argv, timeout, capture=False, env=None):
    return subprocess.run(argv, cwd=ROOT, timeout=timeout, check=True,
                          text=True, capture_output=capture, env=env).stdout


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--artifact", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--build", type=Path, required=True)
    args = parser.parse_args()
    artifact, output, build = (path.resolve() for path in (args.artifact, args.output, args.build))
    output.mkdir(parents=True, exist_ok=True)
    passports = json.loads((ROOT / "fuzz/manifests/targets-v1.json").read_text())
    manifest = tomllib.loads((ROOT / "fuzz/Cargo.toml").read_text())
    rows = passports["targets"]
    names = {row["id"] for row in rows}
    if len(rows) != len(names) or names != {item["name"] for item in manifest["bin"]}:
        raise ValueError("passport/manifest mismatch")
    if any(not re.fullmatch(r"[a-z][a-z0-9_]*", name) for name in names):
        raise ValueError("invalid target name")
    locked = ROOT / "fuzz/Cargo.lock"
    downloaded = artifact / "Cargo.lock"
    if downloaded.is_symlink() or not downloaded.is_file() or digest(locked) != digest(downloaded):
        raise ValueError("same-run artifact lock mismatch")
    corpus = artifact / "corpus"
    if corpus.is_symlink() or {p.name for p in corpus.iterdir()} != names:
        raise ValueError("same-run corpus target mismatch")
    engine = passports["engine"]
    toolchain = engine["toolchain"]
    version = run(["rustc", "+" + toolchain, "--version", "--verbose"], 30, True)
    host = re.search(r"^host: (\S+)$", version, re.MULTILINE).group(1)
    sysroot = run(["rustc", "+" + toolchain, "--print", "sysroot"], 30, True).strip()
    llvm = Path(sysroot) / "lib/rustlib" / host / "bin"
    cargo = ["cargo", "+" + toolchain, "fuzz"]
    fuzz_version = run(cargo + ["--version"], 30, True).strip()
    if fuzz_version != "cargo-fuzz " + engine["cargo_fuzz_version"]:
        raise ValueError("cargo-fuzz version mismatch")
    llvm_version = run([str(llvm / "llvm-cov"), "--version"], 30, True)
    profdata_version = run([str(llvm / "llvm-profdata"), "--version"], 30, True)
    sha = run(["git", "rev-parse", "HEAD"], 30, True).strip()
    env = dict(os.environ, CARGO_NET_OFFLINE="true")
    report = {
        "schema": "tor_fuzz_source_coverage_v1",
        "source_sha": sha,
        "workflow_run_id": os.environ.get("GITHUB_RUN_ID"),
        "lock_sha256": digest(locked),
        "toolchain": toolchain,
        "rustc_version": version.strip(),
        "cargo_fuzz_version": fuzz_version,
        "llvm_cov_version": llvm_version.strip(),
        "llvm_profdata_version": profdata_version.strip(),
        "sanitizer": engine["sanitizer"],
        "limitations": [
            "Per-target replay of successful same-run synthetic corpus, not all campaign executions.",
            "Only mapped TOR crate source; missing files and zero denominators are not zero-percent coverage.",
            "File-level sums, not whole-project or cross-target union coverage.",
            "Deterministic release-library controls and database/browser tests excluded.",
            "Branch metrics may be absent or have zero denominator with this instrumentation.",
        ],
        "targets": [],
    }
    for row in rows:
        name = row["id"]
        directory = corpus / name
        info = corpus_info(directory, passports["smoke"]["max_input_bytes"])
        log = (artifact / "logs" / (name + ".log")).read_text(encoding="utf-8")
        completed = re.findall(r"Done (\d+) runs in", log)
        if len(completed) != 1 or int(completed[0]) <= 0:
            raise ValueError(f"missing completed smoke evidence: {name}")
        profile = ROOT / "fuzz/coverage" / name / "coverage.profdata"
        if profile.parent.exists():
            raise ValueError("refusing stale coverage directory")
        print(f"FUZZ-07 replay {name}: {info['files']} files; smoke runs {completed[0]}", flush=True)
        run(cargo + ["coverage", name, str(directory), "--target", host,
                     "--target-dir", str(build), "--sanitizer", engine["sanitizer"],
                     "--", "-timeout=5", "-rss_limit_mb=1024"], 900, env=env)
        binary = build / host / "release" / name
        if not binary.is_file() or not profile.is_file() or not profile.stat().st_size:
            raise ValueError(f"missing exact coverage binary/profile: {name}")
        command = [str(llvm / "llvm-cov"), "export", str(binary),
                   "-instr-profile=" + str(profile)]
        raw = json.loads(run(command + ["-summary-only"], 120, True))
        summary = summarize(raw, row["coverage"]["scope"], ROOT)
        lcov = filter_lcov(run(command + ["-format=lcov"], 120, True), ROOT)
        (output / (name + ".lcov")).write_text(lcov, encoding="utf-8")
        record = {"target": name, "smoke_runs": int(completed[0]),
                  "corpus": info, **summary}
        write_json(output / (name + ".json"), record)
        report["targets"].append(record)
        print("FUZZ-07_TARGET " + json.dumps({
            "target": name, "corpus_files": info["files"],
            "scope_totals": summary["scope_totals"],
            "unmapped": summary["scope_files_without_llvm_mapping"],
        }, sort_keys=True), flush=True)
        write_json(output / "partial.json", report)
    if {row["target"] for row in report["targets"]} != names:
        raise ValueError("incomplete coverage report")
    run(["git", "diff", "--exit-code", "--", "Cargo.toml", "Cargo.lock", "fuzz/Cargo.lock"], 30)
    write_json(output / "report.json", report)
    (output / "partial.json").unlink()
    print("FUZZ-07_COMPLETE " + json.dumps({"targets": len(names), "source_sha": sha}), flush=True)


if __name__ == "__main__":
    main()
