#!/usr/bin/env python3
"""Stable required check that verifies the selected TOR CI suite jobs."""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import Iterable

from ci_test_map import (
    PAID_E2E_LANES, SUITE_JOB_IDS, acceptance_event, integration_mode,
    is_draft_pr, read_ci_event,
)
from paid_e2e_profile import resolve_profile, verify_paid_log


class GateError(ValueError):
    """Missing, malformed, failed, or skipped required CI evidence."""


def import_load_chapters(event_name: str) -> int:
    """Ordinary PRs use reduced load; full PRs and main use release-grade load."""
    if event_name == "pull_request":
        return 25_000
    if event_name in {"push", "workflow_dispatch", "schedule", "pull_request_full"}:
        return 100_000
    raise GateError("unsupported workflow event")


FOUNDATION_MARKERS = {
    "paid-private-e2e": {
        "four source formats": r"FND03_SUPPORTED_UPLOADS_OK formats=4",
        "ten books with exact inventory": (
            r"FND07_MULTI_BOOK_IMPORT_OK books=10 chapters=30 versions=30 "
            r"objects=30 missing=0 unexpected=0"
        ),
        "one hundred books": r"FND03_CONCURRENT_CATALOG_OK books=100 editions=100 objects=100 workers=2",
        "one hundred thousand chapters": r"DROP04D_LOAD_PASS chapters=100000 batches=200 seconds=[0-9]+\.[0-9]+",
        "worker restart": r"DROP04D_WORKER_RETRY_PASS: reclaimed stage, exact PACK, no SINGLE, atomic job",
        "read-only reconciliation": (
            r"DROP07D_PG_MINIO_OPERATOR_PASS: bounded LIST\+PG classification across two pages, "
            r"fenced checkpoint, unknown never GC"
        ),
    },
    "sealed-remote-copy": {
        "encrypted backup": r"I11_PRIVATE_S3_ENCRYPTED_BACKUP_VERIFIED",
        "restored PACK": r"DROP07_RESTORED_PACK_HISTORICAL_V1_OK",
        "restored saved and Layer access": r"FND05_RESTORED_FREE_ARCHIVE_HTTP_OK",
        "saved FREE and revoked denial": r"DEPLOY07C_SAVED_FREE_LAYER_AND_REVOKED_DENIAL_OK",
        "corrupt restored PACK denial": r"DEPLOY07C_CORRUPT_RESTORED_PACK_DENIED",
        "restored checkout finance": r"I11_RESTORED_CHECKOUT_FINANCE_OK",
        "restored refund and revocation": r"I11_RESTORED_REFUND_FINANCE_REVOCATION_OK",
        "restored historical rights": r"I11_RESTORED_HISTORICAL_RIGHTS_DB_OK",
        "verified SINGLE before seal": r"D001_OFFSITE_VERIFIED_BEFORE_FIXTURE_SEAL_OK",
        "restored SINGLE seal and V2": r"D001_OFFSITE_RESTORED_SEAL_AND_V2_OK",
        "exact obsolete SINGLE restore": r"D001_OFFSITE_SINGLE_EXACT_RESTORE_CI_OK",
        "restored active cover HTTP": r"FND05_RESTORED_ACTIVE_COVER_HTTP_OK",
        "WAL recovery": r"I11_PITR_ISOLATED_DRILL_OK report=\S+",
        "S334 independent ciphertext archive": r"I11_S334_SHARED_CIPHERTEXT_ARCHIVE_OK",
        "S334 exact financial WAL snapshot": r"I11_S334_SHARED_WAL_SNAPSHOT_OK",
        "S334 physical paid schema 8": r"I11_S334_PHYSICAL_PAID_SCHEMA8_OK",
    },
    "purchased-v1-recovery": {
        "purchased V1 and KEK": r"S334_PURCHASED_V1_AFTER_V2_PG_S3_KEK_RESTORE_PASS",
        "exact V1/V2 database facts": r"DEPLOY07C_PAID_V1_V2_DB_EXACT_OK",
        "missing/wrong keys and outage": r"DEPLOY07C_MISSING_WRONG_KEYS_AND_PROVIDER_DENIED",
        "cross-purchase and anonymous denial": r"DEPLOY07C_CROSS_PURCHASE_AND_ANONYMOUS_DENIED",
        "both restored refunds denied": r"DEPLOY07C_BOTH_RESTORED_REFUNDS_DENIED",
        "source unchanged": r"DEPLOY07C_PAID_SOURCE_UNCHANGED_OK",
        "both historical KEK decryptions": r"S334_HISTORICAL_KEK_V1_V2_RESTORE_PASS",
    },
}


def foundation_receipt(job_id: str, sha: str, event_name: str = "push") -> str:
    if job_id not in FOUNDATION_MARKERS or re.fullmatch(r"[a-f0-9]{40}", sha) is None:
        raise GateError("invalid foundation job or checkout SHA")
    chapters = import_load_chapters(event_name)
    if job_id == "paid-private-e2e" and chapters == 25_000:
        # Never let a reduced PR receipt stand in for the existing 100k proof.
        return f"{sha}:{job_id}:25000"
    return f"{sha}:{job_id}"


def paid_lane_receipt(lane: str, sha: str, profile: str = "full") -> str:
    if (lane not in PAID_E2E_LANES or re.fullmatch(r"[a-f0-9]{40}", sha) is None
            or profile not in {"full", "quick"}):
        raise GateError("invalid paid E2E lane, profile or checkout SHA")
    suffix = ":quick" if lane == "paid" and profile == "quick" else ""
    return f"{sha}:paid-private-e2e:{lane}{suffix}"


def verify_foundation_log(job_id: str, log: Iterable[str], sha: str,
                          event_name: str = "push") -> str:
    receipt = foundation_receipt(job_id, sha, event_name)
    markers = dict(FOUNDATION_MARKERS[job_id])
    if job_id == "paid-private-e2e" and import_load_chapters(event_name) == 25_000:
        del markers["one hundred thousand chapters"]
        markers["twenty-five thousand chapters"] = (
            r"DROP04D_LOAD_PASS chapters=25000 batches=50 seconds=[0-9]+\.[0-9]+"
        )
    pending = {case: re.compile(pattern) for case, pattern in markers.items()}
    for line in log:
        line = line.rstrip("\r\n")
        for case, pattern in tuple(pending.items()):
            if pattern.fullmatch(line):
                del pending[case]
        if not pending:
            return receipt
    raise GateError(f"{job_id}: missing foundation evidence for {', '.join(pending)}")


def verify(event_name: str, needs: dict, sha: str, *, mode="full", require_full=False) -> dict:
    if mode != "full":
        raise GateError("draft quick checks are not merge acceptance; mark ready for review")
    import_load_chapters(event_name)
    required_dependencies = {"select", "preflight", *SUITE_JOB_IDS.values()}
    if not isinstance(needs, dict) or set(needs) != required_dependencies:
        raise GateError("unexpected or missing dependency jobs")
    # A successful selector is not sufficient: all expensive jobs depend on
    # this cheap structural/formatting prerequisite, and a skipped preflight
    # must never count as accepted, even when no feature suites were selected.
    preflight = needs["preflight"]
    if not isinstance(preflight, dict) or preflight.get("result") != "success":
        raise GateError("preflight must complete successfully")
    selector = needs["select"]
    if not isinstance(selector, dict):
        raise GateError("invalid selector job evidence")
    result = selector.get("result")
    if result not in {"success", "failure", "skipped", "cancelled"}:
        raise GateError("missing or malformed selector status")
    if result == "cancelled":
        raise GateError("cancelled run must never satisfy required CI")
    if event_name != "pull_request" and result != "success":
        raise GateError("main and manual events require a successful selector")

    fallback_full = result != "success"
    if event_name != "pull_request" or fallback_full:
        selected = dict.fromkeys(SUITE_JOB_IDS, True)
    else:
        output = selector.get("outputs")
        raw = output.get("suites") if isinstance(output, dict) else None
        if not isinstance(raw, str) or not raw:
            raise GateError("successful selector has no suite outputs")
        try:
            selected = json.loads(raw)
        except (TypeError, ValueError) as exc:
            raise GateError("unparseable selector outputs") from exc
        if (not isinstance(selected, dict) or set(selected) != set(SUITE_JOB_IDS)
                or any(type(flag) is not bool for flag in selected.values())):
            raise GateError("selector must return one boolean for every known suite")

    if require_full and not all(selected.values()):
        raise GateError("ready PR requires every integration suite")

    # Only a successfully selected ordinary PR can accept controlled time.
    # A reduced receipt must never authorize main, manual or fallback CI.
    paid_profile = "full"
    if event_name == "pull_request" and not fallback_full:
        requested = selector["outputs"].get("paid_profile", "full")
        if requested not in {"full", "quick"}:
            raise GateError("invalid paid profile from selector")
        paid_profile = requested
    errors = []
    verified = 0
    foundation_jobs = []
    for suite, job_id in SUITE_JOB_IDS.items():
        job = needs[job_id]
        if not isinstance(job, dict):
            errors.append(f"{job_id}: invalid job evidence")
            continue
        state = job.get("result")
        if selected[suite]:
            if state != "success":
                errors.append(f"{job_id}: required {suite} is {state!r}")
            else:
                verified += 1
        elif state == "success":
            verified += 1
        elif state != "skipped":
            errors.append(f"{job_id}: unselected suite is {state!r}")
        if state == "success" and job_id in FOUNDATION_MARKERS:
            outputs = job.get("outputs")
            receipt = outputs.get("foundation_evidence") if isinstance(outputs, dict) else None
            if receipt != foundation_receipt(job_id, sha, event_name):
                errors.append(f"{job_id}: missing or mismatched foundation evidence for checkout SHA")
            else:
                foundation_jobs.append(job_id)
        if state == "success" and job_id == "paid-private-e2e":
            outputs = job.get("outputs")
            for lane in PAID_E2E_LANES:
                receipt = outputs.get(f"{lane}_evidence") if isinstance(outputs, dict) else None
                if receipt != paid_lane_receipt(lane, sha, paid_profile):
                    errors.append(f"{job_id}: missing or mismatched {lane} lane evidence")
    if errors:
        raise GateError("; ".join(errors))
    return {"event": event_name, "selected": sum(selected.values()),
            "verified": verified, "total": len(SUITE_JOB_IDS),
            "fallback_full": fallback_full, "foundation_jobs": sorted(foundation_jobs)}


def main() -> int:
    try:
        event = acceptance_event(os.environ["GITHUB_EVENT_NAME"], os.environ.get("GITHUB_HEAD_REF", ""))
        if sys.argv[1:] == ["import-load-chapters"]:
            print(import_load_chapters(event))
            return 0
        sha = os.environ["GITHUB_SHA"]
        if len(sys.argv) in {3, 4} and sys.argv[1] == "record-paid-lane":
            lane = sys.argv[2]
            if subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip() != sha:
                raise GateError("paid E2E lane checkout does not match workflow SHA")
            profile = resolve_profile(os.environ) if lane == "paid" else "full"
            if lane == "paid":
                if len(sys.argv) != 4:
                    raise GateError("paid lane requires exact crash and grant proof log")
                with Path(sys.argv[3]).open(encoding="utf-8", errors="replace") as log:
                    verify_paid_log(profile, log)
            elif len(sys.argv) != 3:
                raise GateError("unexpected proof log for non-paid lane")
            receipt = paid_lane_receipt(lane, sha, profile)
            with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
                output.write(f"{lane}_evidence={receipt}\n")
            print(f"TOR_PAID_E2E_LANE_OK lane={lane} sha={sha}")
            if lane == "paid":
                print(f"TOR_PAID_E2E_TIMING_OK profile={profile}")
            return 0
        if len(sys.argv) == 4 and sys.argv[1] == "record-foundation":
            _, _, job_id, path = sys.argv
            if subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip() != sha:
                raise GateError("foundation test checkout does not match workflow SHA")
            with Path(path).open(encoding="utf-8", errors="replace") as log:
                receipt = verify_foundation_log(job_id, log, sha, event)
            with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
                output.write(f"foundation_evidence={receipt}\n")
            print(f"TOR_FND07_EVIDENCE_OK job={job_id} cases={len(FOUNDATION_MARKERS[job_id])}")
            return 0
        if len(sys.argv) != 1:
            raise GateError("expected import-load-chapters, record-foundation JOB LOG, record-paid-lane LANE or no arguments")
        payload = read_ci_event(os.environ)
        mode = integration_mode(os.environ["GITHUB_EVENT_NAME"],
                                os.environ.get("GITHUB_HEAD_REF", ""), payload)
        needs = json.loads(os.environ["TOR_CI_NEEDS_JSON"])
        preflight = needs.get("preflight", {}) if isinstance(needs, dict) else {}
        outputs = preflight.get("outputs", {}) if isinstance(preflight, dict) else {}
        if not isinstance(outputs, dict) or outputs.get("mode") != mode:
            raise GateError("missing or inconsistent quick/full gate evidence")
        report = verify(event, needs, sha, mode=mode,
                        require_full=event == "pull_request" and not is_draft_pr(event, payload))
    except (OSError, subprocess.SubprocessError, KeyError, TypeError, ValueError) as exc:
        print(f"TOR_CI_REQUIRED_BLOCKED: {exc}", file=sys.stderr)
        return 1
    print("TOR_CI_REQUIRED_OK " + json.dumps(report, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
