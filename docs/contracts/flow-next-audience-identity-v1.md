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

Start with synthetic data only. Compare exact sorted sets, sparse/dense HLL or HLL++ with p=12 and p=14 as test candidates. A dense 6-bit packing uses 3 or 12 KiB respectively, theoretical asymptotic standard error 1.625% or 0.8125%; actual serialized/PG size and empirical tails must be measured. No production precision or promotion threshold selected. Exact sparse lists of hashes remain linkable/pseudonymous state, not anonymized by their representation.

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
| HLL-02 | Pure Rust exact vs adaptive sketch oracle: deterministic vectors, 0/1/low/high cardinality, empirical error distributions over seeds, duplicates, partition/union parity, version mismatch, malformed inputs, memory bounds |
| HLL-03 | Synthetic PG storage and grouped projection experiment in existing exposure_pg target; same exact counters, rollback/restart/replay/expiry, bytes/WAL/lag and active-key budgets |
| HLL-04 | New isolated binding/eligibility and erasure contract; actual HTTP/browser actor change, forgery, logout/revocation, late/replay, no-JS and anonymous fallback; no changes to legacy guards |
| HLL-05 | Only after HLL-01/04 review and prerequisite FLOW-NEXT durable mixed HTTP, per-key parity and retention gates: additive migration and default-off worker/rollup; independent C exact oracle |
| HLL-06 | Coverage and aggregate-only reports, author scope and small-cell protection; realistic mixed load, 1M books, actual TTL/autovacuum and retention evidence; require exact-head and post-merge CI |
| HLL-07 | Separate scope proposals for sessions, D1/D7/D30 and attribution; evaluate bounded joins, erasure and legal basis before implementing or enabling them |

No invented readiness percentage. All packages are planned, not implemented. Existing FLOW-NEXT-RETENTION-04, mixed signed HTTP, exact metric/health parity and load gates remain mandatory; HLL work does not replace them.
