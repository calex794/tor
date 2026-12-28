#!/usr/bin/env python3
"""Validate, minimize and restore only synthetic target-specific corpora."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import sys
import tempfile

from coverage_report import ROOT, corpus_info, digest, run, write_json

SCHEMA = "tor_fuzz_corpus_snapshot_v1"
MAX_SAVED_FILES = 4096
MAX_SAVED_BYTES = 32 * 1024 * 1024
MAX_SNAPSHOT_BYTES = 128 * 1024 * 1024


def configuration():
    data = json.loads((ROOT / "fuzz/manifests/targets-v1.json").read_text())
    targets = {row["id"]: row["corpus_schema"] for row in data["targets"]}
    if len(targets) != len(data["targets"]) or any(
        not re.fullmatch(r"[a-z][a-z0-9_]*", name) for name in targets
    ):
        raise ValueError("invalid target registry")
    return {"schema": SCHEMA, "targets": targets,
            "engine": data["engine"], "max_input_bytes": data["smoke"]["max_input_bytes"],
            "lock_sha256": digest(ROOT / "fuzz/Cargo.lock")}


def identity(config):
    return hashlib.sha256(json.dumps(config, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def inventory(corpus, config, saved=False):
    if corpus.is_symlink() or not corpus.is_dir() or {
        p.name for p in corpus.iterdir()
    } != set(config["targets"]):
        raise ValueError("unexpected corpus directories")
    result = {name: corpus_info(corpus / name, config["max_input_bytes"])
              for name in sorted(config["targets"])}
    if saved and (any(item["files"] > MAX_SAVED_FILES or item["bytes"] > MAX_SAVED_BYTES
                      for item in result.values())
                  or sum(item["bytes"] for item in result.values()) > MAX_SNAPSHOT_BYTES):
        raise ValueError("saved corpus exceeds retention budget; retain previous snapshot")
    return result


def validate_snapshot(snapshot, config):
    if snapshot.is_symlink() or not snapshot.is_dir() or {
        p.name for p in snapshot.iterdir()
    } != {"manifest.json", "corpus"}:
        raise ValueError("invalid snapshot layout")
    manifest = snapshot / "manifest.json"
    if manifest.is_symlink() or not manifest.is_file() or manifest.stat().st_size > 16 * 1024 * 1024:
        raise ValueError("invalid snapshot manifest")
    data = json.loads(manifest.read_text())
    if data["configuration"] != config or data["compatibility"] != identity(config):
        raise ValueError("incompatible snapshot")
    if not re.fullmatch(r"[0-9a-f]{40}", data["source_sha"]):
        raise ValueError("invalid snapshot provenance")
    actual = inventory(snapshot / "corpus", config, saved=True)
    if actual != data["inventory"] or set(data["selection"]) != set(config["targets"]):
        raise ValueError("snapshot inventory mismatch")
    if any(value not in {"minimized", "original_preserved"} for value in data["selection"].values()):
        raise ValueError("invalid corpus selection")
    return actual


def restore(snapshot, destination, config):
    if not snapshot.exists():
        print("FUZZ-08_RESTORE cache_miss; retain fresh synthetic seeds", flush=True)
        return
    source = validate_snapshot(snapshot, config)
    inventory(destination, config)
    # Verify everything before copying; never overwrite existing seed bytes.
    for name in sorted(config["targets"]):
        for item in source[name]["inputs"]:
            target = destination / name / item["name"]
            if target.exists() and digest(target) != item["sha256"]:
                raise ValueError("corpus filename collision with different bytes")
    added = 0
    for name in sorted(config["targets"]):
        directory = destination / name
        existing = {digest(path) for path in directory.iterdir()}
        for item in source[name]["inputs"]:
            if item["sha256"] in existing:
                continue
            shutil.copyfile(snapshot / "corpus" / name / item["name"], directory / item["name"])
            existing.add(item["sha256"])
            added += 1
    print("FUZZ-08_RESTORE " + json.dumps({"added": added, "targets": len(source)}), flush=True)


def covered_lines(path):
    result = set()
    source = None
    for line in path.read_text().splitlines():
        if line.startswith("SF:"):
            source = line[3:]
        elif line.startswith("DA:"):
            number, count, *_ = line[3:].split(",")
            if source is None:
                raise ValueError("LCOV line without source")
            if int(count) > 0:
                result.add((source, int(number)))
        elif line == "end_of_record":
            source = None
    if not result:
        raise ValueError("no covered lines")
    return result


def preserves_coverage(before, after, before_lcov, after_lcov):
    if not covered_lines(before_lcov) <= covered_lines(after_lcov):
        return False
    new = {item["path"]: item["metrics"] for item in after["owned_files"]}
    for item in before["owned_files"]:
        for metric, old in item["metrics"].items():
            if old["covered"] == 0:
                continue
            actual = new.get(item["path"], {}).get(metric)
            if actual is None or actual["count"] != old["count"] or actual["covered"] < old["covered"]:
                return False
    return True


def compare_and_snapshot(artifact, candidate, baseline, replay, snapshot, config):
    if snapshot.exists():
        raise ValueError("refusing to overwrite snapshot")
    old_report = json.loads((baseline / "report.json").read_text())
    new_report = json.loads((replay / "report.json").read_text())
    sha = run(["git", "rev-parse", "HEAD"], 30, True).strip()
    for report in (old_report, new_report):
        if report["source_sha"] != sha or report["lock_sha256"] != config["lock_sha256"]:
            raise ValueError("coverage provenance mismatch")
        if {row["target"] for row in report["targets"]} != set(config["targets"]):
            raise ValueError("incomplete coverage evidence")
    original = inventory(artifact / "corpus", config)
    minimized = inventory(candidate / "corpus", config)
    old = {row["target"]: row for row in old_report["targets"]}
    new = {row["target"]: row for row in new_report["targets"]}
    selection = {}
    snapshot.mkdir(parents=True)
    corpus = snapshot / "corpus"
    corpus.mkdir()
    for name in sorted(config["targets"]):
        if original[name] != old[name]["corpus"] or minimized[name] != new[name]["corpus"]:
            raise ValueError("coverage/corpus fingerprint mismatch")
        # No novel inputs may appear during cmin. Seed regeneration is from the
        # exact same starter corpus and must also belong to the original.
        old_hashes = {item["sha256"] for item in original[name]["inputs"]}
        if not {item["sha256"] for item in minimized[name]["inputs"]} <= old_hashes:
            raise ValueError("minimization produced unknown input")
        keep = (minimized[name]["files"] <= original[name]["files"]
                and minimized[name]["bytes"] <= original[name]["bytes"]
                and preserves_coverage(old[name], new[name], baseline / (name + ".lcov"),
                                       replay / (name + ".lcov")))
        selection[name] = "minimized" if keep else "original_preserved"
        source = candidate if keep else artifact
        shutil.copytree(source / "corpus" / name, corpus / name)
        print("FUZZ-08_TARGET " + json.dumps({
            "target": name, "before": original[name]["files"],
            "candidate": minimized[name]["files"], "selection": selection[name],
            "before_bytes": original[name]["bytes"], "candidate_bytes": minimized[name]["bytes"],
        }), flush=True)
    saved = inventory(corpus, config, saved=True)
    write_json(snapshot / "manifest.json", {
        "configuration": config, "compatibility": identity(config),
        "source_sha": sha, "selection": selection, "inventory": saved,
    })
    validate_snapshot(snapshot, config)
    # Verify restoration using a fresh deterministic seed tree, also on PRs.
    sys.path.insert(0, str(ROOT / "fuzz"))
    from seed_corpus import seed
    with tempfile.TemporaryDirectory() as work:
        destination = Path(work) / "corpus"
        seed(destination)
        restore(snapshot, destination, config)
        restored = inventory(destination, config)
        for name in config["targets"]:
            if not {x["sha256"] for x in saved[name]["inputs"]} <= {
                x["sha256"] for x in restored[name]["inputs"]
            }:
                raise ValueError("roundtrip lost input")
    print("FUZZ-08_COMPLETE " + json.dumps({
        "targets": len(saved),
        "before": sum(x["files"] for x in original.values()),
        "saved": sum(x["files"] for x in saved.values()),
        "selection": selection,
    }, sort_keys=True), flush=True)


def minimize(artifact, candidate, config):
    if candidate.exists():
        raise ValueError("refusing stale candidate")
    inventory(artifact / "corpus", config)
    shutil.copytree(artifact / "corpus", candidate / "corpus")
    shutil.copyfile(artifact / "Cargo.lock", candidate / "Cargo.lock")
    shutil.copytree(artifact / "logs", candidate / "logs")
    engine = config["engine"]
    cargo = ["cargo", "+" + engine["toolchain"], "fuzz"]
    for name in sorted(config["targets"]):
        run(cargo + ["cmin", name, str(candidate / "corpus" / name),
                     "--sanitizer", engine["sanitizer"], "--", "-timeout=5",
                     "-rss_limit_mb=1024", "-max_len=" + str(config["max_input_bytes"])], 600)
    sys.path.insert(0, str(ROOT / "fuzz"))
    from seed_corpus import seed
    seed(candidate / "corpus")
    inventory(candidate / "corpus", config)
    # Coverage reporter refuses stale profiles. Delete only the profiles of
    # the just-completed successful replay, never original corpus/artifacts.
    profiles = ROOT / "fuzz/coverage"
    if profiles.is_symlink() or {p.name for p in profiles.iterdir()} != set(config["targets"]):
        raise ValueError("unexpected profile layout")
    shutil.rmtree(profiles)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("identity")
    for command, args in (
        ("restore", ("snapshot", "destination")),
        ("minimize", ("artifact", "candidate")),
        ("snapshot", ("artifact", "candidate", "baseline", "replay", "snapshot")),
    ):
        sub = commands.add_parser(command)
        for arg in args:
            sub.add_argument("--" + arg, type=Path, required=True)
    args = parser.parse_args()
    config = configuration()
    if args.command == "identity":
        print(identity(config))
    elif args.command == "restore":
        restore(args.snapshot, args.destination, config)
    elif args.command == "minimize":
        minimize(args.artifact, args.candidate, config)
    else:
        compare_and_snapshot(args.artifact, args.candidate, args.baseline,
                             args.replay, args.snapshot, config)


if __name__ == "__main__":
    main()
