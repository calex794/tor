"""Generate only synthetic, deterministic starter corpus entries."""
from pathlib import Path
from io import BytesIO
from zipfile import ZipFile, ZipInfo, ZIP_STORED, ZIP_DEFLATED


def archive(entries, compression=ZIP_STORED):
    buffer = BytesIO()
    with ZipFile(buffer, 'w') as writer:
        for name, data in entries:
            writer.writestr(ZipInfo(name), data, compress_type=compression)
    return buffer.getvalue()


def seed(root: Path) -> None:
    first = "Глава 1: Начало\nТекст".encode()
    second = "Глава 2: Конец\nСлово 😀".encode()
    xml = ('<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
           '<w:body><w:p><w:r><w:t>Глава 1: Начало</w:t></w:r></w:p>'
           '<w:p><w:r><w:t>Текст &amp; 😀</w:t></w:r></w:p></w:body></w:document>').encode()
    dtd = b'<!DOCTYPE w:document [<!ENTITY x "synthetic">]>' + xml
    docx = archive([("[Content_Types].xml", b"<Types/>"), ("word/document.xml", xml)])
    good_zip = archive([("chapter2.txt", second), ("chapter1.txt", first)], ZIP_DEFLATED)
    inputs = {
        "delivery_contracts": [
            b"a0000000-0000-4000-8000-000000000001",
            b"A0000000-0000-4000-8000-000000000001",
            b"invalid",
            b"\x00" * 32,
            b"\xff" * 32,
            (1).to_bytes(8, "little", signed=True),
            (2**63 - 1).to_bytes(8, "little", signed=True),
            (-2**63).to_bytes(8, "little", signed=True),
            b"a" * 4097,
        ],
        "reader_manifest": [
            b"\r\n\r\n",
            "A😀Б\r\n\r\n书\n\n ".encode(),
            ("x\n\n" * 401).encode(),
            b"\xff\x00\n\nx",
            b"FZR:\x00", b"FZR:\x01", b"FZR:\x02", b"final block",
        ],
        "reader_preview": [
            b"# Heading\n\n**bold** and _emphasis_",
            b"[label](https://example.invalid/synthetic)",
            b"<example>literal</example>",
            b"![image](asset:synthetic)",
            b"~~~\ntext\n~~~",
            "Beginning. 👩‍💻 e\u0301 书. Ending.".encode(),
            b"[" * 2048,
            b"\xff\x00",
            b"FZG:\x00\x00", b"FZG:\x01\x00", b"FZG:\x02\x00", b"FZG:\x01\x01",
        ],
        "encrypted_pack": [
            b"\x00",
            b"\xff" * 64,
            bytes(range(256)),
            b"two synthetic frames",
            b"\x01" * 1024,
            b"FZP:\x00", b"FZP:\x01", b"FZP:\x02",
        ],
        "import_text": [
            first, first + b"\r\n" + second,
            first + b"\n" + first,
            "Глава 999999999999999999999: X\nТекст".encode(),
            "Глава 0: X\nТекст".encode(),
            b"\xff\x00",
            "=== Глава 3 ===\nТекст".encode(),
            b"FZB:\x00\x00", b"FZB:\x00\x01", b"FZB:\x00\x02",
            b"FZB:\x01\x00", b"FZB:\x01\x01", b"FZB:\x01\x02",
            b"FZT:\x00\x00", b"FZT:\x00\x01", b"FZT:\x00\x02",
            b"FZT:\x01\x00", b"FZT:\x01\x01", b"FZT:\x01\x02",
            b"folder/chapter.txt", b"folder\\chapter.md",
        ],
        "import_zip": [
            good_zip,
            archive([("chapter1.txt", first.decode().encode("cp1251"))]),
            archive([("chapter1.docx", docx)]),
            archive([("../escape.txt", first)]),
            good_zip[:40],
            b"\x00" + second,
            b"\x01" + second,
            b"\x02\xff",
            b"FZZ:\x00", b"FZZ:\x01", b"FZZ:\x02",
        ],
        "import_docx": [
            docx,
            archive([("[Content_Types].xml", b"<Types/>"), ("word/document.xml", dtd)]),
            docx[:40],
            xml,
            dtd,
            b"\xff\x00",
            archive([("[Content_Types].xml", b"<Types/>"), ("word/document.xml", xml), ("../escape.txt", b"x")]),
            b"FZD:\x00", b"FZD:\x01", b"FZD:\x02",
        ],
        "media_decode": [
            b"\x00", b"\x01", b"\x02",
            b"\x89PNG\r\n\x1a\n", b"\xff\xd8\xff\xd9", b"RIFF\x04\x00\x00\x00WEBP",
            b"FZI:\x00", b"FZI:\x01", b"FZI:\x02",
        ],
        "account_validation": [
            b"  Alice@Example.COM  \x00Reader\x00password1234\x00password1234",
            "a@пример.рф\x00Читатель\x00парольнадёжный\x00парольнадёжный".encode(),
            b"a..b@example.com\x00Reader\x00short",
            b"a@b\x00A\x00legacy",
            b"a@example.com\x00a@example.com\x00password1234",
            b"a" * 65 + b"@example.com",
            b"\xff\x00\x01\x00\x7f",
            b"\x00" + b"x" * 513,
            b"A.B_1\x00Reader\x00legacy", b"ADMIN", b"ab/c", b"me",
        ],
        "reading_progress": [
            b"1", b"0001", b"9223372036854775808", b"\xff" * 32,
            "A😀\x00书\x00 ".encode(), b"\x00" * 24,
        ],
        "recommendation_feedback": [
            b"A" * 43, b"0", b"1", b"\xff" * 32, b"\x00" * 32, b"subject",
        ],
        "search_filters": [
            b"Book\x00 RU \x00Science Fiction\x001", b"\x00en\x00genre",
            b"9223372036854775808", b"title", b"\xff" * 32, b"q\x00ru\x00g\x0001",
        ],
        "editorial_commands": [
            b"\x00" * 45, b"\xff" * 45, b"\x00\x00\x05", b"\x00\x00\x06",
            b"\x00\x01\x03", b"\x00\x08\x03",
        ],
        "mail_feedback": [
            b'{"eventType":"Delivery"}', b"\x00", b"\x01",
            b"FZM:\x00", b"FZM:\x01", b"FZM:\x02",
        ],
        "finance_commands": [
            b"\x00", b"\xff" * 64, bytes(range(128)),
            (2**63 - 1).to_bytes(8, "little", signed=True) * 3,
            (-2**63).to_bytes(8, "little", signed=True) * 3,
            b"A" * 43, b"A" * 42 + b"B", b"\x09\x63" + b"\x01" * 32,
        ],
        "finance_allocation": [
            b"\x00", b"\xff" * 64, bytes(range(128)),
            (2**63 - 1).to_bytes(8, "little", signed=True) + b"\x00\x00",
            b"\x01" * 32, b"\x32" * 32, b"\x64" * 32,
            b"\x02\x00\x00\x00\x00\x00\x00\x00\x10\x27",
        ],
        "direct_entitlement": [
            b"\x10", b"\x00", b"\x01", b"\x02", b"\x04", b"\x08",
            b"\x1f", b"\x10" + b"\xff" * 16,
        ],
        "free_pack_proof": [
            b"\x00", b"\x01\x05", b"\x02\x06", b"\x03\x07",
            b"\x04\x08", b"\x05\x09",
        ],
        "crypto_envelope": [
            b"\x00", b"\xff" * 48, bytes(range(48)),
            b"synthetic\r\nchapter", "Глава 😀".encode(), b"x" * 4096,
            b"FZC:\x00\x00", b"FZC:\x01\x00", b"FZC:\x02\x00",
            b"FZC:\x00\x02", b"FZC:\x01\x02", b"FZC:\x02\x02",
        ],
    }
    for target, samples in inputs.items():
        directory = root / target
        directory.mkdir(parents=True, exist_ok=True)
        for index, sample in enumerate(samples):
            (directory / f"seed-{index:03d}").write_bytes(sample)


if __name__ == "__main__":
    seed(Path(__file__).resolve().parent / "corpus")
