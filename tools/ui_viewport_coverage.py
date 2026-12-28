#!/usr/bin/env python3
"""Compare the names in one run's screenshot ZIPs to the registered TOR screens."""
import argparse
import csv
from pathlib import Path
from zipfile import ZipFile

INVENTORY = Path(__file__).resolve().parents[1] / "docs/ui/inventory"


def read_rows(name):
    with (INVENTORY / name).open(encoding="utf-8", newline="") as stream:
        return list(csv.DictReader(stream, delimiter="\t"))


def manifest():
    screens = read_rows("screens.tsv")
    pairs = read_rows("viewport-captures.tsv")
    if sorted(row["screen_id"] for row in screens) != sorted(row["screen_id"] for row in pairs):
        raise ValueError("viewport capture inventory differs from the screen registry")
    names = [row[key] for row in pairs for key in ("desktop_png", "mobile_png")]
    if len(set(names)) != len(names) or not all(
        name.endswith(".png") and Path(name).name == name for name in names
    ):
        raise ValueError("expected distinct PNG basenames for each screen and width")
    return pairs


def missing_pairs(pairs, archives):
    # A filename may occur in multiple jobs. Never combine unrelated partial
    # captures into a pair. Read directory entries only, never extract payloads.
    indexes = []
    for path in archives:
        with ZipFile(path) as archive:
            indexes.append({Path(entry.filename).name for entry in archive.infolist()
                            if not entry.is_dir() and entry.file_size > 0})
    return [row["screen_id"] for row in pairs
            if not any({row["desktop_png"], row["mobile_png"]} <= index for index in indexes)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archives", type=Path, nargs="+", help="ZIPs from a single Integration CI run")
    args = parser.parse_args()
    pairs = manifest()
    missing = missing_pairs(pairs, args.archives)
    print(f"TOR_UI_CAPTURE_INDEX paired={len(pairs)-len(missing)} screens={len(pairs)}")
    for screen in missing:
        print("missing pair", screen)
    return int(bool(missing))


if __name__ == "__main__":
    raise SystemExit(main())
