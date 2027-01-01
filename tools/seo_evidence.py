"""Pack operator-supplied counts or isolated capacity receipts for the SEO panel.

No network, database access, identities, paths from a report, or service credentials.
"""
import argparse
import json
import os
from pathlib import Path
import re
import tempfile
import time

TIERS = {200000, 1000000, 5000000}
ORIGIN = "https://pandaolate.ru"


def one(pattern, text):
    matches = re.findall("^" + pattern + "$", text, re.MULTILINE)
    if len(matches) != 1:
        raise ValueError(f"one matching receipt required for {pattern.split()[0]}")
    return matches[0]


def capacity(path):
    sha, count = one(r"SEO_CAPACITY_SAMPLE_PASS sha=([0-9a-f]{40}) chapters=(\d+)",
                     (path / "sample-receipt.txt").read_text())
    size = int(count)
    if size not in TIERS:
        raise ValueError("unexpected capacity tier")
    before = (path / "before.txt").read_text()
    one(rf"phase=before utc=\S+ sha={sha} chapters={size} run=\d+ attempt=\d+", before)
    log = (path / "test.log").read_text()
    one(rf"SEO_MIXED_SAMPLE rows={size} verified=256 rate=[0-9.]+ needed=[0-9.]+", log)
    baseline, mixed, refresh = one(
        r"SEO_MIXED_LATENCY toc_baseline_p95_us=(\d+) toc_mixed_p95_us=(\d+) refresh_p95_us=(\d+)", log)
    stored, elapsed = one(r"SEO_WORKER cycles=8 stored=(\d+) elapsed_us=(\d+)", log)
    first = one(r"SEO_NEW_PUBLICATION first_cycle_us=(\d+)", log)
    mock = one(r"SEO_MOCK_INDEXNOW settled=32 elapsed_us=(\d+)", log)
    numbers = list(map(int, (baseline, mixed, refresh, stored, elapsed, first, mock)))
    if not all(0 < n < 2**63 for n in numbers) or not 9 <= int(stored) <= 33:
        raise ValueError("invalid sample")
    return dict(sha=sha, chapters=size, baseline_us=int(baseline), mixed_us=int(mixed),
                refresh_us=int(refresh), stored=int(stored), elapsed_us=int(elapsed),
                publication_us=int(first), mock_us=int(mock))


def coverage(provider, measured, sitemap, indexed, old, now):
    if (provider not in ("google", "yandex") or not now - 14 * 86400 <= measured <= now
            or not 0 <= indexed <= sitemap <= 100000000):
        raise ValueError("invalid or stale chapter sitemap observation")
    result = dict(origin=ORIGIN, provider=provider, scope="chapter-sitemaps",
                  measured=measured, sitemap=sitemap, indexed=indexed)
    if old is not None:
        if (any(old[k] != result[k] for k in ("origin", "scope", "provider"))
                or not 0 < old["measured"] < measured
                or not 0 <= old["indexed"] <= old["sitemap"] <= 100000000):
            raise ValueError("incompatible or out-of-order comparison")
        result["previous"] = {k: old[k] for k in ("measured", "sitemap", "indexed")}
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", type=Path, required=True)
    sub = parser.add_subparsers(dest="source", required=True)
    for name in ("google", "yandex"):
        provider = sub.add_parser(name)
        for key in ("measured", "sitemap", "indexed"):
            provider.add_argument("--" + key, type=int, required=True)
    sub.add_parser("capacity").add_argument("receipt", type=Path)
    args = parser.parse_args()
    directory = args.directory.resolve(strict=True)
    target = directory / (args.source + ".json")
    if target.is_symlink() or (target.exists() and target.stat().st_size > 8192):
        raise ValueError("unsafe existing report")
    old = json.loads(target.read_text()) if target.exists() else None
    if args.source == "capacity":
        sample = capacity(args.receipt)
        rows = [sample]
        for row in old or []:
            if (row["chapters"] in TIERS and set(row) == set(sample)
                    and re.fullmatch("[0-9a-f]{40}", row["sha"])
                    and all(type(v) is int and v > 0 for k, v in row.items() if k != "sha")
                    and sum(x["chapters"] == row["chapters"] for x in rows) < 2
                    and row != sample):
                rows.append(row)
        data = rows
    else:
        data = coverage(args.source, args.measured, args.sitemap, args.indexed, old, int(time.time()))
    encoded = json.dumps(data, sort_keys=True).encode()
    if len(encoded) > 8192:
        raise ValueError("report too large")
    with tempfile.NamedTemporaryFile(dir=directory, delete=False) as handle:
        handle.write(encoded)
        os.fchmod(handle.fileno(), 0o640)
    os.replace(handle.name, target)


if __name__ == "__main__":
    main()
