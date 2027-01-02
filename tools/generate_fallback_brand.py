#!/usr/bin/env python3
"""Mirror only the two existing PNG brand assets into the signed fallback CSS."""
import argparse
import base64
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CSS = ROOT / "ops/fallback/site/style.css"
BRAND = ROOT / "crates/web/assets/brand"
START = "/* BEGIN GENERATED FALLBACK BRAND — tools/generate_fallback_brand.py */"
END = "/* END GENERATED FALLBACK BRAND */"


def generated_block():
    lines = [START, ":root {"]
    for theme, filename in (
        ("light", "pandaolate-header.png"),
        ("dark", "pandaolate-header-dark.png"),
    ):
        data = (BRAND / filename).read_bytes()
        if not data.startswith(b"\x89PNG\r\n\x1a\n") or len(data) > 256 * 1024:
            raise ValueError("unexpected fallback logo asset")
        encoded = base64.b64encode(data).decode("ascii")
        wrapped = (chr(92) + "\n").join(encoded[i:i + 2048] for i in range(0, len(encoded), 2048))
        lines.append(f'  --brand-{theme}: url("data:image/png;base64,{wrapped}");')
    return "\n".join([*lines, "}", END])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    source = CSS.read_text(encoding="utf-8")
    if source.count(START) != 1 or source.count(END) != 1:
        raise ValueError("fallback CSS must have exactly one generated logo block")
    before, _, tail = source.partition(START)
    _, _, after = tail.partition(END)
    expected = before + generated_block() + after
    if args.check:
        if source != expected:
            raise SystemExit("fallback brand CSS is stale; run tools/generate_fallback_brand.py")
    elif source != expected:
        CSS.write_text(expected, encoding="utf-8")


if __name__ == "__main__":
    main()
