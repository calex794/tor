"""Protect the accepted workspace Rust configuration against accidental drift.

This checks the current explicit dtolnay action convention, not the runtime
version of an arbitrary shell command. The separately versioned advisory
compiler audit may deliberately test another compiler.
"""
from pathlib import Path
import re
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]
ACTION = "dtolnay/rust-toolchain@"
SETUP = re.compile(r"^( +)- uses: dtolnay/rust-toolchain@[^\s#]+\s*$")


def action_pins(source: str) -> list[str]:
    """Read toolchain inputs only from the same supported YAML step."""
    lines = source.splitlines()
    result = []
    for index, line in enumerate(lines):
        if ACTION not in line or line.lstrip().startswith("#"):
            continue
        match = SETUP.fullmatch(line)
        if not match:
            raise ValueError(f"review unsupported Rust setup syntax at line {index + 1}")
        indent = len(match.group(1))
        block = []
        for child in lines[index + 1:]:
            stripped = child.lstrip()
            if not stripped or stripped.startswith("#"):
                continue
            if len(child) - len(stripped) <= indent:
                break
            block.append(child)
        with_line = " " * (indent + 2) + "with:"
        with_count = block.count(with_line)
        pins = []
        if with_count == 1:
            for child in block[block.index(with_line) + 1:]:
                if len(child) - len(child.lstrip()) <= indent + 2:
                    break
                pin = re.fullmatch(
                    r" " * (indent + 4)
                    + r"toolchain:\s*['\"]?(\d+\.\d+\.\d+)['\"]?\s*",
                    child,
                )
                if pin:
                    pins.append(pin.group(1))
        if len(pins) != 1:
            raise ValueError(f"expected exactly one explicit Rust pin at line {index + 1}")
        result.extend(pins)
    return result


class RustConfigConsistency(unittest.TestCase):
    def test_workspace_edition_resolver_and_compiler(self):
        toolchain = tomllib.loads((ROOT / "rust-toolchain.toml").read_text())
        self.assertRegex(toolchain["toolchain"]["channel"], r"^\d+\.\d+\.\d+$")
        workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]
        self.assertEqual(workspace["resolver"], "3")
        edition = workspace["package"]["edition"]
        self.assertEqual(edition, "2024")
        self.assertEqual(workspace["package"]["rust-version"], toolchain["toolchain"]["channel"])
        for member in workspace["members"]:
            manifests = list(ROOT.glob(f"{member}/Cargo.toml"))
            self.assertTrue(manifests, member)
            for path in manifests:
                with self.subTest(member=str(path.relative_to(ROOT))):
                    package = tomllib.loads(path.read_text())["package"]
                    self.assertIn(package.get("edition"), (edition, {"workspace": True}))
                    self.assertEqual(package.get("rust-version"), {"workspace": True})

    def test_all_explicit_ci_and_release_toolchain_pins_match(self):
        toolchain = tomllib.loads((ROOT / "rust-toolchain.toml").read_text())
        channel = toolchain["toolchain"]["channel"]
        paths = sorted(
            path for path in (ROOT / ".github").rglob("*")
            if path.is_file() and path.suffix in (".yml", ".yaml")
            and path.relative_to(ROOT / ".github").parts[0] in ("workflows", "actions")
        )
        observed = set()
        for path in paths:
            with self.subTest(path=str(path.relative_to(ROOT))):
                pins = action_pins(path.read_text(encoding="utf-8"))
                if pins:
                    observed.add(path.relative_to(ROOT).as_posix())
                self.assertEqual(pins, [channel] * len(pins))
        for required in (
            ".github/workflows/tor-integration.yml",
            ".github/workflows/tor-one-click-release.yml",
            ".github/workflows/tor-s3-candidate-build.yml",
        ):
            self.assertIn(required, observed)

    def test_parser_rejects_unpinned_or_unscoped_inputs(self):
        setup = "      - uses: dtolnay/rust-toolchain@stable\n"
        self.assertEqual(action_pins(setup + "        with:\n          toolchain: '1.100.1'\n"),
                         ["1.100.1"])
        for bad in (
            "",
            "        with:\n          toolchain: stable\n",
            "        env:\n          toolchain: '1.100.1'\n",
            "      - name: unrelated\n        with:\n          toolchain: '1.100.1'\n",
            "        with:\n          toolchain: '1.100.1'\n          toolchain: '1.99.0'\n",
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                action_pins(setup + bad)
        # Exact but inconsistent pins are rejected by the repository check.
        self.assertNotEqual(
            action_pins(setup + "        with:\n          toolchain: '1.99.0'\n"),
            ["1.100.1"],
        )


if __name__ == "__main__":
    unittest.main()
