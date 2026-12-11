#!/usr/bin/env python3
"""Run the pinned schema engine only against a disposable loopback HTTP fixture."""
from __future__ import annotations

import importlib.metadata
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = ROOT / "docs/contracts/api-fuzz-public-runtime-v1.json"
PIN = "4.35.2"
OPERATIONS = frozenset({"/api/v1/books", "/api/v1/search/books"})
CHECKS = (
    "not_a_server_error,status_code_conformance,"
    "content_type_conformance,response_schema_conformance"
)


def validate_origin(origin: str) -> None:
    parts = urlsplit(origin)
    if (
        parts.scheme != "http"
        or parts.hostname != "127.0.0.1"
        or parts.port is None
        or not 1 <= parts.port <= 65535
        or parts.netloc != f"127.0.0.1:{parts.port}"
        or parts.path
        or parts.query
        or parts.fragment
        or origin != f"http://127.0.0.1:{parts.port}"
    ):
        raise ValueError("only an explicit local fixture origin is allowed")


def validate_schema(spec: dict) -> None:
    paths = spec["paths"]
    if set(paths) != OPERATIONS or any(set(item) != {"get"} for item in paths.values()):
        raise ValueError("schema must contain exactly the two approved GET operations")
    # No remote references, alternate servers, callbacks, webhooks or links.
    forbidden = {"$ref", "$dynamicRef", "$id", "servers", "callbacks", "webhooks", "links"}
    pending = [spec]
    while pending:
        item = pending.pop()
        if isinstance(item, dict):
            if forbidden.intersection(item):
                raise ValueError("schema contains a routing or reference directive")
            pending.extend(item.values())
        elif isinstance(item, list):
            pending.extend(item)


def command(cli: Path, origin: str, schema: Path = SCHEMA) -> list[str]:
    validate_origin(origin)
    validate_schema(json.loads(schema.read_text(encoding="utf-8")))
    return [
        str(cli), "--no-color", "run", str(schema.resolve()),
        "--url", origin,
        "--phases", "fuzzing", "--mode", "all",
        "--workers", "1", "--max-examples", "128", "--seed", "1414484550",
        "--checks", CHECKS,
        "--max-redirects", "0", "--request-timeout", "5",
        "--request-retries", "0", "--continue-on-failure",
    ]


def main(origin: str) -> None:
    installed = importlib.metadata.version("schemathesis")
    if installed != PIN:
        raise RuntimeError(f"expected Schemathesis {PIN}, got {installed}")
    cli = Path(sys.executable).absolute().parent / "schemathesis"
    args = command(cli, origin)
    # A clean temporary working directory prevents ambient project config,
    # credentials and previous examples from affecting this isolated run.
    with tempfile.TemporaryDirectory(prefix="tor-api-schema-") as directory:
        env = {
            "PATH": os.defpath,
            "HOME": directory,
            "TMPDIR": directory,
            "NO_PROXY": "127.0.0.1",
            "no_proxy": "127.0.0.1",
            "PYTHONUTF8": "1",
        }
        print(f"FUZZ-02B2: Schemathesis {PIN}, two GET operations, seed 1414484550", flush=True)
        subprocess.run(args, cwd=directory, env=env, timeout=180, check=True)
        print("FUZZ-02B2: schema campaign passed", flush=True)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: api_fuzz_schemathesis.py http://127.0.0.1:PORT")
    main(sys.argv[1])
