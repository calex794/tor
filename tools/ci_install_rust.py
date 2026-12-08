#!/usr/bin/env python3
"""Install the exact compiler declared by the checked-out TOR source."""
import argparse
import os
from pathlib import Path
import re
import subprocess
import tomllib

EXACT_RELEASE = re.compile(r"1\.\d+\.\d+")
COMPONENTS = ("rustfmt", "clippy")


def read_toolchain(path, *, allow_legacy_stable=False):
    toolchain = tomllib.loads(path.read_text(encoding="utf-8"))["toolchain"]
    channel = toolchain["channel"]
    if not isinstance(channel, str) or not (
        EXACT_RELEASE.fullmatch(channel) or (allow_legacy_stable and channel == "stable")
    ):
        raise ValueError("TOR requires an exact Rust release (major.minor.patch)")
    if sorted(toolchain["components"]) != sorted(COMPONENTS):
        raise ValueError("Unexpected TOR Rust components")
    return channel


def install(channel, env):
    command = ["rustup", "toolchain", "install", channel, "--profile", "minimal",
               "--no-self-update"]
    for component in COMPONENTS:
        command.extend(["--component", component])
    subprocess.run(command, check=True)
    version = subprocess.run(
        ["rustc", "+" + channel, "-Vv"], check=True, capture_output=True, text=True
    ).stdout
    release = next((line[9:] for line in version.splitlines()
                    if line.startswith("release: ")), "")
    if not EXACT_RELEASE.fullmatch(release) or (channel != "stable" and release != channel):
        raise RuntimeError(f"Unexpected installed Rust release: {release!r}")
    print(version, end="")
    if channel == "stable":
        print("::warning::Historical release has no compiler pin; preserving legacy stable selection.")
    print(f"TOR_RUST_TOOLCHAIN declared={channel} resolved={release}")
    # Set the job-wide selection only after verifying the installed compiler.
    # This also makes historical worktree regression builds use the same toolchain.
    with Path(env["GITHUB_ENV"]).open("a", encoding="utf-8") as out:
        out.write(f"RUSTUP_TOOLCHAIN={channel}\n")
        for key, default in (
            ("CARGO_HOME", str(Path.home() / ".cargo")),
            ("CARGO_INCREMENTAL", "0"),
            ("CARGO_TERM_COLOR", "always"),
        ):
            if key not in env:
                out.write(f"{key}={default}\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--allow-legacy-stable", action="store_true",
                        help="Only for verified historical main releases before the compiler pin")
    args = parser.parse_args()
    if os.environ.get("GITHUB_ACTIONS") != "true" or not os.environ.get("GITHUB_ENV"):
        raise SystemExit("This helper is for GitHub Actions only")
    channel = read_toolchain(Path("rust-toolchain.toml"),
                             allow_legacy_stable=args.allow_legacy_stable)
    install(channel, os.environ)


if __name__ == "__main__":
    main()
