"""Conservative identity extraction from Cargo/libtest CI output.

Cargo announces executables on stderr, while libtest summaries use stdout.
GitHub can interleave these streams. Match their ordered sequences only
when counts agree. Unattributable child-process output remains unresolved.
"""
import re

TIMESTAMP = re.compile(r"^\d{4}-\d\d-\d\dT\S+\s")
ANSI = re.compile(r"\x1b\[[0-9;]*m")
RUN = re.compile(r"^\s*Running (?:unittests )?(\S+) \(([^)]+)\)$")
PACKAGE = re.compile(r"(?:^|/)build/(tor-[a-zA-Z0-9_-]+)/[0-9a-f]+/out/")
TARGET = re.compile(r"(?:src|tests|examples|benches)/[a-zA-Z0-9_.\-/]+\.rs")
IGNORE = re.compile(r"^test (.+?) \.\.\. ignored(?:, (.*))?$")
PASS = re.compile(r"^test (.+?) \.\.\. ok$")
FAIL = re.compile(r"^test (.+?) \.\.\. FAILED$")
SUMMARY = re.compile(
    r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; "
    r"(\d+) ignored; (\d+) measured; (\d+) filtered out;"
)


def parse_log(content):
    headers, blocks = [], []
    ignored, passed, failed = [], [], []
    for raw in content.splitlines():
        line = ANSI.sub("", TIMESTAMP.sub("", raw))
        run = RUN.fullmatch(line)
        if run:
            package = PACKAGE.search(run[2])
            target = run[1]
            valid_target = TARGET.fullmatch(target) and ".." not in target.split("/")
            headers.append((package[1] if package and valid_target else None, target))
            continue
        match = IGNORE.fullmatch(line)
        if match:
            ignored.append((match[1], match[2] or ""))
            continue
        match = PASS.fullmatch(line)
        if match:
            passed.append(match[1])
            continue
        match = FAIL.fullmatch(line)
        if match:
            failed.append(match[1])
            continue
        summary = SUMMARY.match(line)
        if summary:
            blocks.append((summary[1], int(summary[2]), int(summary[3]),
                           int(summary[4]), ignored, passed, failed))
            ignored, passed, failed = [], [], []

    result = {
        "headers": len(headers), "summaries": len(blocks),
        "reported_ignored": sum(block[3] for block in blocks),
        "reported_passed": sum(block[1] for block in blocks),
        "unresolved_blocks": [],
        "ignored": [], "passed": [],
        "status": "attributed",
    }
    if (len(headers) != len(blocks) or ignored or passed or failed
            or any(block[0] != "ok" or block[2] or block[6] for block in blocks)):
        result["status"] = "ambiguous_job"
        return result
    for index, ((package, target), block) in enumerate(zip(headers, blocks, strict=True)):
        _, pass_count, _, ignore_count, ignore_rows, pass_rows, _ = block
        names = [name for name, _ in ignore_rows] + pass_rows
        if (not package or len(ignore_rows) != ignore_count
                or len(pass_rows) != pass_count or len(set(names)) != len(names)):
            result["unresolved_blocks"].append(index)
            continue
        result["ignored"].extend(
            ((package, target, name), reason) for name, reason in ignore_rows
        )
        result["passed"].extend((package, target, name) for name in pass_rows)
    if result["unresolved_blocks"]:
        result["status"] = "partial_job"
    elif not blocks:
        result["status"] = "no_harness_results"
    return result
