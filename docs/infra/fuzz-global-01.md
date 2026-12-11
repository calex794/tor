# FUZZ-GLOBAL-01 — global coverage, ordinary tests and fuzzing

Approved scope: no functional domain omitted. Priorities order work,
not exclude packages. One Rust fuzzing engine: cargo-fuzz/libFuzzer.
Ordinary tests are not fuzzing. LLVM instrumentation measures both;
do not add percentages or claim all-project coverage from a few targets.

Baseline tracked tree a5918bf2cc305019e68e3c8078fa207ed9e3549b: 3,270 tracked files, 21 workspace
crates, 1,171 Rust src files (including 50 named-test candidates), 646
crate test paths, 10 example/bench paths, 91 browser/template files,
39 other crate files, 316 migrations, 50 ops paths, 280 tooling paths,
195 test/fuzz infrastructure paths, 43 .github paths, 429 other paths.
These are tree counts, not executed coverage.

## First implementation

- Lossless dynamic inventory of Git index paths with exact blob identity,
  workspace package and existing architecture owner. Shared contracts and
  web interface have explicit ownership categories. No tracked path lost.
- Ordinary coverage in two isolated CI profiles: existing
  cargo test --workspace --all-targets, default and explicit production
  S3 feature set used by existing CI. Add only --locked and instrumentation,
  no ignored test blanket execution, no real credentials or remote service.
- Use matching stable Rust llvm-tools-preview, no new Rust dependency
  or test framework. Capture actual test summaries, Cargo executable
  paths and raw profiles, merge with llvm-profdata, export owned LLVM
  file metrics and LCOV line identities. Include no dependencies.
- For each of 21 crates and each tracked src file report mapped/executed,
  mapped/uncovered, mapped/no executable lines, or unmapped. Missing
  mappings remain visible. Exact-head data and blob identity required.
- Combine ordinary test configurations by union of executable and hit
  source lines. Optional exact-same-checkout FUZZ-07 JSON + LCOV input
  permits independent libFuzzer and combined line coverage reports.
  Never merge raw profiles across different toolchains. Functions,
  regions and branches remain separately measured per configuration.
  Until actual same-head fuzz evidence is available, mark null/unmeasured.
- Retain per-configuration evidence and global inventory/report for
  14 days. The new isolated PR/manual measurement workflow has no push
  trigger and does not change mandatory integration/release gates.
  Architecture rules explicitly register this new nondeploy workflow.

## Remaining work / acceptance

The first ordinary-test baseline does NOT include ignored PostgreSQL,
MinIO, browser acceptance, live server binaries in every configuration,
doctests, or all optional features. Add those in isolated coverage
profiles using existing CI fixtures. Collect same-head fuzz evidence
after FUZZ-07/08 acceptance; global coverage requires actual union.
Separate test-only code in src using compiler-aware classification;
named files are hints only. Until that is done, the line denominator
is LLVM-mapped src lines (may include test code), not production-only.
Track missing files, functions and critical invariants; JavaScript,
SQL, shell/Python/config paths get appropriate evidence instead of
a fake Rust coverage number. Review dormant features explicitly;
do not enable frozen product features merely for coverage.

Target: every domain and input classified, no unjustified exclusions,
all critical invariants tested, aspirational >=95% production lines
and functions after the real denominator is established. No threshold
gate yet. Add comparable baseline/diff regression gate after measuring
cost and configuration coverage; do not suppress failing existing tests.

Run:
    python3 tools/global_coverage_inventory.py
    python3 -m unittest discover -s tests/architecture -p test_global_coverage.py

References:
https://doc.rust-lang.org/rustc/instrument-coverage.html
https://llvm.org/docs/CommandGuide/llvm-cov.html
