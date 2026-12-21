#!/usr/bin/env python3
"""On-demand, count-only QUALITY audit. No application request or recurring scan."""
import argparse
import json
import os
from pathlib import Path
import subprocess

SQL = Path(__file__).with_suffix("")
STANDARD = ("flow", "finance", "storage")
RULES = {
    "flow": {
        "flow_card_bounds", "flow_receipt_consistency", "flow_expired_work",
        "flow_direct_daily",
    },
    "finance": {
        "finance_sale_evidence", "finance_refund_evidence", "finance_wallet_tail",
        "finance_wallet_without_witness", "finance_creator_wallet_credit",
        "finance_unrevoked_purchase_pin", "finance_layer_wallet_evidence",
    },
    "storage": {"storage_encrypted_release_binding"},
    "history": {
        "history_wallet_transitions", "history_wallet_tails",
        "history_wallet_without_witness", "history_sale_evidence", "history_creator_lines",
    },
}
PSQL = ["psql", "-X", "-w", "-qAt", "-v", "ON_ERROR_STOP=1", "-f", "-"]


def query(group):
    return (SQL / (group + ".sql")).read_text(encoding="utf-8")


def parse(group, output):
    rows = [json.loads(line) for line in output.splitlines() if line.strip()]
    if len(rows) != len(RULES[group]) or {r["check_id"] for r in rows} != RULES[group]:
        raise ValueError("unexpected audit rule coverage")
    for row in rows:
        if set(row) != {"check_id", "examined", "findings", "limited", "state"}:
            raise ValueError("unexpected audit fields")
        n, findings, state = row["examined"], row["findings"], row["state"]
        if type(n) is not int or n < 0 or type(row["limited"]) is not bool:
            raise ValueError("invalid scope counters")
        if state in ("observed", "attention"):
            if type(findings) is not int or not 0 <= findings <= n:
                raise ValueError("invalid finding count")
        elif state in ("pending", "incomplete"):
            if findings is not None or n != 0:
                raise ValueError("unmeasured result must not contain a zero verdict")
        else:
            raise ValueError("unknown audit state")
    return rows


def run_group(group):
    # Explicit connection selection, no URI or credentials on argv.
    env = dict(os.environ, PGCONNECT_TIMEOUT="3",
               PGOPTIONS="-c default_transaction_read_only=on -c statement_timeout=2000 "
                         "-c lock_timeout=250 -c search_path=pg_catalog,public")
    if group == "history":
        env["PGOPTIONS"] += " -c max_parallel_workers_per_gather=0 -c jit=off"
    script = "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;\n" + query(group) + "\nROLLBACK;\n"
    try:
        result = subprocess.run(PSQL, input=script, text=True, env=env,
                                capture_output=True, timeout=7, check=False)
        if result.returncode:
            raise ValueError("audit query unavailable")
        return {"group": group, "state": "measured", "checks": parse(group, result.stdout)}
    except (OSError, ValueError, KeyError, TypeError, subprocess.TimeoutExpired):
        # Do not publish SQL, database errors, credentials, IDs or partial results.
        return {"group": group, "state": "unavailable", "checks": []}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scope", choices=["all", *RULES], default="all",
                        help="all runs bounded samples only. Select history explicitly for "
                             "the retained wallet and posting scan within the same timeout.")
    args = parser.parse_args()
    if not all(os.environ.get(key) for key in ("PGHOST", "PGUSER", "PGDATABASE")):
        parser.error("set PGHOST, PGUSER and PGDATABASE explicitly (use libpq credentials)")
    groups = STANDARD if args.scope == "all" else [args.scope]
    reports = [run_group(group) for group in groups]
    print(json.dumps({"schema": 1, "reports": reports}, ensure_ascii=False))
    incomplete = any(r["state"] == "unavailable" or any(
        c["limited"] or c["state"] in ("pending", "incomplete")
        for c in r["checks"]) for r in reports)
    findings = any(c["findings"] for r in reports for c in r["checks"])
    # 1 means something to investigate; 2 means incomplete evidence, not clean.
    return 1 if findings else 2 if incomplete else 0


if __name__ == "__main__":
    raise SystemExit(main())
