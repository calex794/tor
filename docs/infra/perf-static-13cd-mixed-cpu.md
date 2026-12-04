# PERF-STATIC-13c/d — combined CPU and S3 Range / memory smoke

Depends on the accepted PERF-STATIC-13a proof implementation. Keep the existing
S023/G09/REC/finance shared-PG HTTP contention acceptance and the separate
13b Release CPU comparison; neither is replaced.

Add one Linux-only ignored test to the existing free_author_s3_pg MinIO target.
Use private disposable loopback MinIO and a synthetic 256-chapter Unicode PACK.
Two actual S3 Range readers run 100 scheduled reads each per phase. Compare
idle and mixed with two Tokio threads. Loaded case starts six bounded lanes:
two Argon2id verifiers (three each), one real PACK compression, one actual
independent S3 full proof lane (four proofs), two cover encodes in one lane,
and twelve full import parse/fingerprint operations in one lane.
All outputs must remain exact and at least one read must overlap work.
The pure CPU lanes are explicitly driven in the test, not the complete
production job admissions, queues, HTTP authorization or PostgreSQL routes.
No new workflow, dependency, production flag or migration.

A separate OS thread samples Linux process VmRSS every 10 ms throughout each
phase. Print baseline, sampled maximum, after-phase RSS and p50/p95/p99/max
scheduled Range-read completion, overlap, wall time and build profile.
Raw source fixtures are retained in both phases. Sampling can miss transient
peaks and allocator-retained memory is not a leak. One ordered pair is a smoke
test, not production capacity or a statistically controlled Release result.
Do not alter limits based solely on these observations. No performance-ratio
gate; existing correctness, S3 integration and fail-closed checks remain.
