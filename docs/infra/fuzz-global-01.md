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


## FUZZ-GLOBAL-02A/03A — measured baseline and report correction

Actual standard-profile run 48709009135, artifact 16485765284,
checkout 7dc9fd0705f7ace182e2b728d8967498d3119623: 1,017 mapped
src files (500 with executed lines), 48,652/143,589 mapped lines,
4,194/11,032 functions, 56,943/136,494 regions; 1,306 passing tests,
923 ignored tests, 304 test/server binaries and 4,306 raw profiles.
The denominator includes compiler-mapped test code in src and excludes
154 unmapped files, not a whole-production coverage percentage.
The S3 job completed test execution but failed exporting duplicate
normalized LLVM source paths. Correct the exporter, not application
assertions: allow distinct path spellings resolving to the same tracked
file; union exact LCOV line identities, retain raw alias metadata, leave
non-line metrics null for aliases rather than adding overlapping counts.
Repeated identical raw source records and duplicate lines inside a
record still fail. The next actual S3 run must confirm this diagnosis.

The existing manual tor-pg-runtime.yml now offers collect_coverage
(default false). It instruments the existing three disposable
PostgreSQL shards (foundation, reading, commerce), disables the build
cache for opt-in only, disallows a previous-SHA cutover in the same
measurement, retains its current fixture setup, tests, and gates, and
collects successful-job Rust evidence from mapped ELF binaries and
flushed profiles. No new test command or blanket --ignored invocation.
The foundation shard also runs the existing ordinary baseline, so its
numbers are not a pure PG-only count. Opt-in timeout ceiling 75 minutes.
No raw profile/binary or credential artifact; only source metrics.
The regular manual suite and automatic integration CI remain unchanged.
Run the manual coverage option on the accepted exact source SHA;
combine its three JSON profiles with ordinary and fuzz evidence only
at matching SHA. MinIO-specific profiles, browser JS and complete
production-only denominator remain pending. A killed process may not
flush profiles; instrumentation does not prove execution of each
possible feature or branch. The GitHub connector cannot dispatch this
new manual input in this session; actual PG measurement remains open.


## GLOBAL-03B — runtime instrumentation without diverging the CI suites

Run 48767277690 failed the existing exact equality guard between the
manual PostgreSQL job and its automatic counterpart. The guard remains
unchanged. All four manual suite job bodies are mirrored exactly into
tor-integration.yml, retaining the existing preflight gate difference.

Eight runtime coverage profiles: PostgreSQL foundation/reading/commerce,
MinIO storage, MinIO cover, and existing paid/free/import E2E lanes.
The ordinary test commands, fixture services, suite selection, and
mandatory success gates are unchanged. Coverage mode is opt-in:
manual collect_coverage (default false) OR an explicitly named PR
branch with the delimited -test-coverage- marker. The current #1752
branch qualifies. Normal push, workflow_call and unmarked PRs do not
instrument. No new workflow or extra full runtime test invocation.
Coverage opt-in skips Rust build cache, requires a fresh target and
rejects mixing a previous-SHA cutover. Use the same pinned compiler,
record actual raw profiles and coverage-mapped ELF binaries, and
export only successful-run owned-source JSON. Opt-in time ceilings
are 60–90 minutes; regular ceilings are preserved. Environment-cleared
or killed subprocesses may not flush data; that remains a mapping gap.

The previous manual-only dispatch limitation is no longer a blocker
for this explicitly marked PR. Actual eight-profile measurement and
source-SHA-compatible union still require CI evidence. The 923 ignored
tests are not blanket enabled: existing suite filters remain as-is.
No claim that all ignored test identities have been reconciled.


## GLOBAL-03C — actual integration evidence and collector repair

Run 48768856336: both ordinary profiles passed. Union at source
24544aacf562bf0c60baddfb8737d60d7ba0d1d8 is 50,584 / 154,754 mapped
lines (32.687%), 1,093 mapped files, 78 unmapped. This supersedes the
default-only measurement, not a production-only denominator.

Run 48768856507: six runtime profiles emitted evidence. MinIO Storage
passed its existing tests, but coverage collection failed because actual
test executable paths were target/debug/build/tor-storage/<hash>/out
and target/debug/build/tor-imports/<hash>/out, not only deps/examples.
Scan those bounded paths and conventional build/<crate>-<hash>/out,
retain only executable ELF files with coverage maps, deduplicate inode
aliases, reject path escapes. Earlier runtime reports may therefore
underrepresent executed code and remain provisional.

Reading shard failed the existing
h_09_cpu_import_keeps_http_responsive_under_pool_pressure test with
HTTP 503 rather than accepted 200/429. Do not relax the assertion,
automatically retry requests, or infer the cause merely from coverage
instrumentation. This requires separate diagnosis.

The equality guard was also right to reject four central job bodies:
they differed from their manual equivalents by a blank line at EOF.
Restore exact byte identity with the original preflight gate difference,
keep the existing 55-minute S3 cover timeout (observed successful),
and leave the guard intact. Re-run acceptance. No production changes.
