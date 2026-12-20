#!/usr/bin/env python3
"""ASSETS-01: read-only preview of the public URL cutover on a pinned checkout.

No writes to Git refs, no credentials, no production requests. The preview
contains only a manifest and unified diff of reviewed source URL substitutions.
A separate reviewed commit applies the changes; CI must test that exact head.
"""
from __future__ import annotations

import argparse
import difflib
import hashlib
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
MAPPING = ROOT / "docs/contracts/public-asset-url-cutover.json"
SCOPES = (
    "crates/", "ops/", "tools/", "tests/", "fuzz/", ".github/",
    "docs/contracts/", "docs/ui/inventory/", "docs/infra/",
)
EXTENSIONS = {
    ".rs", ".html", ".css", ".js", ".cjs", ".mjs", ".py", ".sh",
    ".toml", ".yml", ".yaml", ".json", ".sql", ".tsv", ".md",
    ".conf", ".example", ".txt", ".service", ".svg", ".webmanifest",
}
EXCLUDED = {
    "tools/preview_public_asset_urls.py",
    "docs/contracts/public-asset-url-cutover.json",
}
# Public paths begin at a literal/token boundary. Do not touch ../assets,
# crates/web/assets or actual file names. Recognize fully qualified site URLs.
BOUNDARY = r"(?:(?<![A-Za-z0-9_./-])|(?<=https://pandaolate.ru)|(?<=http://pandaolate.ru))"
END = r"(?![A-Za-z0-9_.-])"


def load_mapping() -> dict[str, str]:
    mapping = json.loads(MAPPING.read_text(encoding="utf-8"))
    if (len(mapping) != 18 or len(set(mapping.values())) != len(mapping)
            or not all(k.startswith("/assets/") and v.startswith("/assets/")
                       for k, v in mapping.items())):
        raise ValueError("unreviewed asset URL mapping")
    return mapping


def transform(source: str, mapping: dict[str, str]) -> tuple[str, dict[str, int]]:
    counts = {}
    for old, new in sorted(mapping.items()):
        # Ordinary URL strings (including Rust escaped HTML attributes).
        source, plain = re.subn(BOUNDARY + re.escape(old) + END,
                                lambda _: new, source)
        # JS/PCRE literal spellings and the generated Nginx [.] spelling.
        escaped_old = old.replace("/", r"\/")
        escaped_new = new.replace("/", r"\/")
        variants = [
            (escaped_old, escaped_new),
            (escaped_old.replace(".", r"\."), escaped_new.replace(".", r"\.")),
            (old.replace(".", r"\."), new.replace(".", r"\.")),
            (old.replace(".", "[.]"), new.replace(".", "[.]")),
        ]
        other = 0
        for before, after in variants:
            source, count = re.subn(BOUNDARY + re.escape(before) + END,
                                     lambda _: after, source)
            other += count
        if plain + other:
            counts[old] = plain + other
    # The reserved fallback URL component is distinct from the existing
    # internal /var/lib/tor-fallback directory and signed asset filenames.
    source, fallback = re.subn(r"(?<![A-Za-z0-9_])_tor-fallback(?![A-Za-z0-9_-])",
                               "_fallback", source)
    if fallback:
        counts["/_tor-fallback"] = fallback
    return source, counts


def tracked() -> list[str]:
    result = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, check=True,
                            stdout=subprocess.PIPE, timeout=30)
    paths = result.stdout.decode("utf-8").split("\0")
    return sorted(p for p in paths if p.startswith(SCOPES)
                  and p not in EXCLUDED
                  and (Path(p).suffix in EXTENSIONS or Path(p).name == "nginx.conf"))


def blob_id(data: bytes) -> str:
    return hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest()


def preview(out: Path) -> None:
    mapping = load_mapping()
    rows = []
    patch = []
    residual = []
    total = {}
    files = tracked()
    for name in files:
        path = ROOT / name
        if path.is_symlink() or not path.is_file():
            raise ValueError("unexpected tracked file type")
        raw = path.read_bytes()
        try:
            before = raw.decode("utf-8")
        except UnicodeDecodeError:
            continue
        after, counts = transform(before, mapping)
        if before != after:
            rows.append({"path": name, "before_blob": blob_id(raw),
                         "after_blob": blob_id(after.encode()), "counts": counts})
            patch.extend(difflib.unified_diff(
                before.splitlines(keepends=True), after.splitlines(keepends=True),
                "a/" + name, "b/" + name, n=3,
            ))
            for old, count in counts.items():
                total[old] = total.get(old, 0) + count
        # Report remaining potentially public URL fragments for review. Do
        # not report file contents, internal identifier values or credentials.
        for no, line in enumerate(after.splitlines(), 1):
            if re.search(r"(?:/|\\/)assets(?:/|\\/)(?:newboo|tor-)", line):
                residual.append({"path": name, "line": no,
                                 "kind": "asset_url_or_internal_reference"})
            elif "_tor-fallback" in line:
                residual.append({"path": name, "line": no,
                                 "kind": "fallback_component"})
    if not rows:
        raise ValueError("expected URL cutover source changes")
    if set(mapping) - set(total) or "/_tor-fallback" not in total:
        raise ValueError("some reviewed paths were not found in source")
    out.mkdir(parents=True, exist_ok=True)
    (out / "manifest.json").write_text(json.dumps({
        "base": subprocess.check_output(["git", "rev-parse", "HEAD"],
                                        cwd=ROOT, text=True).strip(),
        "files_scanned": len(files), "files": rows,
        "totals": total, "residual": residual,
    }, ensure_ascii=True, indent=2) + "\n", encoding="utf-8")
    (out / "public-url-cutover.patch").write_text("".join(patch), encoding="utf-8")
    print(f"TOR_ASSET_PREVIEW files={len(rows)} scanned={len(files)} "
          f"replacements={sum(total.values())} residual_references={len(residual)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--preview", type=Path, required=True)
    args = parser.parse_args()
    preview(args.preview)


if __name__ == "__main__":
    main()
