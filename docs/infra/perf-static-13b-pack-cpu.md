# PERF-STATIC-13b — isolated PACK CPU / Tokio latency experiment

Run the exact existing verify_full_pack and decode_exact_frame functions
in a Release binary. No production code, dependencies, migrations, S3,
PostgreSQL, deployment or settings changes. This compares the two execution
contexts, not the complete S3 admission implementation from PERF-STATIC-13a.

Use one deterministic Unicode PACK, 512 chapters, approximately 64 MB decoded.
Construction and an exact proof are checked before measurement. The corpus is
highly compressible; record encoded and decoded sizes, and do not generalize
to arbitrary books or network throughput.

For one and two Tokio worker threads, compare idle, inline full proof and
spawn_blocking full proof. Four trials per case, alternate order, new runtime
per trial, one proof in flight. Two reader-frame decode tasks each issue 400
scheduled operations, and a third task measures 400 timer wakeups, every 5 ms.
Loaded cases run 16 full proofs at scheduled 120 ms intervals. Record scheduled
time to reader completion, reader service and start delay, timer lag and proof
wall time. Absolute deadlines preserve lateness instead of silently shifting
the schedule after stalls. No timing threshold is a CI success criterion;
exact proof, SHA/length checks and all sample counts are required.

The report validates all 24 cases and preserves raw timings, revision, toolchain,
CPU information and process resource summary. Percentiles use nearest rank;
the summary reports median trial percentiles and worst observed reader delay.
These are in-process CPU measurements, not real HTTP requests or S3 Range
latency. Real PostgreSQL/MinIO behavior remains covered by the existing
integration acceptance for #1455; mixed HTTP and multi-lane CPU contention
require a later separate experiment. No acceleration claim until results
exist, and no production configuration change based on a hosted runner alone.
