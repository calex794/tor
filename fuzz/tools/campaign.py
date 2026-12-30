#!/usr/bin/env python3
"""Independent daily libFuzzer campaigns; no raw failure details in public CI."""
import argparse
from datetime import date, datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import time
import tomllib

from coverage_report import ROOT, corpus_info, digest, write_json

SHARDS = 4
MAX_INPUT = 16384
MAX_FILES = 14150
MAX_CORPUS = 128 * 1024 * 1024
MAX_LOG = 64 * 1024 * 1024
SCHEMA = "tor_fuzz_campaign_v1"


def canonical_hash(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def targets():
    passports = json.loads((ROOT / "fuzz/manifests/targets-v1.json").read_text())
    names = [row["id"] for row in passports["targets"]]
    manifest = tomllib.loads((ROOT / "fuzz/Cargo.toml").read_text())
    bins = [row["name"] for row in manifest["bin"]]
    if (len(names) != len(set(names)) or len(bins) != len(set(bins))
            or set(names) != set(bins) or len(names) < SHARDS
            or any(not re.fullmatch(r"[a-z][a-z0-9_]*", x) for x in names)
            or passports["smoke"]["max_input_bytes"] != MAX_INPUT):
        raise ValueError("invalid or inconsistent campaign registry")
    return sorted(names)


def make_plan(names, profile, day, sha, run_id, attempt, lock_sha):
    if (profile not in ("pilot", "daily") or not re.fullmatch(r"[0-9a-f]{40}", sha)
            or not re.fullmatch(r"[0-9a-f]{64}", lock_sha)
            or not re.fullmatch(r"[1-9][0-9]*", run_id)
            or not re.fullmatch(r"[1-9][0-9]*", attempt)
            or len(names) != len(set(names)) or len(names) < SHARDS
            or any(not re.fullmatch(r"[a-z][a-z0-9_]*", n) for n in names)):
        raise ValueError("invalid campaign identity")
    weekday = date.fromisoformat(day).weekday()
    rows = []
    for i, name in enumerate(sorted(names)):
        seconds = 30 if profile == "pilot" else (3600 if i % 7 == weekday else 900)
        seed_material = f"{sha}:{run_id}:{attempt}:{name}"
        seed = int(hashlib.sha256(seed_material.encode()).hexdigest()[:8], 16) or 1
        rows.append({"target": name, "seconds": seconds, "seed": seed,
                     "runs": 10000 if profile == "pilot" else -1})
    loads = [0] * SHARDS
    lanes = [[] for _ in loads]
    for row in sorted(rows, key=lambda x: (-x["seconds"], x["target"])):
        lane = min(range(SHARDS), key=lambda x: (loads[x], x))
        lanes[lane].append(row)
        loads[lane] += row["seconds"]
    # Leave explicit headroom for compilation and uploads on hosted runners.
    if max(loads) > 160 * 60:
        raise ValueError("campaign exceeds shard time budget; review sharding")
    return {"schema": SCHEMA, "source_sha": sha, "lock_sha256": lock_sha,
            "profile": profile, "utc_day": day, "run_id": run_id, "attempt": attempt,
            "lanes": lanes, "planned_seconds": sum(loads), "lane_seconds": loads}


def checkout_sha():
    sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    if sha != os.environ["GITHUB_SHA"]:
        raise ValueError("checkout SHA mismatch")
    return sha


def read_plan(path):
    plan = json.loads(path.read_text())
    expected = make_plan(targets(), plan["profile"], plan["utc_day"], checkout_sha(),
                         os.environ["GITHUB_RUN_ID"], os.environ["GITHUB_RUN_ATTEMPT"],
                         digest(ROOT / "fuzz/Cargo.lock"))
    if expected != plan:
        raise ValueError("plan provenance or target budget mismatch")
    return plan


def corpus_summary(directory):
    info = corpus_info(directory, MAX_INPUT)
    return {"files": info["files"], "bytes": info["bytes"],
            "inventory_sha256": canonical_hash(info)}


def exceeds_budget(directory, log):
    if log.stat().st_size > MAX_LOG:
        return True
    if directory is None:
        return False
    count, total = 0, 0
    for p in directory.iterdir():
        # libFuzzer can replace or unlink corpus entries between listing and stat.
        # Only a vanished entry in the live corpus is transient. Do not mask
        # a missing corpus directory or any other filesystem error.
        try:
            size = p.stat().st_size
        except FileNotFoundError:
            if not directory.is_dir():
                raise
            continue
        count += 1
        total += size
        if count > MAX_FILES or total > MAX_CORPUS:
            return True
    return False


def execute(command, log, timeout, corpus=None):
    """Bound the entire process group, not only the cargo parent."""
    start = time.monotonic()
    stop = None
    with log.open("wb") as stream:
        proc = subprocess.Popen(command, cwd=ROOT, stdout=stream, stderr=subprocess.STDOUT,
                                start_new_session=True,
                                env=dict(os.environ, CARGO_NET_OFFLINE="true"))
        try:
            while proc.poll() is None:
                if time.monotonic() - start >= timeout:
                    stop = "outer_timeout"
                    break
                if exceeds_budget(corpus, log):
                    stop = "resource_budget"
                    break
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    pass
        finally:
            if proc.poll() is None:
                os.killpg(proc.pid, signal.SIGTERM)
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    os.killpg(proc.pid, signal.SIGKILL)
                    proc.wait()
    return stop, proc.returncode, round(time.monotonic() - start, 3)


def parse_log(text, rc, stop):
    """A potential crash is not a confirmed product defect."""
    if stop:
        return {"status": stop, "iterations": None}
    if rc != 0:
        candidate = bool(re.search(
            r"ERROR: (?:AddressSanitizer|libFuzzer)|panicked at|SUMMARY: (?:AddressSanitizer|UndefinedBehaviorSanitizer)",
            text))
        return {"status": "candidate_failure" if candidate else "execution_error",
                "iterations": None}
    matches = re.findall(r"^Done ([0-9]+) runs in ([0-9]+) second\(s\)$", text, re.MULTILINE)
    if len(matches) != 1 or int(matches[0][0]) <= 0:
        return {"status": "incomplete", "iterations": None}
    rows = re.findall(r"^#[0-9]+\s+DONE\s+cov:\s*([0-9]+)\s+ft:\s*([0-9]+)", text, re.MULTILINE)
    return {"status": "completed", "iterations": int(matches[0][0]),
            "engine_seconds": int(matches[0][1]),
            "coverage_edges": int(rows[-1][0]) if rows else None,
            "features": int(rows[-1][1]) if rows else None}


def failure_hashes(directory):
    if not directory.is_dir() or directory.is_symlink():
        return []
    return sorted({digest(p) for p in directory.iterdir()
                   if p.is_file() and not p.is_symlink() and p.stat().st_size <= MAX_INPUT})


def run_target(row, out, raw, toolchain):
    name = row["target"]
    stage = "setup"
    try:
        corpus = ROOT / "fuzz/corpus" / name
        failure_dir = ROOT / "fuzz/artifacts" / name
        if failure_dir.exists():
            raise ValueError("stale failure directory")
        stage = "corpus_before"
        record = {**row, "before": corpus_summary(corpus), "after": None,
                  "candidate_input_sha256": [], "raw_failure_retained": False}
        stage = "build"
        cargo = ["cargo", "+" + toolchain, "fuzz"]
        build_log = raw / (name + ".build.log")
        stop, rc, elapsed = execute(cargo + ["build", name, "--sanitizer", "address"],
                                    build_log, 1200)
        record["build_seconds"] = elapsed
        if stop or rc != 0:
            return {**record, "status": stop or "build_error", "iterations": None}
        stage = "run"
        log = raw / (name + ".run.log")
        stop, rc, elapsed = execute(
            cargo + ["run", name, "--sanitizer", "address", "--",
                     f"-seed={row['seed']}", f"-runs={row['runs']}",
                     f"-max_total_time={row['seconds']}", "-timeout=5",
                     f"-max_len={MAX_INPUT}", "-rss_limit_mb=1024"],
            log, row["seconds"] + 120, corpus)
        stage = "result"
        record.update({"elapsed_seconds": elapsed, "exit_code": rc})
        if log.stat().st_size > MAX_LOG:
            record.update({"status": "resource_budget", "iterations": None})
        else:
            record.update(parse_log(log.read_text(errors="replace"), rc, stop))
        if record["status"] == "completed":
            stage = "failure_fingerprints"
            if failure_hashes(failure_dir):
                record.update({"status": "candidate_failure", "iterations": None})
            else:
                stage = "corpus_after"
                record["after"] = corpus_summary(corpus)
                stage = "preserve_corpus"
                shutil.copytree(corpus, out / "corpus" / name)
        if record["status"] != "completed":
            stage = "failure_fingerprints"
            record["candidate_input_sha256"] = failure_hashes(failure_dir)
        return record
    except (ValueError, OSError, subprocess.SubprocessError) as exc:
        # Fixed stage labels and exception types only; never paths, raw
        # diagnostics, process output or counterexamples in public CI.
        return {**row, "status": "harness_error", "iterations": None,
                "error_type": type(exc).__name__, "error_stage": stage}


def run_shard(plan, shard, out, raw):
    out.mkdir(parents=True, exist_ok=False)
    (out / "corpus").mkdir()
    raw.mkdir(parents=True, exist_ok=False)
    passport = json.loads((ROOT / "fuzz/manifests/targets-v1.json").read_text())
    report = {"plan_sha256": canonical_hash(plan), "shard": shard, "targets": []}
    for row in plan["lanes"][shard]:
        record = run_target(row, out, raw, passport["engine"]["toolchain"])
        report["targets"].append(record)
        write_json(out / "report.json", report)
        print("FUZZ_CAMPAIGN_TARGET " + json.dumps(record, sort_keys=True), flush=True)
    return all(r["status"] == "completed" for r in report["targets"])


def assemble(plan, shards, replay, out):
    out.mkdir(parents=True, exist_ok=False)
    replay.mkdir(parents=True, exist_ok=False)
    (replay / "corpus").mkdir()
    (replay / "logs").mkdir()
    shutil.copyfile(ROOT / "fuzz/Cargo.lock", replay / "Cargo.lock")
    records, missing = [], []
    for i, expected in enumerate(plan["lanes"]):
        directory = shards / f"fuzz-campaign-shard-{i}"
        report_file = directory / "report.json"
        if not report_file.is_file():
            missing.extend(row["target"] for row in expected)
            continue
        report = json.loads(report_file.read_text())
        if report["plan_sha256"] != canonical_hash(plan) or report["shard"] != i:
            raise ValueError("shard provenance mismatch")
        if len(report["targets"]) != len(expected):
            raise ValueError("incomplete shard report")
        for row, record in zip(expected, report["targets"]):
            if any(record.get(k) != v for k, v in row.items()):
                raise ValueError("shard target mismatch")
            records.append(record)
            if record["status"] != "completed":
                continue
            name = row["target"]
            directory_target = directory / "corpus" / name
            if (record["after"] != corpus_summary(directory_target)
                    or type(record["iterations"]) is not int or record["iterations"] <= 0
                    or type(record["engine_seconds"]) is not int or record["engine_seconds"] < 0):
                raise ValueError("invalid successful target evidence")
            shutil.copytree(directory_target, replay / "corpus" / name)
            # Existing coverage collector consumes a single successful completion marker.
            (replay / "logs" / (name + ".log")).write_text(
                f"Done {record['iterations']} runs in {record['engine_seconds']} second(s)\n")
    candidates = sorted({f"{r['target']}:{h}" for r in records
                         for h in r.get("candidate_input_sha256", [])})
    complete = not missing and len(records) == sum(map(len, plan["lanes"])) and all(
        r["status"] == "completed" for r in records)
    result = {"plan": plan, "completed": complete, "missing_targets": missing,
              "successful_targets": sum(r["status"] == "completed" for r in records),
              "iterations_completed_targets": sum(r["iterations"] or 0 for r in records),
              "candidate_input_fingerprints": candidates,
              "confirmed_product_defects": None, "targets": records}
    write_json(out / "report.json", result)
    print("FUZZ_CAMPAIGN_SUMMARY " + json.dumps({
        "profile": plan["profile"], "source_sha": plan["source_sha"],
        "complete": complete, "iterations": result["iterations_completed_targets"],
        "successful_targets": result["successful_targets"],
        "candidate_inputs": len(candidates), "missing_targets": missing}), flush=True)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as f:
            f.write(f"## Fuzz campaign ({plan['profile']})\n\n"
                    f"Successful targets: {result['successful_targets']}/{sum(map(len, plan['lanes']))}\n\n"
                    f"Completed-target iterations: {result['iterations_completed_targets']}\n\n"
                    f"Candidate fingerprints: {len(candidates)} (not confirmed defects)\n\n"
                    "Raw crash inputs and logs are not published in the public repository.\n")
    return complete


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    planner = sub.add_parser("plan")
    planner.add_argument("--profile", choices=["pilot", "daily"], required=True)
    planner.add_argument("--out", type=Path, required=True)
    runner = sub.add_parser("run")
    runner.add_argument("--plan", type=Path, required=True)
    runner.add_argument("--shard", type=int, choices=range(SHARDS), required=True)
    runner.add_argument("--out", type=Path, required=True)
    runner.add_argument("--raw", type=Path, required=True)
    collector = sub.add_parser("assemble")
    collector.add_argument("--plan", type=Path, required=True)
    collector.add_argument("--shards", type=Path, required=True)
    collector.add_argument("--replay", type=Path, required=True)
    collector.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.command == "plan":
        plan = make_plan(targets(), args.profile, datetime.now(timezone.utc).date().isoformat(),
                         checkout_sha(), os.environ["GITHUB_RUN_ID"], os.environ["GITHUB_RUN_ATTEMPT"],
                         digest(ROOT / "fuzz/Cargo.lock"))
        args.out.parent.mkdir(parents=True, exist_ok=True)
        write_json(args.out, plan)
        print("FUZZ_CAMPAIGN_PLAN " + json.dumps(plan, sort_keys=True))
    elif args.command == "run":
        if not run_shard(read_plan(args.plan), args.shard, args.out, args.raw):
            raise SystemExit(1)
    elif not assemble(read_plan(args.plan), args.shards, args.replay, args.out):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
