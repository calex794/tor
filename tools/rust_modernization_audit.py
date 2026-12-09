#!/usr/bin/env python3
"""Read-only inventory and Cargo JSON evidence for RUST-MODERN-01."""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess

PATTERNS = {
    "if-let": r"\bif\s+let\b",
    "match": r"\bmatch\s+",
    "async-trait": r"#\s*\[\s*(?:async_trait::)?async_trait\b",
    "async-move": r"\basync\s+move\b",
    "boxed-future": r"\b(?:BoxFuture|LocalBoxFuture)\b|\bBox::pin\s*\(",
    "dyn-trait": r"\bdyn\s+[A-Za-z_]",
    "explicit-anonymous-lifetime": r"\+\s*'_",
    "split-at-mut": r"\.\s*split_at_mut\s*\(",
    "get-disjoint-mut": r"\.\s*get_disjoint_mut\s*\(",
    "environment-mutation": r"\b(?:std::)?env::(?:set_var|remove_var)\s*\(",
    "clone": r"\.\s*clone\s*\(",
    "to-owned": r"\.\s*to_owned\s*\(",
    "collect": r"\.\s*collect\s*(?:\(|::)",
}
RULES = {name: re.compile(pattern) for name, pattern in PATTERNS.items()}


def git(*args):
    return subprocess.check_output(["git", *args])


def tracked_rust():
    return sorted(os.fsdecode(path) for path in
                  git("ls-files", "-z", "--", "*.rs").split(b"\0") if path)


def source_kind(path):
    parts = Path(path).parts
    if parts[0] == "tools":
        return "tool-or-fixture"
    if any(p in {"tests", "benches", "examples"} for p in parts):
        return "test-bench-example"
    return "source-including-inline-tests"


def scan_text(path, source):
    hits = []
    for line, value in enumerate(source.splitlines(), 1):
        for name, rule in RULES.items():
            for match in rule.finditer(value):
                hits.append({"rule": name, "path": path, "line": line,
                             "column": match.start() + 1,
                             "kind": source_kind(path)})
    return hits


def dump(path, payload):
    path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n",
                    encoding="utf-8")


def show(summary):
    print(json.dumps(summary, indent=2, sort_keys=True))
    if target := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(target, "a", encoding="utf-8") as out:
            out.write("### Rust modernization (advisory)\n\n")
            out.write("\x60\x60\x60json\n" + json.dumps(summary, indent=2, sort_keys=True)
                      + "\n\x60\x60\x60\n")


def inventory(out):
    paths = tracked_rust()
    if not paths or len(paths) != len(set(paths)):
        raise ValueError("Missing or duplicate tracked Rust paths")
    manifest = []
    hits = []
    for name in paths:
        path = Path(name)
        if path.is_symlink() or not path.is_file():
            raise ValueError("Unexpected Rust input: " + name)
        data = path.read_bytes()
        source = data.decode("utf-8")
        manifest.append({"path": name, "kind": source_kind(name),
                         "sha256": hashlib.sha256(data).hexdigest(),
                         "bytes": len(data), "lines": len(source.splitlines())})
        hits.extend(scan_text(name, source))
    summary = {
        "commit": git("rev-parse", "HEAD").decode().strip(),
        "files": len(manifest), "bytes": sum(row["bytes"] for row in manifest),
        "lines": sum(row["lines"] for row in manifest),
        "files_by_kind": dict(Counter(row["kind"] for row in manifest)),
        "lexical_candidates": len(hits),
        "by_rule": {rule: sum(row["rule"] == rule for row in hits) for rule in RULES},
        "status": "LEXICAL_INVENTORY_ONLY",
    }
    dump(out / "inventory.json", manifest)
    dump(out / "lexical-candidates.json", hits)
    dump(out / "inventory-summary.json", summary)
    show(summary)


def parse_diagnostics(events, workspace, root):
    rows = {}
    finished = []
    targets = set()
    dependency_messages = 0
    for event in events:
        reason = event.get("reason")
        if reason == "build-finished":
            finished.append(event.get("success") is True)
        if reason == "compiler-artifact" and event.get("package_id") in workspace:
            target = event["target"]
            targets.add((event["package_id"], target["name"], ",".join(target["kind"])))
        if reason != "compiler-message":
            continue
        if event.get("package_id") not in workspace:
            dependency_messages += 1
            continue
        message = event["message"]
        if message["level"] not in {"warning", "error", "failure-note"}:
            continue
        code = (message.get("code") or {}).get("code", "no-code")
        primary = [span for span in message["spans"] if span["is_primary"]]
        for span in primary or [{}]:
            path = span.get("file_name", "")
            if path:
                p = Path(path)
                if p.is_absolute() and p.is_relative_to(root):
                    path = str(p.relative_to(root))
            key = (code, message["level"], path, span.get("line_start", 0),
                   span.get("column_start", 0), message["message"])
            row = rows.setdefault(key, {
                "code": code, "level": message["level"], "path": path,
                "line": key[3], "column": key[4], "message": key[5],
                "emissions": 0, "packages": [],
            })
            row["emissions"] += 1
            if event["package_id"] not in row["packages"]:
                row["packages"].append(event["package_id"])
    return list(rows.values()), finished, targets, dependency_messages


# A review queue, not a severity or correctness verdict. Keep all raw rows.
REVIEW_GROUPS = {
    "edition-compatibility": {
        "deprecated_safe_2024", "if_let_rescope", "impl_trait_overcaptures",
        "tail_expr_drop_order", "unsafe_op_in_unsafe_fn",
        "rust_2024_incompatible_pat", "rust_2024_prelude_collisions",
        "keyword_idents_2024", "missing_unsafe_on_extern",
        "unsafe_attr_outside_unsafe",
    },
    "resource-lifetime": {
        "clippy::significant_drop_tightening", "clippy::await_holding_lock",
        "clippy::await_holding_refcell_ref", "clippy::future_not_send",
        "clippy::large_futures",
    },
    "memory-and-work": {
        "clippy::redundant_clone", "clippy::assigning_clones",
        "clippy::needless_collect", "clippy::format_push_string",
        "clippy::format_collect", "clippy::or_fun_call", "clippy::unnecessary_join",
        "clippy::needless_pass_by_value",
    },
    "numeric-review": {
        "clippy::cast_possible_truncation", "clippy::cast_possible_wrap",
        "clippy::cast_sign_loss", "clippy::cast_precision_loss",
        "clippy::unchecked_time_subtraction", "clippy::float_cmp",
    },
    "syntax-and-api": {
        "clippy::manual_let_else", "clippy::map_unwrap_or",
        "clippy::option_if_let_else", "clippy::manual_is_variant_and",
        "clippy::collapsible_if", "clippy::collapsible_else_if",
        "clippy::missing_const_for_fn", "clippy::elidable_lifetime_names",
        "clippy::redundant_closure_for_method_calls",
    },
}
CODE_GROUP = {code: group for group, codes in REVIEW_GROUPS.items() for code in codes}


def review_queue(rows):
    by_group = Counter()
    by_domain = Counter()
    selected = []
    for row in rows:
        code = row["code"]
        group = CODE_GROUP.get(code, "other")
        parts = Path(row["path"]).parts
        domain = parts[1] if len(parts) > 2 and parts[0] == "crates" else "other"
        kind = source_kind(row["path"]) if parts else "no-location"
        by_group[group] += 1
        by_domain[(group, domain, kind)] += 1
        if group != "other":
            selected.append(dict(row, review_group=group, domain=domain, kind=kind))
    selected.sort(key=lambda r: (r["review_group"], r["domain"], r["path"],
                                 r["line"], r["column"], r["code"]))
    return selected, {
        "by_group": dict(by_group),
        "by_domain": [{"group": g, "domain": d, "kind": k, "count": n}
                      for (g, d, k), n in sorted(by_domain.items())],
    }


def diagnostics(out, exit_code, profile):
    metadata = json.loads((out / "metadata.json").read_text(encoding="utf-8"))
    workspace = set(metadata["workspace_members"])
    if not workspace:
        raise ValueError("No workspace members")
    with (out / "cargo.jsonl").open(encoding="utf-8") as raw:
        rows, finished, targets, dependencies = parse_diagnostics(
            (json.loads(line) for line in raw if line.strip()), workspace, Path.cwd())
    complete = (exit_code == 0 and finished == [True]
                and workspace <= {entry[0] for entry in targets}
                and not any(row["code"] == "unknown_lints" for row in rows))
    summary = {
        "commit": git("rev-parse", "HEAD").decode().strip(),
        "profile": profile, "cargo_exit": exit_code, "build_finished": finished,
        "workspace_members": len(workspace), "members_with_artifacts": len(
            {entry[0] for entry in targets}),
        "reported_targets": len(targets), "dependency_messages": dependencies,
        "unique_diagnostics": len(rows),
        "by_code": dict(Counter(row["code"] for row in rows)),
        "by_level": dict(Counter(row["level"] for row in rows)),
        "status": "COMPLETE_ADVISORY" if complete else "INCOMPLETE",
    }
    dump(out / "diagnostics.json", rows)
    dump(out / "targets.json", sorted(targets))
    queue, review = review_queue(rows)
    dump(out / "review-queue.json", queue)
    dump(out / "review-summary.json", review)
    summary["review_groups"] = review["by_group"]
    # Edition diagnostics are small enough to inspect without downloading the
    # large raw Cargo stream. Source snippets are not emitted.
    for row in queue:
        if row["review_group"] == "edition-compatibility":
            print("EDITION_REVIEW", row["code"], row["path"],
                  row["line"], row["column"])
    dump(out / "summary.json", summary)
    show(summary)
    if not complete:
        raise SystemExit(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["inventory", "diagnostics"])
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--exit-code", type=int, default=0)
    parser.add_argument("--profile", default="unknown")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    if args.mode == "inventory":
        inventory(args.out)
    else:
        diagnostics(args.out, args.exit_code, args.profile)


if __name__ == "__main__":
    main()
