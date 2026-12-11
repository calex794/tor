"""Generate only synthetic, deterministic starter corpus entries."""
from pathlib import Path


def seed(root: Path) -> None:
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
        ],
        "encrypted_pack": [
            b"\x00",
            b"\xff" * 64,
            bytes(range(256)),
            b"two synthetic frames",
            b"\x01" * 1024,
        ],
    }
    for target, samples in inputs.items():
        directory = root / target
        directory.mkdir(parents=True, exist_ok=True)
        for index, sample in enumerate(samples):
            (directory / f"seed-{index:03d}").write_bytes(sample)


if __name__ == "__main__":
    seed(Path(__file__).resolve().parent / "corpus")
