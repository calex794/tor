"""PERF-STATIC-12a: exact-block resource/await candidates, not typed liveness."""
from collections import Counter, defaultdict
import hashlib
import json
import os
from pathlib import Path
import re
import sys

from context_report import contains, load_context, path_of, span, TESTS
from delta_report import manifest
from validate_ast import require

RULES = {"tor-resource-binding", "tor-resource-release", "tor-resource-await"}
CONTROL_COUNTS = {
    "tor-resource-binding": 11, "tor-resource-release": 11, "tor-resource-await": 23,
}
CONTROL_PAIRS = {
    ("held_tx", "external_like"),
    ("held_guard", "await_after_lock_like"),
    ("first_conn", "another_checkout_like"),
    ("cpu_conn", "blocking_offload"),
    ("async_guard", "await_after_lock_like"),
    ("branch_tx", "external_like"),
}
NAME = r"(?:r#)?[A-Za-z_][A-Za-z0-9_]*"
RECEIVER = rf"{NAME}(?:\s*\.\s*{NAME})*"
ACQUIRE = re.compile(
    rf"^{RECEIVER}\s*\.\s*(?P<method>begin|acquire|lock|read|write)"
    r"\s*\(\s*\)\s*\.\s*(?P<mode>await\b|(?:unwrap|expect)\s*\()", re.S
)
BINDING = re.compile(rf"^let\s+(?:mut\s+)?(?P<name>{NAME})\b")
DROP = re.compile(
    rf"^(?:let\s+_\s*=\s*)?(?:::)?(?:(?:std|core)\s*::\s*mem\s*::\s*)?"
    rf"drop\s*\(\s*({NAME})\s*\)\s*;$", re.S
)
FINISH = re.compile(
    rf"^(?:let\s+_\s*=\s*)?({NAME})\s*\.\s*(commit|rollback|close)"
    r"\s*\(\s*\)\s*\.\s*await\b", re.S
)
EXTERNAL = re.compile(
    rf"^(?:(?:::)?reqwest\s*::\s*get\s*\(|"
    rf"(?:{NAME}\s*::\s*)*upload_and_verify\s*\(|"
    rf"{RECEIVER}\s*\.\s*(?:get_verified(?:_pack)?|head_verified|head_matches|"
    r"put_immutable|fetch_frame|delete_claimed|presign_verified|"
    r"list_private_page|probe_registered_body|head_registered)\s*\()", re.S
)
SEND_CHAIN = re.compile(
    rf"^{RECEIVER}\s*\.\s*(?:get_object|put_object|head_object|delete_object|"
    r"list_objects_v2|get|post|put|delete|patch|head)\s*\(.*"
    r"\.\s*send\s*\(\s*\)\s*\.\s*await\s*$", re.S
)
OFFLOAD = re.compile(r"^(?:::)?tokio\s*::\s*task\s*::\s*spawn_blocking\s*\(")
SLEEP = re.compile(r"^(?:::)?tokio\s*::\s*time\s*::\s*sleep(?:_until)?\s*\(")


def scope(row):
    """Only a containing block label, never a sibling/child label."""
    a, b = span(row)
    blocks = [
        label for label in row.get("labels", [])
        if label.get("style") == "secondary"
        and label["text"].lstrip().startswith("{")
        and span(label)[0] < a and b < span(label)[1]
    ]
    require(bool(blocks), "missing containing block")
    label = min(blocks, key=lambda x: span(x)[1] - span(x)[0])
    return path_of(row), *span(label)


def exact_text(row, data):
    a, b = span(row)
    require(b <= len(data), "resource match outside input")
    require(data[a:b].decode("utf-8") == row.get("text"), "resource text mismatch")


def load_scan(report, label, inputs):
    trace = (report / f"{label}.stderr").read_text()
    require(re.findall(r"scannedFileCount=(\d+),skippedFileCount=(\d+)", trace)
            == [(str(len(inputs)), "0")], f"{label}: file coverage")
    require(re.findall(r"effectiveRuleCount=(\d+),skippedRuleCount=(\d+)", trace)
            == [(str(len(RULES)), "0")], f"{label}: rule coverage")
    require(all(line.startswith("sg: ") for line in trace.splitlines() if line.strip()),
            f"{label}: unexpected stderr")
    rows = json.loads((report / f"{label}.stdout").read_text())
    require(isinstance(rows, list), "invalid resource report")
    seen = set()
    for row in rows:
        path = path_of(row)
        require(row["ruleId"] in RULES and row["severity"] == "warning",
                "unknown resource rule")
        require(path in inputs, "resource path outside input")
        exact_text(row, inputs[path])
        for item in row.get("labels", []):
            exact_text(item, inputs[path])
        scope(row)
        key = (row["ruleId"], path, *span(row))
        require(key not in seen, "duplicate resource match")
        seen.add(key)
    return rows


def binding(row):
    name = BINDING.match(row["text"])
    require(name is not None, "missing local binding name")
    values = [
        ACQUIRE.match(label["text"])
        for label in row.get("labels", [])
        if label.get("style") == "secondary"
        and span(row)[0] < span(label)[0] < span(label)[1] <= span(row)[1]
    ]
    values = [value for value in values if value is not None]
    require(len(values) == 1, "missing or ambiguous acquisition initializer")
    method, mode = values[0].group("method", "mode")
    if method in {"begin", "acquire"}:
        require(mode == "await", "unexpected DB acquisition mode")
        kind = "transaction_like" if method == "begin" else "connection_like"
    else:
        kind = "async_lock_like" if mode == "await" else "sync_lock_like"
    return name.group("name"), kind


def released(row, name, kind):
    match = DROP.fullmatch(row["text"])
    if match is not None:
        return match.group(1) == name
    match = FINISH.match(row["text"])
    require(match is not None, "unrecognized direct release")
    return match.group(1) == name and (
        (kind == "transaction_like" and match.group(2) in {"commit", "rollback"})
        or (kind == "connection_like" and match.group(2) == "close")
    )


def effect(text, kind):
    if kind.endswith("lock_like"):
        return "await_after_lock_like"
    call = ACQUIRE.match(text)
    if call is not None and call.group("method") in {"begin", "acquire"}:
        return "another_checkout_like"
    if OFFLOAD.match(text):
        return "blocking_offload"
    if SLEEP.match(text):
        return "explicit_sleep"
    if EXTERNAL.match(text) or SEND_CHAIN.match(text):
        return "external_like"
    return None


def analyze(rows, context):
    groups = defaultdict(list)
    tests = defaultdict(list)
    for row in context:
        if row["ruleId"] in TESTS:
            tests[path_of(row)].append(row)
    for row in rows:
        groups[scope(row)].append(row)
    result = []
    for (path, _, _), items in groups.items():
        acquisitions = sorted((r for r in items if r["ruleId"] == "tor-resource-binding"),
                              key=span)
        awaits = sorted((r for r in items if r["ruleId"] == "tor-resource-await"), key=span)
        releases = [r for r in items if r["ruleId"] == "tor-resource-release"]
        for acquired in acquisitions:
            name, kind = binding(acquired)
            acquired_end = span(acquired)[1]
            for awaited in awaits:
                start = span(awaited)[0]
                if start < acquired_end:
                    continue
                # A nested block release never counts as a same-block release.
                # If a detected later acquisition reuses the name, do not
                # assume its release also released the older value.
                shadowed = any(acquired_end <= span(other)[0] < start
                               and binding(other)[0] == name for other in acquisitions)
                if not shadowed and any(
                    acquired_end <= span(row)[0] and span(row)[1] <= start
                    and released(row, name, kind) for row in releases
                ):
                    continue
                reason = effect(awaited["text"], kind)
                if reason is None:
                    continue
                category = ("explicit_test" if any(contains(t, acquired) for t in tests[path])
                            else "unclassified")
                result.append({
                    "file": path, "name": name, "resource": kind, "effect": reason,
                    "category": category,
                    "binding_line": acquired["range"]["start"]["line"] + 1,
                    "await_line": awaited["range"]["start"]["line"] + 1,
                    "binding_sha256": hashlib.sha256(acquired["text"].encode()).hexdigest(),
                    "await_sha256": hashlib.sha256(awaited["text"].encode()).hexdigest(),
                })
    return sorted(result, key=lambda r: (r["file"], r["binding_line"], r["await_line"], r["name"]))


def inventory(rows):
    return Counter(tuple(row[k] for k in ("file", "name", "resource", "effect",
                                         "category", "binding_sha256", "await_sha256"))
                   for row in rows)


def summary(rows):
    return {"candidates": len(rows),
            "by_effect": dict(sorted(Counter(r["effect"] for r in rows).items())),
            "by_resource": dict(sorted(Counter(r["resource"] for r in rows).items())),
            "by_category": dict(sorted(Counter(r["category"] for r in rows).items()))}


def revision(root, suffix, manifest_name, source):
    report = root / "report"
    inputs = manifest(report / manifest_name, root / source)
    rows = load_scan(report, "ast-resource" + suffix, inputs)
    context = load_context(report, "ast-context" + suffix, set(inputs))
    return analyze(rows, context)


def main():
    root = Path(sys.argv[1])
    report = root / "report"
    control = load_scan(report, "ast-resource-control", {
        "resource.rs": (root / "ast-resource-control/resource.rs").read_bytes(),
    })
    counts = Counter(row["ruleId"] for row in control)
    require(dict(counts) == CONTROL_COUNTS, f"resource controls: {dict(counts)}")
    pairs = analyze(control, [])
    require(len(pairs) == len(CONTROL_PAIRS)
            and {(r["name"], r["effect"]) for r in pairs} == CONTROL_PAIRS,
            f"resource pair controls: {pairs}")
    current = revision(root, "", "input.sha256", "src")
    result = {"status": "ADVISORY_RESOURCE_LIFETIME", "commit": os.environ["SCAN_SHA"],
              "control_pairs": len(pairs), **summary(current)}
    if os.environ.get("GITHUB_EVENT_NAME") == "pull_request":
        base = revision(root, "-base", "base-input.sha256", "base-src")
        old, new = inventory(base), inventory(current)
        result["base"] = os.environ["BASE_SHA"]
        result["base_summary"] = summary(base)
        result["introduced"] = sum((new - old).values())
        result["removed"] = sum((old - new).values())
    (report / "resource-candidates.json").write_text(json.dumps(current, indent=2) + "\n")
    rendered = json.dumps(result, indent=2)
    (report / "resource-summary.json").write_text(rendered + "\n")
    print(rendered)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as out:
        out.write("\n### PERF-STATIC-12a — lexical resource candidates\n\n")
        out.write(f"Control pairs: {len(pairs)}; candidates: {len(current)}. "
                  "Same-block syntax only; not proof of liveness or deadlock.\n\n")
        out.write("| Effect | Candidates |\n|---|---:|\n")
        for reason, count in result["by_effect"].items():
            out.write(f"| {reason} | {count} |\n")


if __name__ == "__main__":
    main()
