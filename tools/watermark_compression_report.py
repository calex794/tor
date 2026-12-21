#!/usr/bin/env python3
"""Measure fixture bytes and compressed sizes (WM-04; no reader dependency)."""
import argparse
import csv
import gzip
import pathlib
import statistics
import sys

import brotli


def sizes(data):
    return len(data), len(gzip.compress(data, compresslevel=6, mtime=0)), len(
        brotli.compress(data, quality=5)
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture_dir", type=pathlib.Path)
    args = parser.parse_args()
    writer = csv.writer(sys.stdout)
    writer.writerow(
        ["chars", "account", "raw_base", "raw_marked", "gzip_base", "gzip_marked",
         "brotli_base", "brotli_marked"]
    )
    for size in (1000, 5000, 10000, 25000, 50000, 100000):
        original = (args.fixture_dir / f"{size}-source.txt").read_bytes()
        base = sizes(original)
        measured = []
        for account in range(1, 33):
            marked = (args.fixture_dir / f"{size}-marked-{account}.txt").read_bytes()
            if marked.replace("\u200b".encode(), b"") != original:
                raise ValueError(f"fixture mismatch: {size}/{account}")
            result = sizes(marked)
            measured.append(result)
            writer.writerow(
                [size, account, base[0], result[0], base[1], result[1], base[2], result[2]]
            )
        medians = tuple(statistics.median(col) for col in zip(*measured))
        print(
            f"COMPRESSION chars={size} raw={base[0]}/{medians[0]:g} "
            f"gzip={base[1]}/{medians[1]:g} brotli={base[2]}/{medians[2]:g}",
            file=sys.stderr,
        )


if __name__ == "__main__":
    main()
