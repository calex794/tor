# FLOW reading sessions: accelerated three-package delivery

B7 is a draft for F/I review. FLOW measures eligible reader pages by
default. B7 supersedes the earlier per-render opt-in and linkage proposals.
No deployment or change to recommendation, sales or entitlement signals.

## B7 — default collection on verified reader pages

A visible, authenticated, fully rendered public BASIC / FREE plaintext
reader starts V3 automatically through the existing observation endpoint.
No separate user confirmation or new configuration switch. The global
FLOW disable, Origin, CSRF, live login, publication, epoch and expiry checks
remain in force. No JS, guest, preview, speculative navigation, private,
paid or unverified S3 body means no V3 evidence. Missing evidence is unknown.
V1 and V2 retain their existing configuration. With the compact shadow
disabled the managed collector uses the configured reading key or, when
absent, a random process key scoped to its worker epoch. A restart fences
old offers and grants. No client identifier, cookie or local storage added.

POST /api/v1/flow/observations uses the current Origin, X-Tor-Observation 1,
the existing CSRF pair and Content-Type application/vnd.tor.reading+json.
Commands are limited to the following forms.

- `{"action":"start","offer":"..."}`
- `{"action":"renew","grant":"..."}`
- `{"action":"forget","grant":"..."}`

The server returns the base64url grant, inclusive issued_at and exclusive
expires_at in UTC seconds, plus server_time_ms for the sampling clock.
The signed 120-second offer proves a server render. Current access is
rechecked at issuance and renewal. The browser sends binary V3 packets
with same-origin credentials, immutable retry bytes and bounded batches.
After renewal it finishes the old slot before rotating. Visibility changes
reset continuity. A missing ACK never clears newer cumulative evidence.

Migration 202999212257 adds an ephemeral HMAC lookup per login and epoch.
Independent renders serialize on first admission and share a session
until idle or hard expiry. OR merges time by UTC slot across pages, while
progress stays keyed by immutable edition. Distinct logins and epochs are
independent. The same person with two logins can still be counted twice.
The HMAC lookup becomes ineligible at closure. It rejects earlier render
offers through the 120-second replay horizon, then a bounded worker sweep
unlinks it. Forget erases evidence for the entire live session, including
the other tabs. It does not change future collection on a fresh page.
The existing 72-hour raw detail TTL and anonymous close-day totals remain.

The FLOW-SESSION acceptance workflow uses the managed TOR binary with
shadow disabled, disposable PG18 and real Chromium. It checks two tabs on
different editions, guest and JS-disabled renders, one lost response after
commit, byte-exact retry and independent time/progress reconciliation.
The separate 30-minute test creates one million books, 256 editions,
1024 synthetic logins and 2048 simulated tabs. It measures sustained V3
HTTP writes, renewals, duplicates, latency, table growth, cluster WAL,
process high-water RSS, backlog and exact stored masks. This is measured
traffic at the specified cadence, not a maximum throughput estimate.

## Reuse and boundaries

- Existing C-owned verified chapter-start/completion episode SQL remains the
  source for the narrower 30-minute observed-episode diagnostic. It is not
  continuous attention and must not be added to client time as a second count.
- Existing FLOW signing, bounded receipt admission, epoch fencing, projection,
  and source-aware coverage semantics are reused. Existing page-local v2
  heartbeat (34 bytes, 29 slots, 900s witness) stays unchanged until acceptance.
- Cross-page linkage is limited to the active login and epoch above.
  No fingerprinting, IP-derived identity or reuse of retired tables.
- A chapter edition must be verified by the server before segment masks can
  be combined. Client telemetry is a claim, not proof of reading, access,
  advertising billing, payment, completion or a causal conversion.

## A — measurement and protocol

A1 is the pure Rust model in flow_engine/reading_session.rs. It has a canonical
19-byte unsigned payload (version + absolute 30-second UTC slot index + two
30-bit masks + 16-bit edition-scoped coverage). This is an experimental
payload, NOT a new version on the existing HTTP endpoint. Authentication and
transport framing are additional. Time slots represent completed intervals;
engaged is a subset of foreground. No interpolation over suspended timers
or hidden tabs. Partial intervals and missing data remain unknown. Aggregate
overlapping tabs via bitwise OR, not a sum of per-page counters. A new
engagement bit can enrich a prior foreground bit without adding time twice.

The sparse activity state keeps only occupied aligned 15-minute windows;
24h session bounds imply at most 97 entries, even if unaligned. Two u32
masks and u64 window index occupy 16 bytes of fields per entry, excluding
Vec capacity, allocator, metadata and DB overhead. The 16 segment bits
belong to one immutable edition and must never be merged across editions.
Tests cover wire validation, exact repeat, overlapping windows, late delivery,
bounds, no mutation on refusal and an independent boolean slot oracle.

A2: implement a deterministic JS candidate on test pages, full foreground
slots, tentative engagement based on a 60/90/120s idle comparison, 16 text
segments, and cumulative masks. Adaptive scheduling 30/60/120/240/300s,
reset on meaningful activity; no empty idle sends. Flush on visibility change
and pagehide, do not claim delivery; retry unchanged data under the allowed
admission horizon. Use real Chromium scenarios for hidden pages, simultaneous
tabs, bfcache, suspended timers, slow reading and mobile scroll. Compare
against existing 30s heartbeat with an independent oracle; never sample away
money/entitlement or accepted-event evidence.

## B — incremental server session engine

One durable admission path on the existing compact collector, not a parallel
production analytics stack. First prove an allowed session identity and
short-lived signed renewal scheme distinct from card authorization. Use
server-derived witness scope and completed-slot boundary, authenticated
expiry/epoch, bounded late delivery, and exact replay before allowing state
mutation. A1 is not an admission implementation. No client-controlled IDs
or timestamps are authoritative. Define 30min idle and 24h hard cap as test
parameters; never reopen finalized sessions without bounded correction.
Deduplicate across tabs by absolute slots; per-chapter coverage stays separate
from site time. Keep a bounded dirty queue and coalesce by session/edition
before transactional projection; record delta and receipt atomically. Use
real logged PostgreSQL, rollback/restart and late-retry tests. Raw detailed
evidence TTL candidate 72h, not a retention policy until approval. Measure
physical bytes, row locks, WAL, RSS, CPU, backlog and exact evidence coverage.

## C — use and acceptance

First read-only aggregate reports: observed episode counts, foreground
time, estimated engaged time, observed segment coverage, next-chapter
continuation, coverage/unknown. D1/D7/D30 and attribution are separate
metrics with independently authorized linkage; do not infer them from
unrelated counters. Confirmed purchase and chapter completion stay exact
in their existing owners. No promotion or ranking switch until validated.
Prove a single integrated candidate with existing CI, real browser + PG
fault tests and short acceptance, then one representative 30-minute
million-book run. Production activation and rollback are separate decisions.
No additional service or dependency is required by A1.

References:
- https://help.chartbeat.com/hc/en-us/articles/360045890913-User-Engagement-Tracking-Methodology
- https://docs.snowplow.io/docs/modeling-your-data/modeling-your-data-with-dbt/package-mechanics/incremental-processing/
- https://nightlies.apache.org/flink/flink-docs-stable/docs/dev/datastream/operators/windows/
- docs/roadmap/flow-intelligence-p10-candidate.md

## A2 candidate implementation

The isolated JS model and real Chromium loopback harness are under
`tests/load/flow_reading_session/`. Sampling uses 1s ticks, a 1.5s maximum
continuity gap, 60% visible segment geometry, one second segment dwell,
90s default idle (60/90/120 supported), cumulative edition coverage and
aligned UTC full-slot masks. Four bounded in-flight frames and immutable
ACK comparison preserve newer dirty state; transport failures are unknown.
Adaptive 30–300s scheduling and lifecycle flush do not create idle empty
frames. Production clock, scope, auth, durability, multi-page session and
cross-tab identity binding remain B gates. Seven deterministic JS scenarios
passed an isolated V8 check; Node/Chromium and Rust CI are still pending.
The existing specialist CI runs the same model tests and a real loopback
browser fixture; it is not production evidence. No new workflow or service.

## B1 — transactional storage experiment

A2 exact head 882b2b30 passed REC feedback acceptance, including all six
Rust reading-session tests, all seven Node scenarios and the actual
Chromium loopback marker FLOW_READING_SESSION_BROWSER_OK. Full integration
was still running when checked; no production collection.

B1 adds an ignored real-PG test to the existing exposure_pg acceptance.
Two ordinary logged tables in a newly created disposable tor_ci schema,
restricted tor_app DML, synchronous commits, time union per session/window
and progress union per session/edition. The fixture uses pre-authorized
artificial keys and a frozen clock, not a new identity or runtime endpoint.
The input adapter rejects malformed/future/out-of-scope claims, including
progress-only windows. Group up to 256 frames before acquiring row locks;
two ordered SQL upserts per transaction, with changed-only OR and no
separate durable row per cumulative frame. The transaction itself is the
projection boundary; the existing FLOW admission/receipt design is not
replaced. Lock-failure rollback, concurrent overlap, reconnect, out-of-order
delivery and replay are tested against independent sets of slots/segments.
For 256 sessions and 2048 claims the independently calculated expected
writes are 1280/1280 time/edition rows individually vs 512/512 batched,
2048 transactions vs 8. The measured time, WAL (cluster-wide), physical
bytes and correctness marker must come from real CI; these expected counts
are not benchmark results.

B2 remains: authenticated session and immutable chapter scope, allowed
linkage policy, database clock/expiry and bounded retention/closure,
runtime/worker integration with existing FLOW, no parallel production
collector. No installed migration, runtime identity, settings or VPS change.

## B2a — candidate authenticated admission

B1 exact-head specialist and integration workflows stopped at the same
Rustfmt diagnostic in ReadingFrame::parts; no storage benchmark executed.
B2a fixes that diagnostic and adds domain-separated HMAC-SHA256 admission
using the existing dependencies, a 900s grant capped by a 24h session,
server-derived binding/session/edition/epoch, active and previous keys,
and strict completed-slot and progress-window checks. Renewal cannot claim
full slots from before its issuance; the previous unexpired grant remains
eligible under the same live scope. The 19-byte evidence remains unchanged;
32-byte authentication is additional. The tag is not an entitlement.

The synthetic PostgreSQL fixture uses transaction_timestamp() and checks
signed admission, wrong epoch, expiry and changed-only replay before
projection. All new tests and actual timing/WAL evidence remain pending CI.
The real issuer, live authorized scope lookup, revocation/idle closure,
receipt lookup, bounded retention and existing FLOW collector integration
remain gates. No production identity, schema, switch or deployment.

## B2b — lifecycle and bounded retention experiment

Exact head d562a902: Repository rules, cargo-perf and HTTP load passed;
specialist and integration stopped at Rustfmt. Apply the exact logged
formatting fixes. No B1/B2a PostgreSQL success is claimed yet.

A second disposable schema reuses the logged mask projection and adds a
row-locked live-session gate (synthetic pre-authorized claims), epoch check,
30-minute idle closure and 24-hour hard closure. Exact replay does not extend
last_seen. Closing uses a bounded SKIP LOCKED batch and atomically increments
one UTC finalization-day rollup; this is not a reading-day report. Failed
transactions leave both raw state and aggregate unchanged. The retained
closed rows block reopening until a bounded 72-hour post-closure cleanup;
foreign-key cascades remove session masks and edition masks without deleting
the anonymous final aggregate. Test parameters, not deployed retention
policy. No real admission endpoint, durable expired-grant receipt lookup,
consent or revocation issuer, global session capacity, or runtime worker
integration yet. The fixture clock is deliberately advanced from actual
PostgreSQL time without waiting days. New tests require real CI acceptance.

B2b follow-up: select candidate session row locks in a separate statement
before calculating final totals under READ COMMITTED. This avoids a stale
mask snapshot when a writer commits just before the closing lock is acquired.
The fixture holds one writer's row lock while a second connection closes
another session, then closes the skipped row. The batch limit bounds session
count, not total edition rows; a production per-session edition cap is still
required. No production integration or retention policy is claimed.

## B3a — compile repair and signed live admission

Exact head 68344432 passed Rustfmt, repository rules, HTTP load, cargo-perf
and the real Chromium marker. Three test compile errors (E0308, E0716 twice)
blocked storage tests: return rows_affected from pruning and bind both
concurrent claim arrays before join. No real PG performance result yet.

The candidate adapter checks the signed grant, live session row and database
clock after acquiring the session lock, then updates masks and last_seen in
one transaction. It rejects retired epochs and admits no new edition past
512 stored edition masks per session (experimental limit). Existing editions
can still be enriched; a rejected new edition cannot add time. The fixture
runs with a synthetic issuer in the same disposable schema. Existing FLOW
compact.rs and PgFlowEngine already own same-origin ingestion, transaction
limits, epoch_fence before/after writes, and the supervised worker. Production
integration must reuse those owners rather than start another worker. This
adapter is not yet a runtime route or an installed migration. Live consent,
revocation binding, a global capacity limit, expired receipt replay and the
wire dispatch remain unimplemented; no changes to #1925 or VPS.

## B3b — verified baseline and compact transport candidate

Exact head 06259b89: all five workflows passed, Integration CI 25/25.
REC acceptance job 154715665824 and pg-reading-analytics job 154715904080
both independently confirmed signed admission, three real PG tests and
browser geometry. For 2048 claims/256 sessions, batch 1 vs 256:
2048 vs 8 commits; 2560 vs 1024 changed rows; 1894964 vs 17521 us
(1070376 vs 11772 us in integration); 594200 vs 207744 cluster WAL bytes
(594280 vs 207784 in integration); identical 180224 physical bytes.
These are disposable projection microbenchmarks, not HTTP throughput.

Reserve compact envelope version 3, exactly 52 bytes: one version byte,
32-byte grant tag, canonical 19-byte evidence. Existing card v1 and page
heartbeat v2 do not decode it. Rust and JS codecs share a golden vector;
Chromium loopback uses a synthetic fixed tag and checks the independent
binary layout and existing same-origin observation header name. The signed
live PG fixture now parses the exact envelope before admission and verifies
malformed and tampered requests leave the projection unchanged.
No runtime routing, production issuance, cookie, identity linkage,
worker, migration or deployment is enabled. The existing FLOW ingress
still does not accept v3; candidate versions and tag storage/lookup need
live integration and policy review. New-head acceptance is pending.

## B3c — durable issuer lookup and HTTP version isolation

The authenticated candidate persists grant metadata in the disposable
PostgreSQL issuer table. The ingestion role has SELECT only; a server
binding and epoch are checked independently under the live session lock.
The exact signed grant is reconstructed and reauthenticated after
reconnection and key rotation. Revocation of an actually accepted grant,
wrong binding, expired/retired scope and edition-cap rejection must not
change projections. The previous head failed preflight on file length and
Rustfmt; split the acceptance module and apply the exact formatting fixes
without relaxing repository rules.

The existing HTTP ingress now explicitly isolates v3 before the v1/v2
admission paths. Malformed v3 gets 400; valid v3 gets 415 until a real
authorized issuer and installed session storage exist. The existing real
HTTP/PG acceptance sends a v3 frame carrying a real card tag, rejects it,
checks origin and truncation, then proves normal card ingestion still works.
This is a fail-closed dispatch boundary, not enabled reading collection.
No additional service, runtime flag, schema migration or deployment.
The trusted live issuer, bounded durable retention and runtime write path
remain gates. Exact-head tests pending.

## B4 — installed PostgreSQL projection and authenticated HTTP admission

At 83657780, pg-reading-analytics job 154783792518 confirmed signed grant
lookup, replay, revocation, session lifecycle and HTTP isolation. Integration
Clippy failed on the test-only issuer tuple. Give it a name without suppressing
the lint. The earlier batch ratios concern synthetic projection only.

Migration 202999212255 is additive. PgFlowEngine now locks authorized session
rows in order, rereads grant records, samples PostgreSQL time after locking,
and uses the existing epoch fences on both sides of the transaction. Group
1–256 signed frames with one verified binding. New time bits are unioned per
session and UTC window, segments per immutable edition. Only changes advance
last_seen. Up to 512 editions, 1024 grant slots per session and 64 distinct
canonical frames per grant. Exact retries need the original authenticated
scope, an active session and the same epoch. They can survive grant expiry
until revocation or closure. New frames after grant expiry cannot write.
No login digest, account id or bearer tag is stored. The existing active
login digest is ephemeral HMAC input. The compact key rotation is reused
with domain separation. The application cannot mint grants via table DML.

POST /api/v1/flow/observations still requires the existing same-origin header
and media type. Each V3 request submits one frame. 204 follows commit only,
400 malformed, 403 missing or invalid authority, 410 expired, 425 early,
429 capacity, 503 unavailable. V1/V2 remain independent. No automatic
cross-request batching or production throughput claim. The existing compact
worker closes due sessions in batches of 32 using SKIP LOCKED, records UTC
finalization-day totals once, then cascades detail erasure after 72h. These
are candidate limits for validation, not a production retention approval.

Tests: exposure_pg::reading_installed and exposure_http_pg::reading on the
existing disposable PG18 acceptance path. Exercise late-write rollback,
rotation, exact receipts, denied scope, expiry, revocation, closure,
erasure and the real HTTP route. Before reader activation: define reviewed
consent and erasure, globally bounded trusted issuance/renewal after an
authorized immutable rendering, then integrate the browser, reports and
end-to-end load acceptance. No VPS, main or production database changes.

## C1a — bounded administrative session report

Exact B4 head 66b5fcdf: 6/6 workflows and 25/25 Integration CI passed,
including installed PG admission/retention. The new report uses only the
daily anonymous aggregate table, under a read-only repeatable-read
transaction and the existing admin HTTP authorization/deadline. Periods
1/7/30/90 UTC days include the incomplete current day; dates are closure
dates, not reading dates. No missing day is synthesized as zero, no raw
session scan, no user-level or book attribution. The existing exposure
route gains a separate view, not a new endpoint or runtime flag. Mixed
exposure filters are rejected rather than silently ignored. PostgreSQL
tests reconcile totals before/after closure and TTL. HTTP tests verify
fresh admin role, no-store, noindex, and strict filters. New-head CI pending.
The trusted consent-aware issuer, actual browser hookup, batching/load
acceptance, and production activation remain separate gates.

## B5 — HTTP batch transport

A V3 HTTP body may now contain 1–11 consecutive 52-byte canonical signed
envelopes (52–572 bytes) under the unchanged compact request limit.
Existing single-frame clients remain compatible. All envelopes must
decode before admission and all share the current login binding and
epoch. One transaction acknowledges the entire batch after commit;
malformed or unauthorized members reject the whole batch. No per-frame
HTTP acknowledgements, unbounded payloads, or changes to V1/V2.
The real HTTP/PG acceptance now verifies two valid members and replay,
plus atomic rejection of malformed and unauthorized second members.
Browser coalescing and measured throughput still require acceptance.

## B6 — original single-render grant boundary (superseded by B7)

The verified authenticated plaintext reader may include a signed
`tor-reading-offer` head marker. A successful GET alone creates no FLOW
reading session. The marker contains a random positive session number,
the server-selected version, render time and a domain-separated MAC bound
to the existing login and epoch. Offers expire after 120 seconds. No new
cookie, account identifier, IP, service, worker or configuration switch.
The grant covers a single render. Independent tabs and different pages
can still overlap, so totals cannot be interpreted as unique reader time.

Start and renew return an opaque base64url grant with inclusive issued_at
and exclusive expires_at in UTC seconds. Use the decoded 32 bytes for
binary V3 evidence. Issue only for an active login and current, published
BASIC / FREE unrestricted plaintext. Recheck under row locks even for
retries. No guest, shell, excerpt or paid scope. Refresh during the last
120 seconds without extending last_seen or the 24-hour hard limit. Earlier
calls recover the existing grant. A previously authorized short-lived
grant still covers observations of its original render until expiration,
revocation, login loss or closure. Replacement blocks further issuance.

Migration 202999212256 retains the restrictions on direct DML. New
sessions occupy one of 262144 unique slots, including retained closed
rows. Probe at most 32 positions and return 429 on local saturation.
Forget authenticates a retained grant under the original active login
and a retained signing key, even past expiry or epoch retirement. It
removes grants, receipts, time and progress before returning 204. A
closed parent prevents offer replay until the existing TTL sweep.
Already anonymous daily totals survive. No cross-page consent, persistent
preference, account-wide erasure or browser measurement UI is implied.

The PG18 exposure_http_pg issuer test uses the real reader, two concurrent
starts and binary ACK. It moves only fixture timestamps and the matching
signature for renewal, then verifies duplicate renewal, republication
denial and erasure. Production policy, browser integration and representative
load acceptance remain separate gates.

## B7 soak follow-up — bounded reader lookup

Exact head 538720ae: real browser job 155135215680 passed automatic
start, two editions / two tabs / one parent, overlapping slot union and
lost ACK replay. The 1M-book job 155135215210 seeded 1,000,000 books in
75,775 ms, then hit two issuer 503 responses around the 950 ms deadline
and a successful reader response without an offer marker. It aborted
before the measured 30-minute traffic phase; no throughput claim.

The load database logged frequent WAL checkpoints during bulk seeding,
including one still in progress at reader startup. Finish the setup
checkpoint before measuring traffic; do not warm reader endpoints or
disable checkpoints during load. Add an independent book PK constraint
to exact chapter reader, open-counter and public comment queries, keeping
all existing authorization, visibility, publication and lock predicates.
These are planner safeguards, not measured speedups. Keep 1M books,
1024 logins, 2048 tabs, 12 concurrent requests, 60 x 30s rounds, exact
oracle and all existing timeouts. On missing marker, record only numeric
pressure, fixed stage labels and booleans for exact pin/full reader/script;
never log HTML, tokens, identities or SQL parameters. New CI required.

## B8 — shared-pool and identity-only admission

Exact head 99237706: 6/8 workflows, Integration CI 23/25; browser and
reading PostgreSQL passed. The million-book setup and explicit checkpoint
completed, but issuer 503 recurred. The failed reader responses had
pinned=false, fullReader=false, readingScript=false. The public reader
has a deliberate degraded 200 path when identity verification is
unavailable. The evidence narrows the failure to the shared reader path;
it does not yet distinguish pool starvation from SQL execution.

The shared runtime pool remains three connections. The identity-only
account port now checks the live token, account state and expiry directly
instead of computing three administrative roles. Role-based authority
continues to use its original query. The 300/200/25ms deadlines remain
unchanged. Tests compare fresh results across role changes, suspension,
expiry and revocation and check pool exhaustion on both ports.
The FLOW transaction setup installs the same 500/50ms SQL limits in
the initial round trip. Load fixtures now seed and analyze the 1024
logins before the server starts, as part of catalogue setup. Failure
diagnostics use only fixed SQL-stage labels and aggregate connection
state under the isolated CI superuser. No role, timeout, pool-size,
reader fallback or acceptance-threshold relaxation. New CI required.

## B9 — measure the contention, stop speculative tuning

Exact head 48f61c0e: browser passed; full integration and REC acceptance
were blocked by two Rustfmt diagnostics in slices_pg.rs. HTTP mixed load
reported 6749 requests, one failed journey and 18.08ms p95. The large
catalogue acceptance again stopped during initial page opens. The
database showed up to three active client connections and five active
parallel workers. The prior identity-only optimization did not remove
the missing-marker failure; no proven bottleneck attribution yet.

Apply the two exact formatter fixes. The dedicated load job now enables
pg_stat_statements and expands track_activity_query_size in its own
disposable PostgreSQL container before schema install. Reset statements
after fixture creation. Collect top-level query identifiers, execution
times, calls, block reads/hits, temporary I/O and schema-verified relation
names even on early assertion failure; include query identifiers and
backend types in existing failure snapshots. No query text or parameter
values in the profile. No change to production database settings, pool,
deadlines, workload or acceptance criteria. The profiler may add small
measurement overhead; separate from final performance certification.

## B10 — profile-backed candidate-first lookups

B9 load job 155215659899: query 1252974029752876426
(rec_public_chapter_links) took 9,652.38ms over 15 calls, 643.49ms mean,
464,734 shared blocks read. At failure all three client connections
were executing this query. The editorial candidate hint took 4,637.28ms
over 7 calls (662.47ms mean). The actual chapter query averaged 0.46ms;
exact open capture averaged 0.72ms. Moderation scan took 1,319.71ms once.
These are aggregate SQL execution times, not request-wall-clock sums.

Resolve the exact chapter PK and publication before a parameterized
rec_public_books probe; keep the original public view, release and
visibility semantics, a read-only snapshot and a bounded server/client
deadline. The editorial negative hint materializes only currently
eligible campaign IDs before probing the existing Book visibility view.
The positive hint still cannot authorize a campaign; final ACL and
selection remain unchanged. No migration or enlarged pool. Add old-view
parity for published/unpublished and held chapter/Book states.

Foundation job 155215905071 also exposed an incorrect new test
expectation: account suspension revokes the old session, even after
reactivation. Use a new login and separate expired/revoked sessions;
do not change the production revocation semantics. Existing AUTH07
100k-session benchmark passed without failures. Keep the 1M-book
profile, full traffic and all acceptance thresholds for the next run.

## B11 — consolidate accepted FLOW-STANDARD before further tuning

The exact B10 load job 155237420243 opened all 2,048 tabs for 1,024
readers and reached 5,892 successful writes before HTTP 503; no completed
30-minute acceptance. The hot SQL profile now shows 29.61ms mean shelf
selection, 1,107.59ms mean moderation overdue scan and 592.74ms mean
legacy catalogue signal summary. V3 grant resolution and mask writes
averaged 0.32ms and 0.23ms respectively. Preflight job 155237420113 had
one formatting hunk, applied verbatim.

Cross-PR audit: main evidence register
docs/contracts/home-unified-evidence.md; A4 #1798/#1799; M2 #1855/#1856;
split pool #1858 rejected; D2 #1863; keyed FLOW #1864/#1868; compact
HOME #1890; standalone FLOW #1925; diagnostic HOME #1953 still failed
its combined HTTP gate. Do not retry global force_custom_plan, the same
2+1 pool split, whole catalogue SQL or diagnostic branch merges as fixes.
The accepted editorial hint e69f5b36 from #1925 already uses keyed
eligibility; keep that exact main file instead of the duplicate B10
variant. The B10 exact chapter-seed fix remains necessary.

Reconcile the actual main b600ba0d, common ancestor fb28e8dc, previous
head e91c21da: 64 main changes, 61 feature changes, 14 overlapping files.
Retain the adopted source selection, coverage-first signal summaries,
health, notification/backoff and registration probes. V3 dispatch
precedes the standalone legacy-JSON rejection; reading-only mode
does not register or admit card frames. Retain the single supervised
compact worker, integrate bounded session maintenance, and preserve
the independent admin session report with strict dataset/filter
separation. Do not change production flags. Dedicated acceptance
explicitly selects compact mode, generates a disposable signing key,
and verifies legacy rows do not change. Same million-book fixture,
1,024 readers, 2,048 tabs, 60 x 30-second rounds and exact V3 oracle.
No load threshold, deadline or pool expansion. New merged-head CI
and profiling required; no production readiness claim. Background
moderation and any remaining full-catalogue query are next measured
targets, not assumed fixed.
