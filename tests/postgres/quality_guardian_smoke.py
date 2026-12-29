#!/usr/bin/env python3
"""Actual migrated PG schema, rollback-only negative controls."""
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import quality_guardian as guardian

DB = "tor_migrations_fresh"


def rows(group, fixture):
    # Test-only writes never run through the operator audit. The transaction is
    # rolled back even when a statement fails; connection is the disposable DB.
    env = dict(os.environ, PGOPTIONS="-c statement_timeout=5000 -c lock_timeout=250 "
                                     "-c search_path=pg_catalog,public")
    # Match the production history audit's bounded, non-JIT planner settings.
    # Retain the existing statement and subprocess time limits.
    if group == "history":
        env["PGOPTIONS"] += " -c max_parallel_workers_per_gather=0 -c jit=off"
    script = """
BEGIN;
DO $$ BEGIN
    IF current_database()<>'tor_migrations_fresh' THEN
        RAISE EXCEPTION 'not the disposable quality guardian test database';
    END IF;
END $$;
""" + fixture + "\n" + guardian.query(group) + "\nROLLBACK;\n"
    result = subprocess.run(guardian.PSQL, input=script, text=True, env=env,
                            capture_output=True, timeout=20, check=False)
    if result.returncode:
        # This is isolated CI data, never a production error report.
        raise RuntimeError(result.stderr)
    return {row["check_id"]: row for row in guardian.parse(group, result.stdout)}


def main():
    if os.environ.get("PGDATABASE") != DB:
        raise SystemExit("requires disposable migration fixture")
    for group in guardian.RULES:
        result = guardian.run_group(group)
        assert result["state"] == "measured", group
        assert all(not c["findings"] for c in result["checks"]), result

    flow = rows("flow", """
        INSERT INTO public.flow_engine_pages
          (digest,shard,key_id,nonce,manifest,cards,issued_ms,expires_ms,last_ordinal,pending_count)
        SELECT decode(repeat('00',32),'hex'),0,1,decode(repeat('01',32),'hex'),
               decode(repeat('01',11),'hex'),1,n-1800000,n-900000,1,1
        FROM (SELECT floor(extract(epoch FROM transaction_timestamp())*1000)::bigint n) t;
        UPDATE public.flow_commerce_state SET phase=4;
        INSERT INTO public.flow_commerce_daily
          (day,purchases,gross_minor,refunds,refunded_minor,swaps,swapped_minor,
           platform_net_minor,creator_net_minor)
        VALUES ((transaction_timestamp() AT TIME ZONE 'UTC')::date,1,100,0,0,0,0,10,90);
    """)
    assert flow["flow_receipt_consistency"]["findings"] == 1, flow
    assert flow["flow_expired_work"]["findings"] == 1, flow
    assert flow["flow_direct_daily"]["findings"] == 1, flow

    finance = rows("finance", """
        WITH actor AS (
            INSERT INTO public.users(email_normalized,display_name,password_hash)
            VALUES ('quality-guardian-ci@example.invalid','Quality Guardian Fixture',
                    '$argon2id$ci-placeholder') RETURNING id
        )
        INSERT INTO public.reader_wallet_accounts(user_id,balance_minor)
        SELECT id,1 FROM actor;
        INSERT INTO public.reader_wallet_entries
          (user_id,kind,delta_minor,balance_after_minor,reference)
        SELECT user_id,'verified_funding',100,100,'quality-guardian-ci-funding'
        FROM public.reader_wallet_accounts;
    """)
    assert finance["finance_wallet_tail"]["examined"] == 1, finance
    assert finance["finance_wallet_tail"]["findings"] == 1, finance
    assert finance["finance_wallet_without_witness"]["findings"] == 0, finance
    # The tail matches, but an older transition outside the 512-row sample
    # is off by one. Only the first balance has no known predecessor.
    history = rows("history", """
        WITH actor AS (
            INSERT INTO public.users(email_normalized,display_name,password_hash)
            VALUES ('history-guardian-ci@example.invalid','History Guardian Fixture',
                    '$argon2id$ci-placeholder') RETURNING id
        )
        INSERT INTO public.reader_wallet_accounts(user_id,balance_minor)
        SELECT id,601 FROM actor;
        INSERT INTO public.reader_wallet_entries
          (user_id,kind,delta_minor,balance_after_minor,reference)
        SELECT a.user_id,'verified_funding',1,seq+(seq>=2)::int,
               'quality-guardian-history-'||seq
        FROM public.reader_wallet_accounts a CROSS JOIN generate_series(1,600) seq
        ORDER BY seq;
    """)
    assert history["history_wallet_transitions"]["examined"] == 599, history
    assert history["history_wallet_transitions"]["findings"] == 1, history
    assert history["history_wallet_tails"]["examined"] == 1, history
    assert history["history_wallet_tails"]["findings"] == 0, history
    # Repeat the production read-only interface after rollback; no negative
    # control may persist into the normal migration checks.
    for group in guardian.RULES:
        result = guardian.run_group(group)
        assert result["state"] == "measured", group
        assert all(not c["findings"] for c in result["checks"]), result
    print("TOR_QUALITY_GUARDIAN_PG PASS scopes=4 rules=17 rollback_negative_controls=5")


if __name__ == "__main__":
    main()
