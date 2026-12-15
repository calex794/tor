# FLOW-NEXT-01/02 — evidence-only page-proof comparison

Base: main 6261a59b40b31256e3e5e7c27ee0446d896b58b6. Independent from working HOME-UNIFIED #1890; never merge this evidence branch wholesale. No installed migration, runtime, route, feature flag, pool, limit, or VPS change.

## Why now

HOME-UNIFIED-22 measured 65,000 newly durable card opportunities in the first 10-second 100 RPS quiet interval; the existing 100,000-proof cap subsequently filled and durable opportunities stopped increasing. A complete HTML strip is not evidence of complete FLOW analytics. Existing contract: 900-second TTL; 60% of a card visible continuously for 1,000 ms in a foreground tab; independent opaque proof per occurrence; no actor identity or billing authority.

The Google Cloud article published August 18, 2023 describes creator analytics from YouTube service logs, subsequent processing, sessionization and metadata enrichment. This supports separation of ingestion and processing, not a claim that YouTube uses our proposed page-proof protocol.

## Compare three architectures

A. Existing card proof / indexed row per occurrence. Reference, including exact live authorization, opportunity denominator, monotone event state, expiry, collector-health and replay behavior.

B. One opaque random page proof and durable ordered occurrence manifest, per-page event bitmaps. Retain the same metadata and granularity. For n cards each mask uses ceil(n/8) bytes. Page v1 model uses two header bytes, 9 bytes per organic occurrence, 25 per editorial occurrence (positive book ID, surface or canonical slot code, campaign ID and revision). At 65 cards: 587 bytes for an organic manifest or 843 with 16 editorial occurrences; three masks = 27 bytes. These are payload sizes, not SQL heap or process RSS. Repeated book IDs at different occurrences are distinct. No account IDs, sessions, URLs, IPs, browser identity or personal history in this manifest.

C. Authenticated self-contained page token, only after B and durable event journal are demonstrated. Still needs a durable issuance witness and replay receipts; stateless validation is not stateless accounting. Do not treat possession or a valid signature as proof of human attention. Use reviewed authentication and rotation, domain separation, fixed bounds, canonical parsing, trusted server timestamps. No new cryptography dependency in this first experiment.

## Current experiment

- Rust test-only integration model: canonical manifest codec with malformed/truncated-input rejection; 1..128 slots; exact mask length and zero padding; independent per-occurrence oracle, partial denial, early view, expiry, out-of-order events and idempotent monotone deltas. The model accepts caller-provided authorization and view evidence, not untrusted HTTP claims. No token authentication, real actor checks, event journal or browser endpoint implemented.
- Existing guarded disposable exposure_pg fixture invokes temporary PostgreSQL comparison using LIKE installed flow_observation_proofs INCLUDING ALL (current columns/checks/indexes; not production triggers or runtime behavior). Candidate temp table keeps digest, manifest, three masks, DB issuance/expiry/hour, primary key and expiry index. Synthetic 1,000 organic pages, 1,000 mixed pages, 10,000 mixed pages = 65k/65k/650k equivalent card occurrences. Verify count/render/view/click/unseen totals and manifest lengths; report actual heap/index/total bytes and synthetic insert time. Roll back; no writes to real proof/aggregate tables by this probe. No claim of WAL cost, runtime throughput, catalog eligibility, exact per-slot SQL parity, concurrency, callback security, or multi-million durable storage.
- The independent JS model checked 128 manifest widths, rejected 108,736 malformed inputs, and compared 7,168 batches / 411,648 individual occurrences with a naive oracle. This is separate model evidence only; real Rust and PG execution requires CI.

## Required invariants before any serving path

1. Preserve opportunities per eligible issued occurrence (even when no JavaScript and no DOM callback). Never manufacture a view from an opening, click or unknown. A click/view implies rendered, not the converse.
2. Keep issued metadata immutable, TTL 900 seconds using authoritative DB time and existing visibility threshold. Padding/out-of-range/truncated masks rejected. No raw book/campaign IDs supplied by an untrusted callback can retarget an occurrence.
3. Revalidate live ACL, Hide and editorial eligibility at the point of acceptance. Never store actor/session identity in FLOW to defer authorization; persist validated occurrence subsets and dispositions, with no identity, in a consistent acceptance transaction. Serving authority remains independent.
4. A durable issuance witness is mandatory. Compare atomic synchronous issuance versus bounded asynchronous issuance with explicit pending/retry/loss states. No acceptance on an unregistered proof, no silent successful loss, no misleading acknowledgement.
5. Next journal experiment: append bounded validated batch payload with unique page+batch id, reject conflicting reuse, acknowledge only after commit. Projection transaction applies receipts and advances its checkpoint atomically. Duplicate/out-of-order requests, lost ACK, rollback, concurrent apply, restart and expiry race must leave exact counters. Keep wire retry diagnostics distinct from today's replayed event metric; explicitly reconcile semantics before replacing existing reports.
6. Preserve coverage health and exact expired_unobserved cohorts. Do not certify a healthy hour on drops, queue failure, missed registration or incomplete projection. Browser delivery is best effort; a server acknowledgement is a stronger but limited durability statement.
7. No billing use, no change to purchases, entitlements, history, progress or bookmarks. User-specific reading progress remains authoritative in its existing owner. Approximate unique-audience estimation, sessionization, anti-fraud and sampling require separately reviewed metric/privacy contracts and are out of scope until exact observation works.

## Order of work

- NEXT-01/02: benchmark physical layout and pure state parity (this PR).
- NEXT-03: canonical browser batches, bounded receipts and independent parity incl. malformed/replay/expiry cases. Preserve current per-card path for comparison.
- NEXT-04/05: real PostgreSQL append-only ingestion + atomic projection/checkpoint, live authority and commit-ack/restart tests. No production toggle before verification.
- NEXT-06: actual browser viewability and batch/retry, network loss and JavaScript-disabled contract.
- NEXT-07/09: reading telemetry and windowed aggregates separately, preserve existing reading state and closed-window/coverage rules.
- NEXT-08/10: HLL/sketches/fraud only for separately approved approximate metrics.
- NEXT-11/12: integrate recommendations/operator reports and test staged 100/250/500/750/1000/2000 RPS on million-book fixture. 65 cards/page gives 6,500 to 130,000 issued occurrences/s, not a capacity claim. Start at 100 RPS for longer than TTL, include browser callbacks, expiry and restart, measure acknowledged vs durable vs projected counts, latency, resource consumption and lag. No successful full-service acceptance with stopped analytics. Use current Rust/PostgreSQL first; no additional infrastructure without measured need.

## NEXT-03/04 first transactional experiment

The first storage/model head failed Integration and REC on Rustfmt only; both formatting diffs were corrected. HOME-UNIFIED #1890 at 832a79f6 passed all 9 workflows; the isolated HTTP diagnostic is not full FLOW acceptance.

The test-only flow_next_journal module now runs within the existing disposable exposure_pg fixture. It uses session-local temporary relations with a 65-slot page, an append-only request/accepted-mask receipt, a unique (page,batch) key, one database timestamp after acquiring the page lock, and per-occurrence counters. An identical request returns the originally committed receipt even if the synthetic authority changed; conflicting reuse is rejected. New acceptance is rejected after expiry. Projection computes monotone increments and marks the batch applied in the same transaction. Expiry refuses pending batches; a historical accepted-at witness tests delayed projection after TTL. No new post-expiry acceptance. The independent JS model checked all 24 processing orders times 16 rollback combinations (384 scenarios, 1,536 intermediate invariants).

The SQL test exercises two pages / 130 occurrences, missing proof, invalid mask and batch ID, lost ACK, conflict, out-of-order arrival, distinct-batch duplicate events, denied masks, explicit rollback, repeat application, and expiry. Expect (65 opportunities, 5 rendered, 2 viewed, 2 clicked) on page one and (65 opportunities, 1 rendered, 1 viewed, 0 clicked, 64 unviewed at expiry) on page two, with exact slot assertions. This is a transaction experiment, not the installed collector. Fixed 128-bit masks and 48-byte canonical request payload are intentionally simple test representations, not the final browser encoding. No live actor/Hide/editorial validation, real view threshold check, cryptographic token, concurrent separate connections, logged journal restart, resource bound or exact legacy replayed metric parity yet. A receipt records accepted masks, not authorization for new requests. Temporary tables survive transactions on the same connection only. A durable production journal requires ordinary logged tables, bounded queue/retention, actual cross-connection and process/server restart tests, per-book/campaign aggregate parity and health gates. No production table, cap, TTL, feature flag or infrastructure changes.
