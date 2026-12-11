# FUZZ-01 / FUZZ-02A — HTTP inventory and bounded mutation smoke

## Starting evidence

Main 79871342157e82ee25eb4c67b00472c2e005543a. Reuse the checked RIL taxonomy
rather than invent a second route registry. The current inventory
counts 482 explicit method/path registrations across 410 unique paths,
including 77 /api/v1/ operations (65 paths). OpenAPI describes
52 operations under this prefix: 24 match by method and normalized
route shape, 53 are registration-only and 28 are contract-only.
The contract explicitly includes planned endpoints. Registration
does not establish feature enablement, schema correctness, or reachability
in each runtime configuration. HTML forms, non-prefix JSON endpoints,
conditional features, implicit HEAD and layer middleware need their
own coverage; do not call the prefix count the full attack surface.

Run from repository root:

    python3 tools/fuzz_api_inventory.py
    python3 -m unittest discover -s tests/architecture -p test_fuzz_api_inventory.py
    cargo test -p tor-web --test api_fuzz_smoke -- --nocapture

The inventory first requires existing RIL route governance to pass.
It compares method and normalized parameter shape, preserves wildcard
semantics, rejects ambiguous normalized operations, and emits all
three lists. No hardcoded acceptance count or forced rewrite of the
planning contract. The new architecture tests run under existing
Repository rules discovery.

## First executable HTTP tranche

The existing public demo Axum router is instantiated in-process with
a fixed in-memory catalogue (two public books and one private draft).
The test sends 1280 generated requests from two fixed 64-bit seeds
plus 111 positive/negative controls, to five registered GET operations:

- /api/v1/books
- /api/v1/books/{id}/toc
- /api/v1/books/{id}/toc/window
- /api/v1/chapters/{id}/read
- /api/v1/covers/{id}/{variant}/direct-grant

Mutate numeric/path values, encoded Unicode/invalid bytes, cursor
strings, duplicate parameters and conflicting window selectors.
Bound generation length, per-request timeout and response size.
Every request goes through the actual Axum service. Assert no 5xx,
unexpected redirect, draft disclosure or storage-grant marker.
Validate successful catalogue JSON and exact public IDs; exercise
all valid limits and explicit invalid limits. The other four
operations must fail closed in demo without a reader or object store.
Report seed, case and synthetic path on failure. No credentials,
network clients, live requests, writes, external services, dependencies
or changes to existing CI workflow/gate definitions. Standard Rust
workspace test discovery runs the new test in existing Integration CI.

This is a deterministic seed-based mutation smoke, not coverage-guided
libFuzzer or complete HTTP security testing. The four demo-denial
routes do not exercise successful PG/S3 delivery. It is not a
claim that 1280 requests ran until CI evidence is available.

## Next stages and acceptance

1. FUZZ-02B: build a verified runtime OpenAPI subset with exact
   methods, parameter/response schemas, feature states and fixtures.
   Add a bounded Schemathesis campaign against loopback disposable
   PostgreSQL, separately exercise success and rejection paths.
2. FUZZ-02C: authorization, reader grants, imports, financial POST
   and other authenticated paths; isolated test users and fake
   storage only. Assert no unauthorized side effects, money/ledger
   conservation, no plaintext leak and correct idempotency.
3. FUZZ-03: cargo-fuzz on parsers, archive validation, encrypted
   object metadata and serialization, with persistent regression corpus.
4. FUZZ-04/05: property and state-machine testing of domain invariants
   and legal/illegal command sequences. No real money or real content.
5. FUZZ-06: bounded routine smoke and longer explicitly isolated
   campaigns; pin tools, retain minimized synthetic failure cases,
   record exact source SHA, seed, counts, reachability and oracles.

Do not deploy the test harness or use production endpoints.
No production source changes. Local Rust compiler/rustfmt unavailable;
require existing Repository rules and exact-head Integration CI.
