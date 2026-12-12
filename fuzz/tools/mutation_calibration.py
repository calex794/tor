#!/usr/bin/env python3
"""Calibrate existing fuzz oracles against reversible, CI-only source mutants."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[2]
FUZZ = ROOT / "fuzz"
GROUPS = ("contracts", "imports", "storage")
CATALOGS = ("v1", "v2")
PANIC = re.compile(r"panicked at ([^\r\n]+)")
COMPLETE = re.compile(r"Done (\d+) runs in")
ENV = dict(os.environ, CARGO_NET_OFFLINE="true")


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def clean():
    if git("status", "--porcelain", "--untracked-files=no"):
        raise RuntimeError("tracked checkout must be clean")


def run(argv, log, timeout):
    with log.open("wb") as stream:
        try:
            rc = subprocess.run(argv, cwd=ROOT, env=ENV, stdout=stream,
                                stderr=subprocess.STDOUT, timeout=timeout).returncode
        except subprocess.TimeoutExpired:
            return {"status": "timeout"}
    text = log.read_text(encoding="utf-8", errors="replace")
    matches = COMPLETE.findall(text)
    panic = PANIC.search(text)
    return {
        "status": "exited", "exit": rc,
        "completed_runs": int(matches[-1]) if matches else None,
        "panic": panic.group(1).strip() if panic else None,
        "signal": "ERROR: libFuzzer: deadly signal" in text,
        "executed_file": bool(re.search(r"^Executed .+ in \d+ ms", text, re.MULTILINE)),
    }


def passed(result, campaign=False):
    return (result.get("exit") == 0 and not result.get("panic")
            and (not campaign or (result.get("completed_runs") or 0) > 0))


def assertion_crash(result, artifact):
    return (result.get("exit") == 77 and bool(result.get("panic"))
            and result.get("signal") is True
            and artifact.is_file() and not artifact.is_symlink())


def build(target, directory, log, engine, host):
    command = ["cargo", "+" + engine["toolchain"], "fuzz", "build", target,
               "--sanitizer", engine["sanitizer"], "--target", host,
               "--target-dir", str(directory)]
    result = run(command, log, 1200)
    binary = directory / host / "release" / target
    return result, binary if passed(result) and binary.is_file() else None


def execute(binary, source, directory, profile, label, replay=False):
    directory.mkdir()
    artifact = directory / "counterexample"
    arguments = [
        str(binary), "-seed=" + str(profile["seed"]),
        "-runs=" + str(1 if replay else profile["runs"]),
        "-max_total_time=" + str(profile["max_total_time_seconds"]),
        "-timeout=" + str(profile["per_input_timeout_seconds"]),
        "-max_len=" + str(profile["max_input_bytes"]),
        "-rss_limit_mb=" + str(profile["rss_limit_mib"]),
        "-error_exitcode=77", "-timeout_exitcode=70", "-oom_exitcode=71",
        "-exact_artifact_path=" + str(artifact), str(source),
    ]
    result = run(arguments, directory / "run.log", profile["outer_timeout_seconds"])
    result["label"] = label
    return result, artifact


def replace_once(original, before, after):
    a, b = before.encode(), after.encode()
    if a == b or original.count(a) != 1:
        raise ValueError("mutation must replace exactly one distinct anchor")
    return original.replace(a, b, 1)


def validated_cases(catalog):
    passports = json.loads((FUZZ / "manifests/targets-v1.json").read_text())
    target_rows = {row["id"]: row for row in passports["targets"]}
    actual = tomllib.loads((FUZZ / "Cargo.toml").read_text())
    if set(target_rows) != {row["name"] for row in actual["bin"]}:
        raise ValueError("fuzz target inventory mismatch")
    names = CATALOGS if catalog == "all" else (catalog,)
    if any(name not in CATALOGS for name in names):
        raise ValueError("unknown calibration catalogue")
    manifests = {}
    cases = []
    for name in names:
        path = FUZZ / "manifests" / f"mutation-calibration-{name}.json"
        data = json.loads(path.read_text())
        if data["schema"] != "tor_fuzz_mutation_calibration_v1":
            raise ValueError("mutation manifest schema")
        manifests[name] = sha(path)
        cases.extend(dict(case, catalog=name) for case in data["mutants"])
    seen = set()
    for case in cases:
        if (case["id"] in seen or not re.fullmatch(r"[a-z0-9-]+", case["id"])
                or case["group"] not in GROUPS
                or case["kind"] not in ("standard", "boundary")
                or case["target"] not in target_rows):
            raise ValueError("invalid mutation identity")
        seen.add(case["id"])
        path = ROOT / case["path"]
        if (not path.resolve().is_relative_to(ROOT) or path.is_symlink()
                or case["path"] not in target_rows[case["target"]]["coverage"]["scope"]
                or not case["path"].startswith("crates/")):
            raise ValueError("mutation outside approved production scope")
        replace_once(path.read_bytes(), case["before"], case["after"])
    return passports, cases, manifests


def calibrate(case, baseline, seeds, work, build_dir, engine, host, profile, lock):
    path = ROOT / case["path"]
    original = path.read_bytes()
    result = {key: case[key] for key in ("id", "target", "kind", "property", "path", "catalog")}
    result["original_sha256"] = sha(path)
    directory = work / case["id"]
    directory.mkdir()
    corpus = directory / "corpus"
    shutil.copytree(seeds, corpus)
    try:
        path.write_bytes(replace_once(original, case["before"], case["after"]))
        result["mutated_sha256"] = sha(path)
        if git("diff", "--name-only") != case["path"]:
            raise RuntimeError("unexpected source changes before build")
        build_result, binary = build(case["target"], build_dir,
                                     directory / "build.log", engine, host)
        result["build"] = build_result
        if binary is None:
            result["outcome"] = "inconclusive_build"
            return result
        result["binary_sha256"] = sha(binary)
        if result["binary_sha256"] == sha(baseline):
            result["outcome"] = "inconclusive_identical_binary"
            return result
        trial, artifact = execute(binary, corpus, directory / "trial", profile, "mutant")
        result["trial"] = trial
        if passed(trial, campaign=True):
            result["outcome"] = "survived"
            return result
        if not assertion_crash(trial, artifact):
            result["outcome"] = "inconclusive_execution"
            return result
        result["counterexample_sha256"] = sha(artifact)
        result["counterexample_bytes"] = artifact.stat().st_size
        seed_hashes = {sha(item) for item in seeds.iterdir() if item.is_file()}
        result["discovery"] = ("initial_input" if artifact.stat().st_size == 0
                               or sha(artifact) in seed_hashes else "new_input")
        replay, replay_artifact = execute(binary, artifact, directory / "replay-mutant",
                                          profile, "mutant_replay", True)
        result["replay_mutant"] = replay
        # File-mode libFuzzer replay can omit writing a second crash artifact.
        # The exact saved input is passed as a file, and the same panic must recur.
        replay_matches = (replay.get("exit") == 77 and replay.get("signal") is True
                          and replay.get("panic") == trial["panic"]
                          and sha(artifact) == result["counterexample_sha256"])
        if replay_artifact.exists():
            replay_matches = (replay_matches and replay_artifact.is_file()
                              and not replay_artifact.is_symlink()
                              and sha(replay_artifact) == sha(artifact))
        if not replay_matches:
            result["outcome"] = "inconclusive_replay"
            return result
    finally:
        path.write_bytes(original)
        if sha(FUZZ / "Cargo.lock") != lock:
            raise RuntimeError("fuzz lock changed")
        clean()
    control, _ = execute(baseline, artifact, directory / "replay-original",
                         profile, "original_replay", True)
    result["replay_original"] = control
    verified = (passed(control) and control.get("executed_file")
                and sha(artifact) == result["counterexample_sha256"])
    result["outcome"] = "killed" if verified else "inconclusive_original_replay"
    return result


def summarize(results):
    counts = {}
    for kind in ("standard", "boundary"):
        rows = [r for r in results if r["kind"] == kind]
        killed = sum(r["outcome"] == "killed" for r in rows)
        survived = sum(r["outcome"] == "survived" for r in rows)
        counts[kind] = {"selected": len(rows), "killed": killed, "survived": survived,
                        "inconclusive": len(rows) - killed - survived}
    return counts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--group", choices=GROUPS, required=True)
    parser.add_argument("--catalog", choices=(*CATALOGS, "all"), default="v1")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if os.environ.get("GITHUB_ACTIONS") != "true":
        raise RuntimeError("mutation campaign requires a disposable GitHub Actions checkout")
    clean()
    temp = Path(os.environ["RUNNER_TEMP"]).resolve()
    work = args.output.resolve()
    if not work.is_relative_to(temp) or work == temp:
        raise ValueError("output must be below runner temporary directory")
    work.mkdir(parents=True)
    passports, cases, manifests = validated_cases(args.catalog)
    engine, profile = passports["engine"], passports["smoke"]
    version = subprocess.check_output(["rustc", "+" + engine["toolchain"],
                                       "--version", "--verbose"], text=True)
    host = re.search(r"^host: (\S+)$", version, re.MULTILINE).group(1)
    build_dir = temp / "mutation-build"
    originals = temp / "mutation-originals"
    originals.mkdir()
    seed_dir = temp / "mutation-seeds"
    module_spec = importlib.util.spec_from_file_location("seed_corpus", FUZZ / "seed_corpus.py")
    seed_module = importlib.util.module_from_spec(module_spec)
    module_spec.loader.exec_module(seed_module)
    seed_module.seed(seed_dir)
    lock = sha(FUZZ / "Cargo.lock")
    results = []
    report = {"schema": "tor_fuzz_mutation_result_v1", "group": args.group,
              "source_sha": git("rev-parse", "HEAD"), "lock_sha256": lock,
              "rustc_version": version.strip(), "engine": engine,
              "profile": profile, "catalogs": manifests, "baselines": {}, "mutants": results}
    selected = [case for case in cases if case["group"] == args.group]
    for target in sorted({case["target"] for case in selected}):
        rows = [case for case in selected if case["target"] == target]
        baseline_dir = work / ("baseline-" + target)
        baseline_dir.mkdir()
        clean()
        build_result, binary = build(target, build_dir, baseline_dir / "build.log", engine, host)
        record = {"build": build_result}
        report["baselines"][target] = record
        ok = False
        if binary:
            original = originals / target
            shutil.copy2(binary, original)
            record["binary_sha256"] = sha(original)
            corpus = baseline_dir / "corpus"
            shutil.copytree(seed_dir / target, corpus)
            trial, _ = execute(original, corpus, baseline_dir / "trial", profile, "original")
            record["trial"] = trial
            ok = passed(trial, campaign=True)
        for case in rows:
            if ok:
                result = calibrate(case, original, seed_dir / target, work, build_dir,
                                   engine, host, profile, lock)
            else:
                result = {key: case[key] for key in ("id", "target", "kind", "property", "path", "catalog")}
                result["outcome"] = "inconclusive_baseline"
            results.append(result)
            print("FUZZ-MUTANT " + json.dumps(result, sort_keys=True), flush=True)
            report["counts"] = summarize(results)
            report["counts_by_catalog"] = {
                name: summarize([row for row in results if row["catalog"] == name])
                for name in manifests
            }
            (work / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    clean()
    if sha(FUZZ / "Cargo.lock") != lock:
        raise RuntimeError("fuzz lock changed")
    print("FUZZ-MUTATION-COMPLETE " + json.dumps(report["counts"], sort_keys=True), flush=True)
    print("FUZZ-MUTATION-BY-CATALOG " + json.dumps(report["counts_by_catalog"], sort_keys=True), flush=True)
    # A surviving mutant is evidence, not an infrastructure success claim.
    # An inconclusive run must be visibly unsuccessful.
    if any(row["outcome"].startswith("inconclusive") for row in results):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
