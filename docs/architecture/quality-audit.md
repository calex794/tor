# QUALITY-AUDIT-01 — independent advisory pilot (line I)

Purpose: extend existing RustSec, Doppelscan, modernization, cargo-perf and
ast-grep evidence, not replace them. No production changes, dependencies,
SQL migrations, deployment or CI-required gate changes.

Initial reference main: 42e7102f543e200c1ae620615ed9ff6028b5615e.
The actual workflow scans the immutable tested merge SHA (or manually
selected SHA). All analyzer jobs use that same SHA. Do not compare reports from
different revisions as if they were one baseline.

| Analyzer | Version | Scope / limitation |
| --- | --- | --- |
| rust-code-analysis-cli | 0.0.25 | Every tracked crate Rust source; old grammar, macro and 2024 syntax limitations; test and production functions mixed; metrics are candidates, not defects. |
| cargo-machete | 0.10.1 | Main workspace; no metadata resolution or automatic fixes; renamed/generated/feature dependencies require manual review. Each declared member is checked independently; stderr diagnostics invalidate the report. |
| cargo-geiger | 0.14.0 | tor-web composition root, host target, all features and dependencies including tests; Cargo may build; missing metrics are not zero unsafe; unsafe is not a vulnerability by itself. |
| Squawk | 2.75.0 | Historical migrations on PG 18, SQLx no-transaction directive respected; parse failures separate from lint warnings; existing migrations remain frozen. |
| CodeQL | pinned v4 action | Rust, build-mode none, security-extended. Rust analyzer may execute build scripts. Alerts go to GitHub Code Scanning; no raw SARIF or database published as artifacts. |

Trigger only manual or changes to pilot files, same-repository PRs only.
Independent jobs, bounded time, no new required checks. A failed
job or missing/incomplete output is NOT a successful zero-finding scan.
Report exact source SHA, tool version, exit codes, wall time, positive and
negative controls where applicable, scope, coverage gaps and raw static
reports (seven days). CodeQL security details stay in Security/Code scanning.
Cargo-installed tools use exact versions and published locked dependencies;
downloaded binaries have SHA256 pins. Static scans use offline read-only
containers with bounded resources (Ubuntu 24.04 image ID recorded; tag is
not an immutable image pin). Geiger and CodeQL need a disposable build
runner, not the production VPS; no persisted checkout credentials.

Acceptance: validate parser tests, analyzer controls and report completeness;
review every new candidate category with real source and reproduction.
A parser unable to understand current Rust/SQL must not be used as a gate.
No mass fixes, suppression, changes to historical migration files or
automated blocking based on these first reports. Future PRs should be split
by confirmed root cause, with normal TOR tests. Record cost and coverage
before deciding which tools deserve scheduled or differential execution.

References:
- https://mozilla.github.io/rust-code-analysis/commands/metrics.html
- https://github.com/bnjbvr/cargo-machete/tree/v0.10.1
- https://github.com/geiger-rs/cargo-geiger/tree/geiger-0.14.0
- https://squawkhq.com/docs/cli/
- https://docs.github.com/en/code-security/reference/code-scanning/codeql/build-options-for-compiled-languages

## First run calibration (daa4975c4d8b3d87e0238f65efeae8064d9cfc45)

- Complexity: 1888/1888 Rust reports, 17029 function/closure rows; 499 rows
  with cyclomatic sum >=20, 7 >=100. Sums may include nested scopes; tests,
  closures and declarative route tables are not classified as product debt.
- Squawk correctly distinguished index locking in the two controls; the
  concurrent index still generated unrelated timeout and idempotence warnings.
  The control now validates the specific rule and rejects parse errors. No
  lint is disabled for real migrations.
- Machete rejected the invalid --skip-targets flag; the pinned CLI accepts
  --skip-target-dir. Scan each workspace member independently, reject stderr
  diagnostics (even exit zero), and retain per-member evidence.
- Neither failed first-run control is evidence about product quality. Allow
  the previous audit to finish instead of cancelling its other analyzers.

## CodeQL aggregate evidence

The PR check only reports newly introduced alerts in changed code. The
separate aggregate reads the complete single Rust SARIF run locally, and
prints allow-listed rule IDs, raw result counts and security severity counts
in CI logs and the job summary. Includes zero-count descriptors, but the
catalog is not proof every query ran; suppressed and non-fail-kind entries
are counted separately. Counts are not deduplicated alerts or confirmed bugs.
The two extraction metrics are decoded from existing CodeQL BQRS results
when retained; missing metrics are unknown, never zero. Notification levels
and diagnostic IDs are counted without text or file paths. No full SARIF,
locations, source fragments, flows, fingerprints or CodeQL DB are published.

## Reading the coverage report

Cargo dep-info includes templates, SQL, and other data. The Geiger report
keeps their count separate from unscanned Rust. Missing package metrics,
unknown paths, failed scans, and missing used workspace Rust units fail
the job. Generated or dependency Rust gaps and parser failures leave the
report explicitly partial and produce a workflow warning. Review the
retained logs before drawing conclusions about the affected files.
A completed analyzer job alone cannot establish complete coverage.

## PERF-STATIC-14 — compiler performance pilot

Two opt-in compiler jobs extend this workflow, not the mandatory Integration
Clippy gate. See [PERF-STATIC-14](../infra/perf-static-14-compiler-pilot.md).
The first run is feasibility evidence, not a confirmed optimization.
