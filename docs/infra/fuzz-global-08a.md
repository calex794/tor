# GLOBAL-08A — partial same-checkout evidence

Historical checkout: 980cfe2facb0e405c5bc2c45fa875143c9f2e196
(PR #1756, head af301138). This is not a measurement of the new head.
The integration run 49038453615 completed 23/25 jobs successfully;
postgres-runtime (reading) failed H-09 with one unexpected HTTP 503,
and ci-required correctly failed. The other ten runtime profiles succeeded.
Ordinary coverage run 49038453597 and libFuzzer run 49038453583 succeeded.

## Evidence

17 artifact ZIPs were read without extracting executable content.
All reports refer to the same checkout. Test file blob identities were
checked against the ordinary coverage inventory. The original, not minimized,
fuzz LCOV file sets match the per-target owned-file registry. All ten
manifest targets are present. Union distinct tracked path and line-number
identities; do not sum overlapping coverage counts. LLVM JSON and LCOV line
metrics differ for 693 per-target file records, so keep those metrics
separate and use LCOV line identities for the line union, as in GLOBAL-06A.

| Evidence | Covered | Mapped | Percent |
|---|---:|---:|---:|
| Ordinary default + S3 | 51,605 | 157,673 | 32.7291 |
| All 12 available test profiles | 141,246 | 158,819 | 88.9352 |
| Tests + ten libFuzzer targets | 141,267 | 158,819 | 88.9484 |

Fuzzer increment: 21 previously unhit test-mapped lines; no additional
executable lines. 1,124 of 1,195 Rust source paths mapped, 71 unresolved.
17,552 mapped lines remain uncovered. At this denominator, 9,612 additional
hits would reach 95%. This is partial, mixed production/test source evidence,
not a verified 95% production-only target or a full-project percentage.

| Crate | Uncovered mapped lines |
|---|---:|
| web | 9,578 |
| books | 1,851 |
| commerce | 1,249 |
| reading | 1,007 |
| recommendations | 901 |
| discussions | 712 |
| social | 487 |
| storage | 411 |
| accounts | 393 |
| remaining | 963 |

JavaScript: 18/32 assets observed, 86,407/170,700 observed UTF-16
units executed (50.6192%); 14 assets unresolved. Browser identities
agree between both reports. Total tracked JS units: 249,633.
SQL: all 318 tracked migrations applied in fresh and upgrade lanes,
462 syntax-checked paths and 160 not measured, total 940 scoped paths.
All SQL file blob identities match the inventory. Migration application
is not routine or trigger execution coverage.

## Artifact provenance

- Integration 49038453615: 16647715544, 16646781636, 16646661194,
  16646434346, 16646415101, 16646362190, 16646291824, 16646153158,
  16646117149, 16644998453, 16646703870, 16645493475, 16645277801.
- Ordinary 49038453597: 16644752747, 16643594701, 16646057116.
- Fuzz 49038453583: 16646146131.

## Next acceptance

Include the exact two diagnostic test blobs from #1765. That package
passed PostgreSQL reading (8 successful previews, 10 HTTP 429, no 503)
and analytics; its only independent CI blocker was a Docker image pull.
This does not prove that the instrumented H-09 failure is resolved.
Retain existing timeouts, assertions, pool capacity and response contract.
Re-run instrumented acceptance with visible static 503 source/stage
diagnostics and complete the missing reading profile. Recompute the gap
queue on the new exact checkout before targeted tests, beginning with
web and the next largest unresolved domains. No production modification,
no deployment, no disabling tests. Keep #1765 open pending unified acceptance.
