# RUST-NUMERIC-04 / G-05, G-07, G-09, S025, S062

Baseline: Production audit 48298878880 / artifact 16282826115.
Base main 8f07eac5a183967645e4f59e5979b89cea8a864c.
All 48 baseline Ingest numeric coordinates classified.

| Path under crates/ingest | Prepared | Retained |
| --- | ---: | ---: |
| src/repositories/s3.rs | 3 | 0 |
| src/services/cover_worker.rs | 4 | 0 |
| src/services/image_pipeline/orchestrator.rs | 8 | 0 |
| src/services/image_pipeline/transform.rs | 0 | 20 |
| examples/cover_codec_bench.rs | 0 | 5 |
| tests/image_pipeline.rs | 0 | 4 |
| tests/s3_provider.rs | 0 | 4 |
| Total | 15 | 33 |

## Storage and worker

Use checked signed/unsigned conversions for S3 lengths and the worker's
source and variant sizes. Preserve the 8 MiB source/variant upload cap,
digest verification, existing error variants, immutable public keys,
ACL ownership, worker leases, and network operations for valid inputs.
Reject an unrepresentable or overflowing max_bytes+1 stream limit before
provider I/O, instead of wrapping to zero in release. Missing
Content-Length remains allowed with the bounded stream; negative or
oversized lengths fail closed. No change to public APIs or dependencies.

## Cover recipe preservation

The old cascade decision takes the maximum of width/380, height/570,
width/150 and height/220 and compares it strictly to 4.0. All accepted
source dimensions are positive and <=5000; each integer is exactly
representable as f32. For those dimensions the decision is equivalent
to width>600 OR height>880. Checked each axis over all 5000 possible
values in a local float32 model (10000 comparisons, no differences).
Add Rust tests for both boundaries, extreme aspect ratios and every
allowed side value. Tests are prepared, not yet run by Rust CI.

Do not change existing f32 rounding in transform.rs: it is part of the
legacy center-crop/resize recipe, not an unsafe unbounded conversion.
The decoded input and targets are bounded, nonzero dimensions; the
resulting crop widths and heights are rounded and clamped. Some
integer rational reformulations can change a pixel and the encoded
digest. Twenty diagnostic positions are deliberately retained to
preserve both existing recipe versions. No codec or geometry change.

Five offline benchmark precision conversions are retained: bounded
output pixel counts and at most 500 samples, ratios used for reported
statistics rather than production decisions. Three fixture byte
truncations intentionally generate RGB channels; one fixture RIFF
length conversion and four fixed S3 fixture sizes are bounded.

## Acceptance

15 diagnostic coordinates prepared for correction, 33 retained with
rationale. No lint suppression, schema change, new dependency,
recipe version change, merge, or deployment. Required Integration CI,
Repository rules, existing real S3/PG worker and image regression tests
plus the added boundary tests; repeat combined audit before measuring
actual reductions.
