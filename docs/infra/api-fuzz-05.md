# FUZZ-05 — existing target passports and quality baseline

Stacked on FUZZ-03B #1743 at e235deca1966ee2d0a57305b2cacddda9c6de502. This package records
the actual eight compiled targets and their observed smoke profile.
It is intentionally descriptive: no new fuzz engine, runtime behavior,
dependencies, corpus persistence or coverage claim. Merge the parent
first; rebase/retarget and accept exact-head checks before acceptance.

Machine-readable registry: `fuzz/manifests/targets-v1.json`.

Each passport identifies its owning crate, input/trust source, real
production symbols and limits, current generators and seeds, semantic
oracles, known controls, remaining gaps, next action, coverage scope and
replay configuration. Production source and harness anchors are drift
alarms, not call-graph proofs. All statuses are implemented_smoke_only;
source coverage is explicitly not measured. Architecture tests compare
the target list to Cargo.toml, seed counts to the generator, parameters
to workflow wiring, and source/harness anchors to the checkout.

| Target | Seeds | Main limitation |
| --- | ---: | --- |
| delivery_contracts | 9 | Only Chapter kind is constructed; not testing actual grant construction, entitlement dispatch, URL signing, S3 policy or max ciphertext size. |
| reader_manifest | 4 | 16 KiB raw input cannot reach 100000 UTF-16 block units; large generated cases needed. |
| reader_preview | 8 | HTML oracle is a restricted string checker, not a browser HTML parser or complete XSS proof; URL safety oracle checks only coarse prefixes. |
| encrypted_pack | 5 | Only two members; not reaching 1/4096/4097 member or 16 MiB limits. |
| import_text | 7 | Arbitrary text often rejected before deep chapter parsing; need grammar-based generation. |
| import_zip | 8 | Structured generator is stored-only, fixed two members and four paths; no full valid compressed grammar, explicit symlink/duplicate/case controls or all size/count/ratio boundaries. |
| import_docx | 7 | No independent expected paragraph/tab/break output oracle; current DTD seed is exercised but target does not explicitly assert its rejection. |
| crypto_envelope | 6 | Uses same crypto library and production AAD/hash helpers; not a cryptographic implementation certification or independent AAD format reference. |

Confirmed parent smoke run 48690460223: 8 targets x 10000 runs,
80000 actual iterations, no reported failure. This does not establish
source coverage or absence of defects. The current 16 KiB raw mutation
cap is much smaller than several production bounds. Structured
expansion can reach some larger internal sizes; do not infer that
every production boundary is unreachable just from the input cap.
Keep smoke stable until FUZZ-06 quality changes are reviewed. Add
bounded explicit limit/limit+1 controls and structure-aware generators
rather than raising every target's input budget indiscriminately.

## Reproduction

Use the exact source SHA and tracked fuzz/Cargo.lock; install pinned
nightly and cargo-fuzz as in .github/workflows/tor-rust-fuzz.yml.
After locked metadata/fetch, run from repository root:

    python3 fuzz/seed_corpus.py
    CARGO_NET_OFFLINE=true cargo +nightly-2026-12-01 fuzz run import_zip --sanitizer address -- -seed=1414484550 -runs=10000 -max_total_time=30 -timeout=5 -max_len=16384 -rss_limit_mb=1024

For a saved failing synthetic input, replace the campaign arguments with
the exact artifact path, preserving the toolchain/sanitizer and lock.
Classify harness/oracle errors separately from application failures.
Production OS randomness in crypto_envelope makes ciphertext bytes
nondeterministic; its assertions concern semantic properties.

## Follow-up

FUZZ-06 verifies positive and negative controls and improves the actual
oracles, including a trustworthy independent reference wherever possible.
FUZZ-07 measures TOR-owned functions/regions/lines, not raw libFuzzer
cov counters. FUZZ-08 restores/minimizes corpus between campaigns.
The rest of the boundary inventory is still pending; these passports
do not classify all 485 route bindings or all lexical candidates. Expand
passports when actual new harnesses are implemented.

No production data, live endpoints, real keys or database per iteration.
Browser/SQL/infrastructure integration evidence remains separate.
