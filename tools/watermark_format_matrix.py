#!/usr/bin/env python3
"""WM-05 reproducible offline format matrix using the real Rust extractor.

Only synthetic fixtures. One paragraph, no trailing whitespace or original
U+200B: terminal format framing is removed explicitly, not internal whitespace.
A loss or invalid alignment is an observation, not a harness failure.
"""
import argparse
import csv
import html
import pathlib
import re
import subprocess
import sys
import unicodedata

MARK = "\u200b"
PAIR = re.compile(
    r"matching: (\d+), mismatching: (\d+), erased: (\d+), conflicting: (\d+)"
)


def call(*args):
    return subprocess.run(
        [str(arg) for arg in args],
        check=True,
        text=True,
        encoding="utf-8",
        capture_output=True,
        timeout=120,
    ).stdout


def write(path, text):
    path.write_text(text, encoding="utf-8")
    return path


def verify(binary, original, observed, account):
    result = call(binary, "verify", "paired", original, observed, account)
    match = PAIR.search(result)
    if match:
        return ("aligned", *map(int, match.groups()))
    if "invalid_alignment=" in result:
        return ("invalid_alignment", "", "", "", "")
    raise RuntimeError(f"unrecognized Rust verification result: {result}")


def run(binary, root, writer):
    root.mkdir(parents=True, exist_ok=True)
    phrase = "В долине был город и дорога домой. Alpha beta gamma delta café. "
    source = (phrase * 100)[:5000].rstrip()
    original = write(root / "original.txt", source)
    marked_path = root / "marked.txt"
    call(binary, "encode", "paired", original, marked_path, 1)
    marked = marked_path.read_text(encoding="utf-8")
    assert marked.replace(MARK, "") == source
    assert marked.count(MARK) == 384

    def report(label, text):
        observed = write(root / f"{label}.txt", text)
        result = verify(binary, original, observed, 1)
        if text == marked:
            assert result == ("aligned", 128, 0, 0, 0)
        elif text == source:
            assert result == ("aligned", 0, 0, 128, 0)
        writer.writerow(
            [label, marked.count(MARK), text.count(MARK),
             text.replace(MARK, "") == source, *result]
        )
        return result

    report("original_marked", marked)
    report("original_unmarked", source)
    for encoding in ("utf-8", "utf-8-sig", "utf-16-le", "utf-16-be", "cp1251"):
        # Explicit lossy legacy export; no claim that other tools use ignore.
        report(encoding, marked.encode(encoding, errors="ignore").decode(encoding))
    for form in ("NFC", "NFD", "NFKC", "NFKD"):
        report(form, unicodedata.normalize(form, marked))

    document = write(
        root / "marked.html",
        '<html><meta charset="utf-8"><body><p>'
        + html.escape(marked)
        + "</p></body></html>",
    )
    for fmt in ("docx", "epub", "fb2", "rtf"):
        converted = root / f"marked.{fmt}"
        extracted = root / f"extracted-{fmt}.txt"
        call("pandoc", "-f", "html", document, "-o", converted)
        call("pandoc", "-f", fmt, converted, "-t", "plain", "--wrap=none",
             "-o", extracted)
        # One paragraph, no intentional final line breaks in the fixture.
        report(f"pandoc-{fmt}", extracted.read_text(encoding="utf-8").rstrip("\n"))
    profile = (root / "lo-profile").resolve().as_uri()
    call(
        "libreoffice", f"-env:UserInstallation={profile}", "--headless",
        "--convert-to", "pdf", "--outdir", root, root / "marked.docx",
    )
    pdf_text = root / "extracted-pdf.txt"
    call("pdftotext", "-raw", root / "marked.pdf", pdf_text)
    report("libreoffice-pdf-raw",
           pdf_text.read_text(encoding="utf-8").rstrip("\n\f"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=pathlib.Path)
    parser.add_argument("output_dir", type=pathlib.Path)
    args = parser.parse_args()
    writer = csv.writer(sys.stdout)
    writer.writerow(
        ["path", "original_marks", "observed_marks", "canonical_equal",
         "alignment", "matching", "mismatching", "erased", "conflicting"]
    )
    run(args.binary.resolve(), args.output_dir.resolve(), writer)


if __name__ == "__main__":
    main()
