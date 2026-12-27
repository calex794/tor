#!/usr/bin/env python3
"""Compare both TOR compatibility schemas with the original Python implementations.

Linux only. Synthetic logs stay in a private temporary directory. Uses a fixed
timestamp so even partial minute buckets are comparable byte for field.
"""
import argparse
from datetime import datetime, timedelta
import gzip
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time

AT = "2026-12-21T12:00:00.123456+00:00"
HERE = Path(__file__).resolve()


def reference(mode, previous, current):
    from security_log_report import read_files, summarize, summarize_edge
    options = dict(minutes=15, now=datetime.fromisoformat(AT))
    rows = read_files([Path(previous), Path(current)])
    if mode == "edge":
        report = summarize_edge(rows, **options)
    else:
        report = summarize(rows, show_full_ip=mode == "exact", **options)
    report["coverage"]["input_files"] = 2
    json.dump(report, sys.stdout, indent=2)
    return int(bool(report["invalid_lines"] or report.get("forwarded_denials")))


def event(edge, minute, status=200, **extra):
    stamp = f"2026-12-21T16:{minute:02d}:30+05:00"
    if edge:
        row = dict(ts=stamp, route="reading", method="GET", allowed="1", status=str(status),
                   limit="PASSED", rt="0.010", urt="0.006", upstream_status=str(status), bytes="250")
        row["class"] = "allowed_other"
        return (json.dumps({**row, **extra}) + "\n").encode()
    row = dict(ts=stamp, ip="192.0.2.9", method="GET", status=status,
               route="reading", limiter="-", rt="0.010")
    return (" ".join(f"{key}={value}" for key, value in {**row, **extra}.items()) + "\n").encode()


def cases(edge):
    for ts in ["2026-12-21T11:45:00.123455Z", "2026-12-21T11:45:00.123456Z", AT,
               "2026-12-21T12:00:00.123457Z", "2026-12-21T12:00:00", "bad"]:
        yield event(edge, 55, ts=ts)
    for code in (100, 403, 404, 429, 444, 500, 599, 600):
        yield event(edge, 58, code)
    for label in ["-", "", "REJECTED", "REJECTED_DRY_RUN", "DELAYED", "DELAYED_DRY_RUN"]:
        yield event(edge, 58, **{"limit" if edge else "limiter": label})
    yield event(edge, 55, method="unknown")
    yield event(edge, 55, rt="NaN")
    yield event(edge, 55, route="/private-marker")
    yield event(edge, 55, cookie="private-marker")
    yield b"x" * 80000 + event(edge, 58)
    yield b"\xff\n"
    if edge:
        for cls in ["unmatched", "scanner_candidate"]:
            for upstream, duration in [("-", "-"), ("404", ""), ("-", "0.002")]:
                yield event(True, 57, 404, allowed="0", upstream_status=upstream,
                            urt=duration, **{"class": cls})
        yield event(True, 55, **{"class": "crawler_claimed"})
        yield event(True, 55, **{"class": "monitoring"})
        yield event(True, 55, **{"class": "ai_crawler_claimed"})
        yield event(True, 55, **{"class": "local_peer"})
        yield event(True, 55, allowed="0", **{"class": "monitoring"})
        yield event(True, 55, allowed="0")
        yield b'{"class":"unmatched",' + event(True, 58)[1:]
        yield event(True, 55, upstream_status="200, 200")
        yield event(True, 55, rt="0.0001")
        yield event(True, 55, urt="1", route="relay")
        yield event(True, 55, route="operator")
        for i in range(4100):
            yield event(True, 56, rt=str(i), bytes="9999999999999999999")
    else:
        yield event(False, 56, route="trap", ip="2001:db8::17")
        yield event(False, 56, 404, route="monitoring", ip="192.0.2.42")
        yield event(False, 56, route="local_peer", ip="192.0.2.43")
        yield event(False, 55, 403, ip="::ffff:192.0.2.1")
        yield event(False, 55, ip="fe80::17%eth0")
        yield event(False, 55, rt="3600.1")
        yield b"ip=192.0.2.8 " + event(False, 55)
        for i in range(4100):
            yield event(False, 59, 404, ip=f"10.{i // 256}.{i % 256}.9")
    yield event(edge, 57).rstrip()


def run(args, output):
    # VmHWM avoids counting the memory of the parent Python test harness.
    started = time.monotonic()
    with output.open("wb") as stream, subprocess.Popen(args, stdout=stream) as p:
        status = Path(f"/proc/{p.pid}/status")
        peak = 0
        while p.poll() is None:
            try:
                for line in status.read_text().splitlines():
                    if line.startswith("VmHWM:"):
                        peak = max(peak, int(line.split()[1]))
            except (FileNotFoundError, ProcessLookupError):
                pass
            time.sleep(0.002)
    return p.returncode, round(time.monotonic() - started, 3), peak


def compare(binary, directory, mode, size):
    edge = mode == "edge"
    previous, current = directory / "input.1.gz", directory / "input"
    if size:
        for part in range(2):
            with (gzip.open(previous, "wb") if part == 0 else current.open("wb")) as out:
                for i in range(5):
                    minute = 50 + 5 * part + i
                    out.write(event(edge, minute, 503))
                    row = event(edge, minute)
                    for _ in range(size // 10 - 1):
                        out.write(row)
    else:
        previous.write_bytes(gzip.compress(event(edge, 40)) + gzip.compress(event(edge, 50)))
        with current.open("wb") as out:
            out.writelines(cases(edge))
    flags = {"edge": ["--edge"], "security": [], "exact": ["--show-full-ip"]}[mode]
    py, rs = directory / "reference", directory / "actual"
    ref = run([sys.executable, HERE, "--reference", mode, previous, current], py)
    rust = run([binary, "legacy", *flags, "--file", current, "--previous", previous, "--at", AT], rs)
    expected, actual = json.loads(py.read_bytes()), json.loads(rs.read_bytes())
    if ref[0] != rust[0] or expected != actual:
        keys = sorted(k for k in set(expected) | set(actual) if expected.get(k) != actual.get(k))
        raise SystemExit(f"parity failure in {mode}: exits {ref[0]}/{rust[0]}, fields {keys}")
    if b"private-marker" in rs.read_bytes():
        raise SystemExit("unsafe output")
    if size and (actual["requests"] != size or actual["statuses"]["503"] != 10 or rust[0]):
        raise SystemExit("lost control events")
    print(json.dumps(dict(mode=mode, rows=actual["coverage"]["examined_lines"], equal=True,
                          python_s=ref[1], rust_s=rust[1], python_peak_kib=ref[2], rust_peak_kib=rust[2])),
          flush=True)


def stress_report(binary, directory):
    """Exercise all week buckets and a million distinct IPv6 sources without GeoIP."""
    current, output = directory / "many", directory / "aggregate"
    minutes = 7 * 24 * 60
    end = datetime.fromisoformat(AT)
    stamps = [(end - timedelta(minutes=m, seconds=1)).isoformat() for m in range(minutes)]
    rows = 1_000_000
    with current.open("wb") as stream:
        for i in range(rows):
            stream.write((f"ts={stamps[i % minutes]} ip=2001:db8::{i >> 16:x}:{i & 65535:x} "
                          "method=GET status=404 route=reading limiter=- rt=0.010\n").encode())
    result = run([binary, "report", "--days", "7", "--at", AT, "--db", directory / "missing",
                  "--file", current, "--json"], output)
    data = json.loads(output.read_bytes())
    if (result[0] or data["requests"] != rows or data["invalid_lines"] or
            len(data["per_minute"]) != minutes or data["distinct_sources"] is not None or
            data["tracked_sources"] != 4096 or data["untracked_source_requests"] != rows - 4096 or
            data["by_activity"]["UNKNOWN"]["requests"] != rows or
            data["by_country"]["UNKNOWN"]["requests"] != rows or b"2001:db8" in output.read_bytes()):
        raise SystemExit("weekly aggregate failed under source pressure")
    print(json.dumps(dict(mode="weekly_ipv6_no_geo", rows=rows, rust_s=result[1],
                          rust_peak_kib=result[2], tracked_sources=data["tracked_sources"])), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--rows", type=int, default=0, help="additional benchmark per schema, multiple of 10")
    parser.add_argument("--stress", action="store_true", help="weekly report with one million IPv6 addresses")
    args = parser.parse_args()
    if args.rows < 0 or args.rows % 10:
        parser.error("--rows must be a nonnegative multiple of 10")
    with tempfile.TemporaryDirectory() as tmp:
        for mode in ["security", "exact", "edge"]:
            compare(args.binary.resolve(), Path(tmp), mode, 0)
        if args.rows:
            for mode in ["security", "edge"]:
                compare(args.binary.resolve(), Path(tmp), mode, args.rows)
        if args.stress:
            stress_report(args.binary.resolve(), Path(tmp))


if __name__ == "__main__":
    if sys.argv[1:2] == ["--reference"]:
        sys.exit(reference(*sys.argv[2:]))
    main()
