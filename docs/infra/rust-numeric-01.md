# RUST-NUMERIC-01 / I-02, D-05, D-08, S062

Baseline: Production audit run 48298878880, checked merge snapshot
2d1d2a6d1eedfe4aef1a159e5838bff9a80aa583; base main 8f07eac5.
The combined modernization run 48305675732 also reports 931 numeric
diagnostics; these counts are advisory, not confirmed defects.

| Rule | Count |
| --- | ---: |
| cast_sign_loss | 335 |
| cast_possible_wrap | 327 |
| cast_possible_truncation | 207 |
| cast_precision_loss | 57 |
| unchecked_time_subtraction | 3 |
| float_cmp | 2 |

473 positions in source (including inline tests), 458 in separate
tests/examples/benches. Per-domain totals: web 261, books 207,
storage 75, traffic_behavior 75, search 65, recommendations 58,
reading 53, ingest 48, observability 35, imports 13, commerce 12,
route_intelligence 8, contracts 6, ads 4, social 4, accounts 3,
discussions 2, mail 2. Source/test classification is path-based.

## First bounded commerce slice

- Batch quote: already bounded to 2..20 offers and positive prices.
  Checked count conversion and subtraction preserve rounding and
  allocation; existing near-i64::MAX and overflow tests retained.
  New max-batch test checks one minor unit per line and rejects 21 offers.
- Layer economics: compare authoritative positive count in usize;
  check count-to-u64 before snapshot insert. Existing error variants,
  query ordering, locks, SQL and transaction ownership are retained.
- Layer provenance: check count and percent conversions; checked u16
  sum rejects impossible oversized share schedules rather than wrapping.
  Retain exact 100 percent requirement and existing failure variant.

Five production cast coordinates addressed; additional arithmetic
hardening is not a measured lint reduction. No claim of exploitable
bugs in previously bounded conversions. Test-only casts and composition
paths remain for separate review. No new dependencies, shared contracts,
schema, public APIs, CI gate, edition change or deployment.

Acceptance: cargo fmt, tor-commerce unit and PostgreSQL regression,
required Integration CI and Repository rules. Re-run the existing
modernization audit on an integrated snapshot; report actual reductions
by profile without counting duplicate source paths as new bugs.

## Commerce follow-up review

- Draft composition: checked conversion of addition/removal counts and
  checked projected member count. Preserve existing upper limit 100,
  stale draft behavior and SQL; no new membership rule.
- Two casts in layer_composition.rs are deferred to integration with
  #1647/#1659, which already modify that file. Existing bounded input
  validation limits the conversion to 200 IDs; review arithmetic there
  after integration rather than editing conflicting copies.
- Three test-only casts (two bounded fixture indices and one offer count)
  are retained intentionally: small fixed test inputs, not production
  values. No additional unsafe code or lint suppression.

All 12 baseline Commerce coordinates reviewed: seven prepared edits,
three test-only retained, two deferred. Actual reductions need CI.

Next: storage/pack boundaries, accounts/time, books/imports, remaining
domains, and test-only triage.
Classify each reviewed position as corrected, bounded/safe, intentional,
or deferred with rationale. No blanket lint suppression.
