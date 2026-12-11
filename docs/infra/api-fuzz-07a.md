# FUZZ-07A — first source-coverage measurement pipeline

Depends on the accepted FUZZ-05/06A targets (#1749 at 4cdea6c9a95583656dceff10e9b0a248ae9fb641).
One engine (libFuzzer), no new production or fuzz dependencies. This
package does not invent a baseline percentage: successful coverage-job
output is required before marking coverage measured.

The existing smoke job still checks the locked workspace, eight
deterministic release controls and eight ASan campaigns. A separate
coverage job runs only after successful smoke, downloads that workflow
run's synthetic corpus and lock (not a previous PR, cache or external
source), validates target names, regular file names and sizes, hashes
every input, and checks lock identity and completed smoke logs.
Install llvm-tools-preview from the exact pinned Rust toolchain.
cargo fuzz coverage replays the final corpus with source instrumentation;
use explicit build directory/target triple and the matching llvm-cov
and llvm-profdata executables. Limit replay inputs, per-input timeout,
RSS and per-target subprocess duration; any failure fails the job.
No source/dependency lock updates, live service or production data.

Outputs per-target JSON and filtered LCOV, final report.json only after
all targets succeed. Partial evidence remains clearly named partial.json.
Record exact checkout SHA, run ID, lock SHA-256, versions, corpus
fingerprints and actual smoke iteration counts. Retain for 14 days.

Metrics:
- File-level function, line, region and (when exported) branch counts.
- Two denominators: all mapped TOR-owned crate files in this binary and
  the target's explicit passport scope. Neither is whole-project coverage.
- Exact normalized checkout paths under crates/<crate>/src only.
  No dependency, harness, generated external or standard-library files.
- Missing expected file mapping is a distinct unresolved status, not
  fabricated 0% coverage; fail if there is no executed scoped code.
- A zero denominator or unavailable metric has no percentage.
- LCOV records retain executable line counts for follow-up gap analysis.
- Do not sum metrics across eight targets: they overlap.
- This is replay coverage, not coverage of every transient mutation or
  separate release controls, database and browser tests.

The separate job is initially enabled on the existing fuzz workflow
triggers to establish the baseline. Its 45-minute ceiling is an upper
bound, not an expected duration. Review observed runtime before deciding
the regular cadence in FUZZ-08/18; no new scheduled campaign is enabled.
Reference: https://rust-fuzz.github.io/book/cargo-fuzz/coverage.html
and https://llvm.org/docs/CommandGuide/llvm-cov.html .

Six architecture tests cover path filtering, metrics, LCOV, corpus
validation and workflow isolation. They do not prove actual LLVM
compatibility; require exact-head CI and inspect the real output.
