#!/usr/bin/env python3
"""Select and attest the test-only PAID timing profile; unknown input stays full."""
from __future__ import annotations

import os
import re
import sys
from pathlib import Path, PurePosixPath

from ci_test_map import acceptance_event

# Only reviewed, unrelated presentation/catalog/recommendation surfaces may
# use controlled time. New paths, schema, auth, grant and scheduler code
# always retain the real-time witnesses.
QUICK_PREFIXES = (
    "crates/search/",
    "crates/recommendations/",
    "crates/ads/",
    "crates/web/src/header_nav/",
    "crates/web/src/pages/public_catalog/",
    "crates/web/templates/catalog",
    "crates/web/assets/tor-catalog-",
    "crates/web/assets/tor-home-",
)
QUICK_FILES = {
    "crates/web/src/header_nav.rs",
    "crates/web/src/header_search.rs",
    "crates/web/src/pages/public_catalog.rs",
    "crates/web/templates/home.html",
}
# A dedicated test-only benchmark may exercise the new quick path before it
# lands. The allowlist cannot include production source or SQL migrations.
BENCHMARK_FILES = {
    ".github/workflows/ci-selection.yml",
    ".github/workflows/tor-integration.yml",
    ".github/workflows/tor-paid-grant-e2e.yml",
    "tools/paid_e2e_profile.py",
    "tools/select_feature_tests.py",
    "tools/verify_ci_gate.py",
    "tools/ci_paid_e2e_acceptance.sh",
    "tools/s034_single_paid_browser.cjs",
    "tests/architecture/test_ci_selection.py",
    "tests/architecture/test_ci_required_gate.py",
    "tests/architecture/test_ci_shared_paid_e2e.py",
    "tests/architecture/test_paid_e2e_profile.py",
    "crates/web/tests/paid_grants_s3_pg.rs",
    "crates/web/tests/paid_grants_s3_pg/s034_live_chromium.rs",
    "crates/web/tests/paid_grants_s3_pg/drop_u_tariff_scheduled/runtime/crash.rs",
    "docs/ci/paid-e2e-fast-profile.md",
}


def ordinary_pr(event: str, head_ref: str) -> bool:
    ref = "-" + head_ref.replace("/", "-") + "-"
    return (
        bool(head_ref)
        and acceptance_event(event, head_ref) == "pull_request"
        and "-test-coverage-" not in ref
        and "-drop-u-scale-reader-" not in ref
        and not head_ref.startswith("test/drop-u-release-consolidated-")
    )


def canonical(path: str) -> bool:
    parts = PurePosixPath(path).parts
    return bool(parts) and not path.startswith("/") and ".." not in parts and (
        "\\" not in path and "\n" not in path and "\r" not in path
    )


def choose_profile(event: str, head_ref: str, paths) -> str:
    paths = tuple(paths)
    if not ordinary_pr(event, head_ref) or not paths or not all(map(canonical, paths)):
        return "full"
    if head_ref.startswith("test/paid-e2e-benchmark-") and set(paths) <= BENCHMARK_FILES:
        return "quick"
    if all(
        path in QUICK_FILES
        or path.startswith(QUICK_PREFIXES)
        or (path.startswith("docs/") and path.endswith(".md"))
        for path in paths
    ):
        return "quick"
    return "full"


def resolve_profile(env) -> str:
    if (
        env.get("TOR_CI_PAID_E2E_PROFILE") == "quick"
        and ordinary_pr(env.get("GITHUB_EVENT_NAME", ""), env.get("GITHUB_HEAD_REF", ""))
        and env.get("TOR_CI_DROP_U_READER_LOAD") != "1"
    ):
        return "quick"
    return "full"


def verify_paid_log(profile: str, log) -> None:
    if profile not in {"quick", "full"}:
        raise ValueError("unknown paid timing profile")
    lines = [line.rstrip("\r\n") for line in log]
    natural = "DROP_U_TARIFF_NATURAL_CRASH_RECOVERY_PROOF_OK"
    controlled = "DROP_U_TARIFF_CONTROLLED_CRASH_RECOVERY_PROOF_OK"
    expected, forbidden = (controlled, natural) if profile == "quick" else (natural, controlled)
    if lines.count(expected) != 1 or forbidden in lines:
        raise ValueError(f"missing or mixed paid crash timing proof: {expected}")
    if lines.count("CI_S034_PRIMARY_REFUND_DENIAL_OK") != 1:
        raise ValueError("missing exact S034 primary refund denial witness")
    waits = [line for line in lines if line.startswith("CI_S034_REVOKED_GRANT_WAIT ")]
    if len(waits) != 4 or any(
        not re.fullmatch(r"CI_S034_REVOKED_GRANT_WAIT retries=[0-9]+ milliseconds=[0-9]+", line)
        for line in waits
    ):
        raise ValueError("missing exact S034 grant denial witnesses")
    for viewport in ("desktop", "mobile"):
        marker = f"CI_S034_ISOLATED_REVOKED_GRANT_OK viewport={viewport}"
        if lines.count(marker) != (1 if profile == "quick" else 0):
            raise ValueError(f"missing or mixed S034 isolated quota witness: {marker}")
    if profile == "quick" and any("retries=0 " not in line for line in waits):
        raise ValueError("quick S034 grant quota was not fresh")


if __name__ == "__main__":
    profile = resolve_profile(os.environ)
    if sys.argv[1:] == ["resolve"]:
        print(profile)
    elif len(sys.argv) == 3 and sys.argv[1] == "verify-log":
        with Path(sys.argv[2]).open(encoding="utf-8", errors="replace") as log:
            verify_paid_log(profile, log)
        print(f"CI_PAID_TIMING_PROOF_OK profile={profile}")
    else:
        raise SystemExit("expected resolve or verify-log LOG")
