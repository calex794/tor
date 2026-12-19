"""Find isolated libtest windows for review, never automatic success attribution."""
import re

from ignored_test_log import ANSI, TIMESTAMP, RUN, PACKAGE, TARGET, PASS, IGNORE, FAIL, SUMMARY

START = re.compile(r"^running (\d+) tests?$")
TEST_PREFIX = re.compile(r"^test .+? \.\.\.")


def window_hits(header, events):
    """Require one ordered, complete harness; reject nested or partial output."""
    package, target = header
    if not package or len(events) < 2:
        return []
    if events[0][0] != "start" or events[-1][0] != "summary":
        return []
    if any(kind not in {"pass", "ignore"} for kind, _ in events[1:-1]):
        return []
    _, summary = events[-1]
    result, passed, failed, ignored, measured, _ = summary.groups()
    if result != "ok" or int(failed) or int(measured):
        return []
    pass_names = [name for kind, name in events[1:-1] if kind == "pass"]
    ignore_names = [name for kind, name in events[1:-1] if kind == "ignore"]
    names = pass_names + ignore_names
    if (len(pass_names) != int(passed) or len(ignore_names) != int(ignored)
            or len(names) != int(events[0][1]) or len(set(names)) != len(names)):
        return []
    return [(package, target, name) for name in pass_names]


def review_windows(content):
    """A window candidate still needs a review of checkout and process identity."""
    header = None
    events = []
    hits = set()
    for raw in content.splitlines():
        line = ANSI.sub("", TIMESTAMP.sub("", raw))
        run = RUN.fullmatch(line)
        if run or line.lstrip().startswith("Running "):
            if header:
                hits.update(window_hits(header, events))
            header, events = None, []
            if run:
                package = PACKAGE.search(run[2])
                target = run[1]
                if package and TARGET.fullmatch(target) and ".." not in target.split("/"):
                    header = (package[1], target)
            continue
        if not header:
            continue
        start = START.fullmatch(line)
        passed = PASS.fullmatch(line)
        ignored = IGNORE.fullmatch(line)
        summary = SUMMARY.match(line)
        if start:
            events.append(("start", start[1]))
        elif passed:
            events.append(("pass", passed[1]))
        elif ignored:
            events.append(("ignore", ignored[1]))
        elif summary:
            events.append(("summary", summary))
        elif FAIL.fullmatch(line) or TEST_PREFIX.match(line):
            events.append(("ambiguous", None))
    if header:
        hits.update(window_hits(header, events))
    return sorted(hits)
