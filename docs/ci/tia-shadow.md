# TOR Test Impact Analysis — TIA-01 / I-07, I-09 / S062

## Current stage: shadow only

The existing full acceptance policy is unchanged. The new diagnostic reuses
`select_feature_tests.select()` and `ci_test_map.py` without the ready-PR
full override. It records the candidate suite set and all expanded matrix job
names (currently 16 suites / 22 suite jobs), including why each plan was
conservative. Mandatory select, preflight and ci-required remain outside the
candidate. Existing critical packages, unknown files, Cargo/SQL and web
fallbacks are not relaxed.

Every eligible ready PR's candidate uses the exact synthetic merge checkout,
both event parents, complete no-rename Git diff, run ID and attempt. New
tests/unknown paths still select the full set. Drafts, test/* diagnostics,
explicit 100k profiles and non-PR runs are not calibration samples.
No extra job, Rust build, PostgreSQL, Chromium or fuzz campaign is added.

The required gate still invokes its original verifier and HTML shell checks.
Only afterward a diagnostic compares the candidate with the actual same-run
suite outcomes (including failures). Shadow outputs never feed real gates.
Optional diagnostic steps may fail without changing acceptance: missing,
stale or malformed observations are not proof. No secrets, production data,
deployment, new dependencies or permissions are required.

Artifacts, retained for 90 days subject to repository policy:
- tor-tia-shadow-plan: exact identity, changed paths, candidate, reasons,
  expanded selected/omitted job names.
- tor-tia-shadow-comparison: actual logical suite outcomes and candidate
  omitted jobs. Cancelled or skipped actual jobs are incomplete evidence.
  An omitted failing suite is a possible miss, even if a selected suite also
  failed; classify infrastructure vs actual regression in triage.

`clean_observation` means all actual suites succeeded and the candidate
would omit something; it is not proof of equal defect detection. A zero
reduction result also provides no evidence for a new selection policy.
The current comparison is suite-level, not a per-test or per-line proof;
matrix child outcomes are aggregated by GitHub needs. Use exact job names
and run/attempt IDs with Actions job durations / existing ci_metrics.py for
counterfactual runner-minute estimates. Do not equate saved jobs with time
saved or compare a cancelled run with a successful full one.

## Next stages (not enabled by this change)

1. Inventory actual test invocation IDs, including ignored tests, PG/HTTP
   fixtures, browser journeys, S3, shared helpers, migration and route guards.
   Bind the catalogue to existing suites and S/F IDs. Report gaps, never
   silently drop an unknown test or consumer.
2. Build explicit domain/route/table/fixture dependencies and refine candidate
   selection within suites, including the web crate. Add per-test or bounded
   test-group LLVM file/function evidence from trusted full acceptance, tied
   to build configuration, source identities and test IDs. Execution history
   can expand a static conservative plan; it cannot safely remove unknown
   dependencies or substitute for security/money/state-transition obligations.
3. Re-run changed/new and previously failing tests, and account for moved/
   deleted code and test/fixture changes. Always run required safety smoke.
   Unknown/stale mappings, changed shared contracts, ACL, financial,
   migration/CI infrastructure and explicit full profiles retain full tests.
4. Evaluate representative complete ready PRs and known historical regressions,
   including deliberately seeded selector misses. Require zero unexplained
   omitted failing scenarios, no inventory loss, measured runner-minute and
   latency reduction, and independent review before enabling any reduction.
   A sample with no actual defects cannot establish defect recall.
5. Enable only reviewed low-risk cohorts, with periodic full runs,
   immediate full fallback on uncertainty or a detected miss, and independent
   approval before changing required gate/release policy. Main/nightly/manual
   and exact-SHA deployment acceptance stay full at this stage.

No claim of achieved savings, per-function coverage, or production readiness
until the relevant evidence exists.
