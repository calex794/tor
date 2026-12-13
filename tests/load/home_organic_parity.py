"""Exact same-snapshot pool parity and SQL-plan evidence, isolated CI only."""
import hashlib
import json
import os
import subprocess
import time
from pathlib import Path

OUT = Path(os.environ["HOME_ORGANIC_EVIDENCE"])
APP = os.environ["TEST_DATABASE_URL"]
OWNER = os.environ["MIGRATOR_URL"]
MANIFEST = json.loads(Path("tests/load/home_organic_queries.json").read_text())
QUERIES = MANIFEST["variants"]


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def psql(sql, owner=False):
    p = subprocess.run(
        ["psql", "-X", "-qAt", "-v", "ON_ERROR_STOP=1",
         "-d", OWNER if owner else APP],
        input=sql, text=True, capture_output=True, timeout=90,
        env={**os.environ, "LC_ALL": "C", "PGCONNECT_TIMEOUT": "5"},
    )
    require(p.returncode == 0, p.stderr[-3000:])
    return p.stdout.strip()


def check_guard():
    expected = {
        "GITHUB_ACTIONS": "true", "GITHUB_EVENT_NAME": "pull_request",
        "GITHUB_REPOSITORY": "calex794/tor",
        "GITHUB_HEAD_REF": "i/tor-home-mixed-load-01",
        "PGHOST": "127.0.0.1",
        "TEST_DATABASE_URL": "postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci",
        "MIGRATOR_URL": "postgresql://tor_migrator:tor-load-ci-migrate@127.0.0.1:5432/tor_ci",
    }
    require(all(os.environ.get(k) == v for k, v in expected.items()), "not isolated")
    require(psql("SELECT current_database(),current_user;") == "tor_ci|tor_app", "wrong role")
    require(psql("SELECT current_database(),current_user;", True) == "tor_ci|tor_migrator",
            "wrong migration role")
    prefix = Path("crates/ads/src/repositories/editorial/visibility.rs").read_text().split('r#"', 1)[1].split('"#;', 1)[0]
    source = Path(MANIFEST["baseline_source"]).read_text()
    require(QUERIES["m0"].startswith(prefix + ","), "baseline visibility drift")
    require(QUERIES["m0"][len(prefix)+1:] in source, "baseline SQL drift")
    require(prefix.count("AS NOT MATERIALIZED") == 1, "visibility shape drift")
    candidate = prefix.replace("AS NOT MATERIALIZED", "AS MATERIALIZED", 1)
    candidate += "," + Path(MANIFEST["candidate_source"]).read_text()
    require(candidate == QUERIES["m2"], "M2 source drift")
    require(Path(MANIFEST["m3_source"]).read_text() == QUERIES["m3"],
            "M3 source drift")


def prepared():
    return "\n".join(
        f"PREPARE {name}(bigint,bytea,bigint,bigint,bigint) AS {sql};"
        for name, sql in QUERIES.items()
    )


def visibility_parity_sql():
    # Compare ALL eligible metadata, not only the 512 selected rows.
    # Both definitions run under the original app role and same snapshot.
    old = QUERIES["m0"].split(",\n             live_campaigns AS", 1)[0]
    new = QUERIES["m3"].split(",\n             live_campaigns AS", 1)[0]
    old = old.replace("WITH visible AS NOT MATERIALIZED", "WITH old_visible AS MATERIALIZED", 1)
    new = new.replace("WITH visible AS MATERIALIZED", "new_visible AS MATERIALIZED", 1)
    require(old.startswith("WITH old_visible") and new.startswith("new_visible"),
            "visibility comparison shape changed")
    return ("PREPARE gate_parity(bigint,bytea) AS " + old + "," + new
            + " SELECT count(*) FROM ((SELECT * FROM old_visible EXCEPT SELECT * FROM new_visible)"
              " UNION ALL (SELECT * FROM new_visible EXCEPT SELECT * FROM old_visible)) delta;")


def compare(label, actor, digest, mutation=None):
    tx = "BEGIN ISOLATION LEVEL REPEATABLE READ" + (";" if mutation else " READ ONLY;")
    args = f"{actor},{digest},256,512,192"
    result = psql(
        tx + "\nSET LOCAL statement_timeout='5s';\nSET LOCAL lock_timeout='75ms';\n"
        + (mutation + "\n" if mutation else "") + prepared()
        + "\n" + visibility_parity_sql()
        + f"\n\\echo GATE\nEXECUTE gate_parity({actor},{digest});"
        + f"\n\\echo M0\nEXECUTE m0({args});\n\\echo M2\nEXECUTE m2({args});"
        + f"\n\\echo M3\nEXECUTE m3({args});\nROLLBACK;"
    ).splitlines()
    g, a, b, c = (result.index(mark) for mark in ("GATE", "M0", "M2", "M3"))
    require(result[g+1:a] == ["0"], f"{label}: full live visibility mismatch")
    old, m2, m3 = (sorted(rows) for rows in (result[a+1:b], result[b+1:c], result[c+1:]))
    require(old == m2 == m3,
            f"{label}: candidate row mismatch {len(old)}/{len(m2)}/{len(m3)}")
    require(len(old) <= 512 and len({r.split("|")[0] for r in old}) == len(old),
            f"{label}: invalid pool")
    invalid = label in ("bad-digest", "revoked", "expired")
    require((len(old) == 0) if invalid else (len(old) == 512),
            f"{label}: unexpected pool size {len(old)}")
    return {"case": label, "rows": len(old),
            "sha256": hashlib.sha256("\n".join(old).encode()).hexdigest()}


def explain(label, variant, actor, digest, mode):
    args = f"{actor},{digest},256,512,192"
    result = psql("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;\n"
                  "SET LOCAL statement_timeout='5s';\n"
                  f"SET LOCAL plan_cache_mode='{mode}';\n"
                  + prepared()
                  + f"\nEXPLAIN (ANALYZE,BUFFERS,FORMAT JSON,TIMING OFF) EXECUTE {variant}({args});\nROLLBACK;")
    plan = json.loads(result)
    (OUT/f"{label}-{variant}-{mode}.json").write_text(json.dumps(plan, indent=2)+"\n")
    return {"case": label, "variant": variant, "mode": mode,
            "execution_ms": plan[0]["Execution Time"],
            "planning_ms": plan[0]["Planning Time"],
            "shared_hit_blocks": plan[0]["Plan"].get("Shared Hit Blocks"),
            "shared_read_blocks": plan[0]["Plan"].get("Shared Read Blocks")}


def authority_cases():
    members = []
    for reader in (1, 2, 40, 500):
        uid = int(psql(f"SELECT id FROM users WHERE email_normalized='home-load-reader-{reader}@example.invalid';"))
        digest = hashlib.sha256(str(reader).zfill(43).encode()).hexdigest()
        members.append((reader, str(uid), f"decode('{digest}','hex')"))
    _, uid, digest = members[0]
    cases = [("guest", "NULL", "NULL")]
    for reader, actor, token in members:
        cases.append((f"member-{reader}", actor, token))
    cases.extend([
        ("bad-digest", uid, "decode(repeat('00',32),'hex')"),
        ("revoked", uid, digest,
                f"UPDATE sessions SET revoked_at=now() WHERE user_id={uid} AND token_hash={digest};"),
        ("expired", uid, digest,
                f"UPDATE sessions SET expires_at=created_at+interval '1 microsecond' WHERE user_id={uid} AND token_hash={digest};"),
        ("held-newest", "NULL", "NULL",
                "UPDATE books SET admin_hold=true WHERE id BETWEEN 99961 AND 99980;"),
    ])
    # Additional same-snapshot authority cases: no persistent change to the fixture.
    tiers = """
        UPDATE books SET access_level=CASE id
            WHEN 4060 THEN 'adult' WHEN 4061 THEN 'pro_adult'
            WHEN 4062 THEN NULL WHEN 4063 THEN 'basic'
            WHEN 4064 THEN 'adult' WHEN 4065 THEN 'basic' END
        WHERE id BETWEEN 4060 AND 4065;
        INSERT INTO book_recommendation_audiences(book_id,audience)
        VALUES(4060,'adult'),(4061,'general'),(4063,'adult'),
              (4064,'unreviewed'),(4065,'general')
        ON CONFLICT(book_id) DO UPDATE SET audience=excluded.audience;
    """
    adult = tiers + f"UPDATE users SET adult_enabled=true WHERE id={uid};"
    pro = tiers + f"""
        INSERT INTO user_level_grants(user_id,level,source,granted_by_user_id,is_active)
        SELECT {uid},'pro_adult','moderation',id,true FROM users
        WHERE email_normalized='home-load-admin@example.invalid';
    """
    cases.extend([
        ("guest-tier-audience", "NULL", "NULL", tiers),
        ("member-tier-audience", uid, digest, tiers),
        ("adult-tier-audience", uid, digest, adult),
        ("pro-tier-audience", uid, digest, pro),
        ("revoked-pro-tier", uid, digest,
                pro + f"UPDATE user_level_grants SET is_active=false WHERE user_id={uid};"),
    ])
    return cases, uid, digest


def main():
    check_guard()
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT/"manifest.json").write_text(json.dumps(MANIFEST, indent=2)+"\n")
    scenarios, uid, digest = authority_cases()
    plans = [explain("before-index-guest", "m0", "NULL", "NULL", "force_custom_plan"),
             explain("before-index-member", "m0", uid, digest, "force_custom_plan")]
    # Same additional index in both HTTP arms. It is not a migration or
    # a production index decision. Measure its build time and disk bytes.
    started = time.monotonic()
    psql("""CREATE INDEX home_organic_probe_recent_idx ON public.books(created_at DESC,id DESC)
             WHERE visibility='public' AND visibility_status='active'
               AND NOT admin_hold AND NOT is_deleted;
             ANALYZE public.books;""", True)
    build_and_analyze_ms = (time.monotonic()-started)*1000
    size = int(psql("SELECT pg_relation_size('public.home_organic_probe_recent_idx');"))
    cases = [compare(*scenario) for scenario in scenarios]
    # Rotate all three arms and retain three raw plans per configuration.
    # This is a conservative screening gate, not a capacity claim.
    comparisons = []
    for label, actor, token in (("guest", "NULL", "NULL"), ("member", uid, digest)):
        for mode in ("force_custom_plan", "force_generic_plan"):
            samples = {variant: [] for variant in QUERIES}
            for repeat in range(1, 4):
                variants = ("m0", "m2", "m3")
                offset = repeat - 1
                order = variants[offset:] + variants[:offset]
                for variant in order:
                    plan = explain(f"{label}-r{repeat}", variant, actor, token, mode)
                    plans.append(plan)
                    samples[variant].append(plan["execution_ms"])
            medians = {v: sorted(times)[1] for v, times in samples.items()}
            comparisons.append({"case": label, "mode": mode, "median_ms": medians,
                                "pass": medians["m3"] <= min(200, 0.8 * medians["m0"])})
    evidence = {"cases": cases, "plans": plans, "comparisons": comparisons,
                "extra_index_bytes": size, "index_build_and_analyze_ms": build_and_analyze_ms}
    (OUT/"summary.json").write_text(json.dumps(evidence, indent=2)+"\n")
    print("HOME_ORGANIC_PARITY", json.dumps(evidence), flush=True)
    require(all(c["pass"] for c in comparisons),
            "M3 SQL screen failed; HTTP capacity experiment not executed")


if __name__ == "__main__":
    main()
