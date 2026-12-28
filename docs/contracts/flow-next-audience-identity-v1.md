# FLOW-NEXT — audience identity and approximate reach (v1 candidate)

Decision record, 2026-12-15 · F-12 / S046 · F + I, with A (identity), C (reading), H (reporting).
The product owner approved reconsidering the blanket exclusion of audience identity in the discussion of HyperLogLog. This authorizes design and synthetic verification, not a legal finding or a production collection switch. This contract is the candidate extension to the existing FLOW-NEXT sequence, not a competing roadmap. No code, DDL, flag, deployment or collection change follows from merging this document alone.

## 1. Scope and historical compatibility

The [2026-11-11 decision](https://app.notion.com/p/41132a84beec81c08561f999c74144fb) removed separate REC/FLOW consent UI and required redesign, not an unconditional mathematical prohibition on using identifiers. The accepted [v2 retirement](flow-rec-runtime-retirement-v2.md) and [DB fences](flow-collection-retirement-db-v1.md) remain active for all retired producers, stores, APIs, generations and consumers. Do not remove SQL fences, reuse retired data, enable legacy flags, restore old consent tickets or silently backfill history. Existing exact anonymous card observation, canonical C events, P1 preferences, permissions, purchases and reader state stay intact.

Target: measure distinct accounts and eligible guest browser instances, reach, frequency, sessions, retention and eligible attribution to reading. Per-user behavioral recommendation profiling, fingerprinting, cross-site identity, financial/billing authority, and advertising targeting are not approved by this decision. Per-purpose design and authorization are required even if the same identifier could technically support them.

## 2. Identity contract

| Population | Candidate server authority | Meaning |
| --- | --- | --- |
| Account | Live validated session -> canonical UserId -> purpose-domain keyed pseudonym | One account across its devices; not necessarily one human |
| Guest | First-party random browser ID, only if a separate review permits its use | One browser/storage instance; not a human or account |
| Unknown | No approved or valid identifier | Preserve existing exact anonymous counters; distinct estimate unavailable for this cohort |

Prefer a versioned keyed pseudonym (candidate HMAC-SHA256 truncated to 128 bits), never raw predictable hashes of UserId. Use existing reviewed cryptographic primitives and server-side secret lifecycle. Compare to the alternative of directly using the existing canonical UserId in a restricted store, with measured cost and deletion implications. Never trust a client-supplied account ID, store an auth token, IP, email, full URL, search query, text or device fingerprint. No identity in bearer proof, page manifest, browser frame, public HTML, logs or author report.

Use one private, versioned audience binding per page/receipt authority, not a duplicate identity per card. Resolve with the authoritative server actor on issuance/admission; define an immutable identity snapshot for attributed events. A guest-to-account or account-to-account switch, logout, session revocation, expired proof, replay or mismatched callback must not reassign the previous binding to the new actor. Reject or withhold the identified contribution according to the new admission contract; the existing live ACL/Hide/editorial checks and exact anonymous path retain their own semantics. Same committed receipt replays the same disposition; no cross-actor disclosure or credit. Server UTC time, scope and version, not client time/identity, control buckets.

Account and guest namespaces are separate; report them separately. Do not infer identity equivalence across browsers, merge guests into accounts retrospectively or label their sum unique people. Stable identity and hash/key version across the requested union window are mandatory; never sum incompatible cardinalities or silently merge after key rotation. Specify migration/overlap and Unknown behavior before choosing a production key lifetime.

## 3. Metric contract

| Metric | Definition | Computation |
| --- | --- | --- |
| Account readers | Distinct registered accounts with qualifying canonical C reading facts in window | Existing exact oracle; compare HLL against it without changing business writes |
| Account/guest visits | Distinct eligible identity instances with a qualifying accepted public page observation | Separate exact or approximate counts by namespace; no extrapolation to unobserved traffic |
| Book/campaign reach | Distinct eligible identity instances with accepted viewability for that book/campaign revision/surface | Separate HLL union by stable compatible keys; distinguish opportunities, rendered, viewed and clicked |
| Frequency | Exact qualifying views divided by estimated distinct audience for the identical covered cohort | Approximate mean only; do not infer per-person distribution |
| Sessions, D1/D7/D30, exposure-to-reading attribution | Separately defined eligible joins, event-time windows, cohort/late-event rules and bounded state | Not recoverable from HLL alone; later packages, no automatic personalization |

Counts remain exact for existing FLOW opportunities, views, clicks and C canonical facts. Preserve 60% continuous 1s foreground viewability, 900s proof TTL, health/coverage, exact accepted mask and receipt semantics. Do not equate signed callback with human attention, approximate reach with billable impressions, or missing/partial coverage with zero. Use labels indicating account/browser namespace, exact/estimated method, algorithm version, UTC window, precision/error and coverage. Suppress sensitive small cells under separately reviewed thresholds; never export private identity or sketches to authors.

## 4. HLL and storage experiment

### 2026-12-16 owner priority: resource-first approximate reach

Owner clarified that exact unique reach, including small books, is not required; minimize memory/storage and write amplification with acceptable statistical error. This does not relax exact FLOW/C/finance counters, admission, privacy, coverage, or the independent rollout gate. Supersedes the original p12/p14-first experiment plan; no production precision is approved yet.

Use the same HLL register semantics in sparse and dense representations, not a mandatory Exact Set. Exact sets belong in independent synthetic test oracles only. Candidate baseline: p8 (256 registers), with Ertl estimation, p7/p9/p10 as comparison arms. Prefer one compatible precision/hash domain for rollups; do not make site/author precision higher by upsampling book sketches. Any separate higher-precision cohort needs its own measured benefit and compatible direct contributions, not summation of counts. Namespace and metric separation remain mandatory.

| Precision | Dense 6-bit payload | Asymptotic relative standard error | Max observed RMSE | Max observed p95 absolute relative error, n >= 25 |
| --- | ---: | ---: | ---: | ---: |
| p7 | 96 B | 9.19% | 9.52% | 19.23% |
| p8 | 192 B | 6.50% | 6.63% | 14.03% |
| p9 | 384 B | 4.60% | 4.94% | 8.89% |
| p10 | 768 B | 3.25% | 3.17% | 5.86% |

Synthetic exploratory evidence (2026-12-16): NumPy default_rng seeds 20261216..20261343, 128 nested uniform 64-bit hash streams, n = 1, 5, 10, 25, 50, 100, 250, 500, 1000, 2500, 10000, 100000; low p hash bits select register, leading-zero count plus one on remaining bits, register maxima; Ertl histogram estimator (sigma/tau, alpha = 1/(2 ln 2)). RMSE is the maximum across tested cardinalities of sqrt(mean(relative error squared)); p95 is the maximum across n >= 25 of the empirical 95th percentile of absolute relative error. Low counts have discrete collision errors: at n=5 p8 empirical p95 was 19.37%, about one reader, not a failure of a fixed percentage SLA. This is exploratory model evidence, not Rust/PG acceptance, a guarantee on error tails, or measured resource usage. Independent Rust oracle must reproduce and extend it (including n=0, 1M, deterministic rank edge cases, duplicate/skewed inputs, confidence and absolute errors at low n).

Candidate sparse encoding: sorted unique (register index, rank) entries, 2 bytes each for p7..p10; dense payload packed 6 bits/register. Empty/unobserved scopes allocate no persisted row. Switch representation by actual encoded byte cost (p8 dense at 96 occupied registers or earlier when headers justify it). Canonical encoding, bounded decode, strict rank/index and duplicate validation, version/precision/hash-domain checks; register-max merges must preserve identical register arrays across sparse/dense and partition/replay. Do not retain complete identity hashes in sketches. Compare packed persisted payload with simpler byte-per-register working buffers; CPU, allocator and peak RSS may favor the latter. No extra compression tiers or external service without measured net savings.

For p8, observed median modeled payload (excluding headers, allocation and database overhead): n=1: 2 B; 5: 10 B; 25: 48 B; 50: 92 B; 100: 168 B; >=250: 192 B for tested cardinalities. One million dense aggregates use ~183.1 MiB of register payload (p12 ~2.86 GiB; p14 ~11.44 GiB). This is one aggregate per scope, not a forecast of table size or total retention: count active scope-days, metrics and namespaces separately. Sparse lists of full identity hashes are not required and pseudonymity/anonymization still requires review.

Prioritize bounded working set, serialized bytes, total table/index size, WAL bytes, CPU, throughput, projection lag and request tail latency over reducing unique-reach error below the useful range. Provisional experiment target: p8 RMSE <= 10% across tested nonzero sizes, report p95/p99 and absolute count errors rather than claim a 10% hard maximum; compare resource use with p7/p9/p10 and the existing exact-counter-only baseline. Quantify a bounded worker budget (start with an 8 MiB candidate for active sketch working state including map overhead; measure actual RSS separately). On budget pressure flush/coalesce in durable transactions, never drop acknowledged work. Freeze real acceptance thresholds only after measured baseline and review.

Allocate only for observed scope/day/metric. Do not preallocate for every book/chapter/hour. Start with site/day, then observed book/day, and campaign only if justified; do not multiply all dimensions eagerly. Preserve exact hourly FLOW reporting (currently 181 days); choose separate identified-state and sketch retention after review. Use bounded background aggregation in Rust/PostgreSQL first. Compare grouped merges and coalescing versus per-event updates. No new Redis/ClickHouse or dependency before evidence and normal dependency review. Merge compatible sketches by register maxima, version/hash/precision checks; union by actual set overlap, not addition of estimates. Bounded decode and allocation; incompatible or corrupt sketch returns explicit error/Unknown.

HLL merge is idempotent, but the paired exact counters are not. Existing durable journal, acceptance/ACK, projection checkpoint and transaction must conserve both paths. No acknowledged identified work silently lost after restart. Separate coverage of identified cohorts from anonymous coverage. Limit active keys, queue bytes and disk, preserve pending work and report explicit degradation. Measure actual heap/index/TOAST, WAL, RSS, locks, lag, vacuum reuse, retention and HTTP p95/p99 against unchanged FLOW baseline. Use 100k/1M catalog with skew, empty and low-cardinality cohorts, repeated readers, concurrent worker/replay, and real TTL soak; no extrapolated production claim.

## 5. Privacy, security, and activation gate

Confirm operator, applicable jurisdictions, purpose, legal basis, notice/rights, guest device storage rules, localization/transfer, retention, access and deletion before real collection. For Russian law, 152-FZ arts. 5 and 6 require purpose limitation and lawful basis; legitimate interests and research/statistics (with mandatory anonymization for that basis) are conditional, not a blanket permission. References: [art. 5](https://www.consultant.ru/document/cons_doc_LAW_61801/96fbc469f91f57235cc842a85e0516a99f23dc85/) and [art. 6](https://www.consultant.ru/document/cons_doc_LAW_61801/315f051396c88f1e4f827ba3f2ae313d999a1873/). Assess other applicable laws separately. If a necessary consent cannot be obtained under the product UI constraint, leave that collection off; ordinary reading continues.

Propose maximum 30 days of linkable event data and independently justified minimal D30 state (legacy precedent, not new production permission); shorter when sufficient. Document exact TTL and erasure for receipts, queues, derived state, logs/backups, and key versions. HLL cannot remove an individual contribution. While linkable sources exist, rebuild affected buckets from lawful remaining inputs or invalidate/delete affected buckets; after source expiry retain only outputs whose continued retention/actual anonymization is justified, otherwise expire/invalidate. Do not describe a sketch or keyed hash as automatically anonymous. Test account deletion, withdrawal where applicable, key rotation, concurrent cleanup and recovery. No author access to individual events, admin role scope and no raw identity logging. No production data in CI or GitHub.

New path default-off with separate kill switch and fail-closed eligibility; keep anonymous collection and all serving/reading/finance behavior independent. Review and test exact current main; then separate operator approval of release SHA and policy. Do not reopen legacy endpoints or remove retirement barriers to achieve acceptance.

## 6. Work inside the existing FLOW-NEXT sequence

| Package | Deliverable / gate |
| --- | --- |
| HLL-01 | F/A/C/I inventory of existing canonical identity, retired gates, exact sources and purpose/legal matrix; separate metrics for accounts/guests; synthetic fixtures allowed before legal review |
| HLL-02 | Pure Rust sparse/dense p7..p10 HLL + Ertl vs independent exact oracle: deterministic vectors, 0/1/low/high cardinality, empirical RMSE/tails and absolute low-count errors, duplicates, partition/union parity, version mismatch, malformed inputs, measured memory/CPU bounds |
| HLL-03 | Synthetic PG storage and grouped projection experiment in existing exposure_pg target; same exact counters, rollback/restart/replay/expiry, bytes/WAL/lag and active-key budgets |
| HLL-04 | New isolated binding/eligibility and erasure contract; actual HTTP/browser actor change, forgery, logout/revocation, late/replay, no-JS and anonymous fallback; no changes to legacy guards |
| HLL-05 | Only after HLL-01/04 review and prerequisite FLOW-NEXT durable mixed HTTP, per-key parity and retention gates: additive migration and default-off worker/rollup; independent C exact oracle |
| HLL-06 | Coverage and aggregate-only reports, author scope and small-cell protection; realistic mixed load, 1M books, actual TTL/autovacuum and retention evidence; require exact-head and post-merge CI |
| HLL-07 | Separate scope proposals for sessions, D1/D7/D30 and attribution; evaluate bounded joins, erasure and legal basis before implementing or enabling them |

No invented readiness percentage. HLL-02 has exploratory synthetic model evidence only; all runtime packages remain planned, not implemented. Existing FLOW-NEXT-RETENTION-04, mixed signed HTTP, exact metric/health parity and load gates remain mandatory; HLL work does not replace them.

### HLL-04A candidate: shared core

The F-owned experimental kernel moves to tor_contracts with its independent register oracle. Both F and C use the low-bit index, high-bit rank, Ertl and TH v1 encoding; the named p10 adapter remains solely for comparisons. C adds an explicit p8 shadow report using the existing read-only evidence snapshot. Existing p10 wire v2 is rejected, not converted; no persisted v2 audience exists in this candidate. This is not HLL-04 identity/erasure acceptance and does not authorize collection or deployment.

### HLL-04B candidate: account binding and admitted-mask adapter

The new F-owned `flow_engine::audience` candidate uses a separate versioned HMAC key, a page-specific private binding, and a stable account card-view hash domain. Only the server-validated actor at receipt admission can match the page. Unknown, switched, revoked or cross-page actors do not contribute. The projection uses the same accepted masks and ordinal as exact FLOW; a first view without eligible identity cannot be retroactively attributed by a replay. Site scope here means union of card views, not site visits; book scope combines occurrences, and campaign/guest scopes remain out of scope. The candidate produces bounded p8 deltas and covered-view counts, without changing the existing worker. Unit tests and an adapter witness using actual accepted PG receipts with synthetic account dispositions are included. No persistent identity, installed migration, runtime caller, erasure or production approval is claimed. A durable per-receipt disposition, transactional sketch writes, deletion/rotation/coverage gates and real HTTP account-switch tests remain required.

### HLL-04C candidate: transactional engine witness

The exact engine worker now shares a transaction-scoped projection method with its original transaction-owning wrapper. The disposable PostgreSQL acceptance fixture creates a logged reach relation in an isolated owner-created schema and grants the application role only fixture DML. It uses synthetic account dispositions and real immutable pending receipts, writes p8 deltas and exact covered views in the same transaction as the existing engine projection, then verifies masks, capacity-failure rollback and no additional reach on repeated receipts across the eight-receipt boundary. The fixture reads accepted rows twice and uses per-scope SQL; it is not the final grouped production path. No new installed schema, live actor collection, runtime configuration, or deployment is introduced. CI must demonstrate the marker `FLOW_HLL_ENGINE_ATOMIC_OK` on the exact new head. HLL-04 HTTP identity/erasure and HLL-05 production gating remain open.

### HLL-04C synchronization with grouped FLOW-SCALE

The synchronized engine keeps the accepted grouped worker path (up to eight pages and 64 receipts) and its ordered shard locks. The transaction-scoped single-page witness delegates to that same grouped implementation with limit one. Existing contention and multi-page acceptance tests are retained, and the isolated HLL fixture continues to verify rollback and replay. No production identity or reach writes are enabled.

### HLL-05A candidate: bounded grouped storage repository

The candidate F-owned repository coalesces up to eight page projections by UTC day, observed scope and hash domain. Ordered coverage upserts fence concurrent scope creation. Compact sketches are separately stored; only new or changed register bytes are written. The real exact-worker fixture uses this method in its transaction and checks eight-page coalescing, repeated identity with zero sketch rewrites, epoch/day separation and rollback. The fixed candidate schema is installed exclusively by the disposable fixture owner, not a production migration. HTTP identity, retention/erasure authorization and activation remain separate gates. This is a storage implementation candidate, not installed or enabled collection.
