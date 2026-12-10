# FUZZ-03A — coverage-guided offline Rust smoke (I/C/G; B-03, B-04, S034)

## Accepted checkpoint

Base 5fff95a2ad685be809f79264dcbdfaa064d20bd1. FUZZ-02A/B/C1 accepted in main:
1391 demo HTTP requests, 642 PostgreSQL requests, 174 Schemathesis
cases and 264 synthetic checkout requests/controls passed (2471
successful cases, not unique coverage). One decoded lexical cursor
defect fixed and verified. FUZZ-02C2 #1738 remains separate, with
paid MinIO acceptance passed (192 generated requests + 8 controls),
and was merged as 46d1f26cb3534bbf53e9e3abed34174393eb9455.

## Four libFuzzer targets

| Target | Production interfaces | Oracles |
| --- | --- | --- |
| delivery_contracts | ObjectId, PositiveId, ObjectRef, SecretValue, TTL | Canonical lowercase ID, positive numeric IDs, size/digest checks, TTL bounds, redacted Debug |
| reader_manifest | reader_blocks, ReaderVersionManifestV1 | Normalized roundtrip, at most 200 blocks, UTF-16 lengths, valid offsets, exact completion |
| reader_preview | render, render_protected, GuestPrefix, excerpt_from_projection | Only expected balanced generated markup, bounded offsets, no raw plaintext/link attributes in protected text, bounded guest projections and consistent stored selection |
| encrypted_pack | prepare_encrypted_pack, verify_download, frame, verify_ciphertext | Exact immutable byte concatenation, ranges, changed byte/length rejection, foreign frame identity and invalid inventory rejection |

These are in-process coverage-guided targets with semantic invariants,
not additional HTTP counts. PACK uses synthetic opaque bytes and
checks physical integrity, not AES-GCM correctness or actual grants.
Protected rendering uses a synthetic PUA mapping, not a font/DRM
certification. No runtime configuration change, external I/O, keys,
customer data, database or object store. No new application dependency.

## Reproducible bounded CI

Separate non-publishable fuzz workspace, no production workspace member
or root lockfile changes. Pin cargo-fuzz 0.13.2, libfuzzer-sys 0.4.13,
dated nightly-2026-12-01. The first successful specialist run
48668434932 used merge candidate 661683c9f00d68db28b58e6351504da209f6035c.
Artifact 16466516055 contains the resolved 68-package fuzz/Cargo.lock,
SHA-256 6d09bcf97276e6fe0eb7373c14989040efbeb1a0b1eb9ed6fbc6441bfc610044.
All four targets reached 10000 runs (40000 total); no ASan or assertion
failure was reported. libFuzzer cov counters were 241, 465, 1238, 342
respectively (instrumentation coverage, not percentages).
Commit the exact resolved lock, require locked metadata and fetch,
then build and run offline and reject changes to either lock.
Repeat exact-head CI before acceptance; unrelated root dependency security
findings are handled separately in #1741. Both production crates use default features
off; no PG or S3 provider enabled. Build ASan-instrumented targets.
Run offline with 26 synthetic seed files, seed 1414484550, up to 10000
iterations or 30 seconds per target, 5-second individual timeout,
16 KiB input and 1024 MiB RSS limit. Outer per-target timeout 180 seconds;
job timeout 20 minutes. Actual iterations depend on engine/time limits.
Attempt all four, preserve nonzero status, upload synthetic corpus,
crash inputs, logs and resolved lock for 14 days. Record tested SHA.

PR/push path triggers include contracts, storage, root manifests and
fuzz harness; manual workflow also available. Existing integration
and repository rules are unchanged. Static tests verify the standalone
manifest, deterministic corpus and explicit bounds. No branch protection
or release/deployment workflow change. This specialist workflow is
not yet a mandatory branch protection gate. Require actual success
before accepting this PR; do not treat successful compilation alone
as completed fuzzing. No local cargo/rustfmt; CI is authoritative.

Run with installed pinned toolchain and cargo-fuzz, from repository root:

    python3 fuzz/seed_corpus.py
    cargo +nightly-2026-12-01 fuzz run reader_preview --sanitizer address -- -seed=1414484550 -runs=10000 -max_total_time=30 -timeout=5 -max_len=16384 -rss_limit_mb=1024

Use the engine's minimized synthetic failure and exact dependency
lock for regression; do not suppress a crash or weaken an invariant
to gain a green result. Expand in FUZZ-03B to import/archive/crypto
decoders, then domain property tests, command state machines and
longer campaigns. No claim of exhaustive coverage or certification.

References: https://rust-fuzz.github.io/book/cargo-fuzz/ci.html
and https://docs.rs/crate/cargo-fuzz/0.13.2.
