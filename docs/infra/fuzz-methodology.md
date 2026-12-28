# TOR fuzzing methodology — FUZZ-04 onward

This is the replacement roadmap for the API-fuzz workstream, not a claim
of completion. Use one coverage-guided engine: cargo-fuzz/libFuzzer, in
the isolated fuzz workspace with pinned nightly, tool and lockfile.
No AFL++, Honggfuzz, LibAFL or engine tournament. Existing deterministic
HTTP and Schemathesis tests remain regression/integration evidence;
do not expand a second fuzzing platform. ASan is the default instrumented
configuration, not a second engine. Never fuzz production endpoints or
use real customer content, credentials, payments or external services.

## Evidence-based workflow

1. Inventory trust boundaries and reachable input handlers from current
   source. Separate static registrations, lexical candidates, confirmed
   call paths, executed tests and runtime feature enablement.
2. Prioritize impact: authorization, money, paid content, untrusted
   parsing, media and resource bounds before low-risk display logic.
3. For each target write a passport: owner, exact source symbols, source
   of input, trust boundary, prerequisites, real limits, expected success
   and rejection, semantic oracles, reproducible seeds, dictionary/
   structured mutations, sanitizer, isolation, resource budgets,
   coverage scope, gaps and evidence. A lexical candidate is not a target.
4. Establish source coverage baseline with cargo fuzz coverage and
   compatible LLVM tools. Record functions, regions and lines, and
   branches only where instrumentation supports them. Scope to TOR-owned
   code rather than dependencies. Review important missed paths; no
   invented project-wide percentage. libFuzzer cov is not line coverage.
5. Exercise valid and invalid data. Prefer fast deterministic pure
   targets; preserve the real parser/validation path. Use generated
   structured values or valid containers around mutated payloads so
   checksums, syntax and framing do not block deeper paths.
6. Reproduce each failure with exact source SHA, lock, input, target,
   sanitizer and command. Distinguish application bugs, oracle bugs,
   resource violations and infrastructure failures. Minimize and
   deduplicate; fix, then keep a regression. No suppression to get green.
7. Minimize the accumulated synthetic corpus with cargo fuzz cmin and
   retain the last verified corpus outside Git, per target and schema.
   Restore only validated compatible inputs; immutable failures and
   regression samples must not be discarded. Never mix private data in.
8. Report actual executed cases, coverage deltas, unique reproducible
   failures, outstanding risk gaps and compute cost. No proof of safety
   from zero crashes alone.

## Campaign profiles (initial proposals)

PR smoke: 30–60 seconds per target; pinned reproducible seed; bounded
runs, time, RSS, input size and per-input timeout.
Daily: 15 minutes per target; varying recorded seed, restore corpus.
Weekly: 60 minutes per target; broader input budgets and reviewed
boundary samples. Targeted investigations: 2–24 hours only when justified.
Real limits belong to passports; do not blindly allocate maximum input
for every iteration. Include deterministic exact-limit controls.
Schedule and storage are not enabled until measured cost, retention,
isolation and failure handling have passed review.

PostgreSQL/MinIO scenarios stay isolated integration tests, not a server
restart on every libFuzzer iteration. Stateful targets exercise pure
domain operations and independent reference models; compare after every
operation and corroborate actual database transactional behavior with
existing integration tests.

## Roadmap and acceptance

| Stage | Deliverable |
| --- | --- |
| FUZZ-03B | Accept eight existing targets with exact locked CI |
| FUZZ-04A | Reproducible literal HTTP inventory and Rust candidate queue |
| FUZZ-04B | Review candidates, trace real callers; add frontend, edge, worker, remote object and operator boundaries; reconcile all known inputs |
| FUZZ-05 | Versioned target passports and input-to-target mapping |
| FUZZ-06 | Audit success controls, oracles and production reachability of eight targets |
| FUZZ-07 | Source coverage baseline and missed critical paths |
| FUZZ-08 | Persistent corpus, minimization, validated restoration and regression replay |
| FUZZ-09 | Dictionaries, structured generators and boundary cases |
| FUZZ-10 | Session and entitlement invariants |
| FUZZ-11 | Money and idempotency invariants |
| FUZZ-12 | Crypto and bounded decompression, including private opener test boundary |
| FUZZ-13 | Import and media decoding |
| FUZZ-14 | Stateful business sequences with reference models |
| FUZZ-15/16 | Remaining reviewed targets and coverage-guided gap closure |
| FUZZ-17 | Reproduce, minimize, classify, deduplicate and track failures |
| FUZZ-18 | Scheduled campaigns and regression monitoring |

Completion requires reviewed known input boundaries, passports for
critical targets, positive/negative controls, source coverage analysis,
persistent corpus, critical business oracles, reproducible triage,
regressions for fixed bugs, no unresolved critical defects, and verified
scheduled campaigns. Each stage requires actual exact-head evidence;
a proposed test is not a passing test.

References:
- https://rust-fuzz.github.io/book/
- https://llvm.org/docs/LibFuzzer.html
- https://habr.com/ru/search/?q=DevSecOps%3A%20организация%20фаззинга%20исходного%20кода
- https://habr.com/ru/search/?q=Немного%20про%20современные%20технологии%20Greybox-фаззинга
