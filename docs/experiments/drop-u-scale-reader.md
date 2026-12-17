# DROP-U-SCALE-02: managed queue with concurrent readers

The million-book planner witness is accepted separately (#1942). This
opt-in test exercises actual paid-to-free transitions under concurrent
HTTP reads in a disposable PostgreSQL/MinIO environment.

- Eight books, eight real encrypted paid chapters each (64 openings).
- Sixteen closed-loop HTTP readers alternate two already-opened encrypted
  chapters, validating status and exact plaintext on each response.
- Two 45-second measurement windows: managed tariff disabled, then enabled.
  Keep all eight due slots leased until readers are responding; release
  them together only in the enabled phase. Require partial queue progress,
  all 64 receipts before the deadline, and reader responses during drain.
- Require exact per-book caps, slots, receipts and immutable chapter
  versions after drain. Verify every chapter's original pinned candidate
  changed only tariff/revision. No skipped HTTP errors are allowed.
- Record request count, elapsed time, p50/p95/p99/max latency, process CPU
  ticks and sampled peak RSS, plus queue drain time and observed overlap.
  CPU ticks are not percentages; RSS excludes PostgreSQL and MinIO.
  Readers use two hot chapters, not unique user sessions or a million
  chapter bodies. Results are not a production capacity claim.
- Run only on a PR head containing `-drop-u-scale-reader-` or the explicit
  manual input. Paid lane gets a 75-minute CI budget only for opt-in
  evidence; normal CI retains its existing budget. Three actual output
  markers are mandatory; missing evidence fails before the SHA receipt.
  Offline shell tests cover all missing-marker cases.

Remaining: resource attribution for PostgreSQL and MinIO, cold/random
reader access, mixed paid/free sessions, concurrency ramps, sustained
load and saturation thresholds. Do not enable production from this test.
