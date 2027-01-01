# SEO-SCALE-01 — F-08 / F-13 / G-10 / S060

See [SEO-UNIFIED-01](seo-unified-01.md) for dashboard, acceptance and rollback.
Draft implementation, not release acceptance. No VPS deployment or provider
notification is authorized by opening this PR.

## IndexNow

Use the fixed HTTPS IndexNow endpoint, exact canonical book/chapter/topic
identities, trusted origin and root key file. The key must be generated and
published by the operator outside Git. Only new, changed or previously public
withdrawn URLs are candidates, never a blanket historical submission.

The F-owned durable projection stores one row per known public canonical URL:
content fingerprint, optional authoritative change time, revision, pending
state, attempts and a fenced lease. Baseline seeding is silent. Same-content
observations are idempotent. Withdrawals require prior public history and a
live negative access check; receipt expiry alone is not a withdrawal.
A new edit invalidates an in-flight acknowledgement. Lease expiry permits
retry after restart; remote delivery is at-least-once, not exactly-once.
The current draft includes a PostgreSQL live gate, transport and a bounded
dispatch cycle. It uses a global fenced sender lease and persistent provider
cooldown, so a 429 cannot be bypassed by claiming another due URL. Each cycle
claims at most 32 paths, checks runtime scope and live eligibility again,
sends at most one request, and settles only the exact claimed revision.
HTTP-date and delta-second Retry-After are supported, with bounded per-URL
retry and a separate durable provider-wide deadline. INDEXNOW-RESILIENCE-01
adds a saturating global HTTP 429 streak (60, 120, 240 seconds, up to 24h;
only HTTP 200 resets it); idle cycles, different URL batches and restarts do
not reset it. The provider hint is a floor, not a 24h ceiling. An
unrepresentably long numeric hint fails closed with an indefinite deadline
and an operator warning. Manual hour pause works during a lease without
cancelling the reserved batch or shortening a later deadline. 202 remains pending. The cycle and PG mock-provider fixture are not
yet runtime registration or production activation. The chapter projection
now derives the semantic fingerprint and lastmod in one SQL statement from
the active live verified edition (body SHA and reader-visible metadata).
The rollout PG fixture exercises silent baseline, generation fencing,
title change, expired evidence and authoritative withdrawal. The existing
ChapterPublished cursor now supplies exact hints to the same transactional
projection as a durable 256-ID keyset repair pass; its cursor is committed
with the queue. Known physically removed IDs are covered by the history
index. Historical first observations are silent unless authoritative
lastmod is after the persisted start; changes/restoration of previously
observed pages are eligible. Missing proof alone never withdraws a page.
One managed metadata repair task now rotates enabled chapter/book/topic
lanes at a five-second pause with pool/reader priority and a four-second
deadline, using the existing shared PostgreSQL pool and Backgrounds shutdown
owner. It replaces the periodic repair block in the chapter source-proof
worker; the existing ChapterPublished hints retain their event budget.
Explicit TOR_INDEXNOW_ENABLED=1 and trusted public book scope are required.
Book-only mode needs no S3 or render generation. Chapter scope requires
successful existing chapter-source bootstrap and the reviewed active
generation. A missing dependency or readiness check is not an empty queue.
There is no network egress in this producer path. Initial baseline is not
proof that a never-observed, already-removed historical URL was public.
The AVAIL operator registry now reports local IndexNow readiness and cycles,
with bounded PostgreSQL queue counts, overdue age, sender cooldown and the
last closed provider outcome/code. Counts include inactive families and are
not index counts. The exact root key proof and separately opted-in sender are wired. The
reviewed route/edge registry admits only GET/HEAD for a 32-lowercase-hex
root filename followed by .txt; the handler serves only the exact configured
key on real PG public book scope. No generic filesystem lookup. The key
is supplied outside Git. Every nonempty submission first checks exact
HTTPS ownership through actual ingress, with a 4-second deadline, no
redirects and at most 128 body bytes. Failure is key_unavailable with
no provider HTTP status, no POST and a durable retry pause.
The existing managed task runs a sender subcycle at most every 30 seconds,
under reader/pool priority and separate AVAIL evidence; external delivery
requires TOR_INDEXNOW_SEND_ENABLED=1 as well as projection and valid key.
End-to-end acceptance and operational activation are still pending.

Before runtime activation:
- Attach producers to committed ChapterPublished and all actual public metadata,
  tariff, policy, moderation, deletion and taxonomy transitions. Use the existing
  outbox/managed worker infrastructure. Reconcile missed changes without sending
  never-public paths. Do not equate physical storage or renderer refresh with edits.
- Recheck current public/withdrawn claim and global SEO mode before egress.
  Require the verified active generation for chapter inclusion; no privilege
  expansion. Batch <=500, one fixed endpoint, no redirects. Defer 429 and 5xx;
  retain rejected requests with bounded retry/diagnostics, including HTTP 202
  key verification pending. Prove the existing global cooldown and HTTP-date
  Retry-After/backoff in the integrated worker tests.
- Verify the implemented root proof through the reviewed edge and route registry.
  Default off, independently of sitemap preparation. Projection can expose the
  proof before enabling the separate sender. Configure a random nonzero
  32-character lowercase hexadecimal TOR_INDEXNOW_KEY in the existing
  operator-owned protected runtime environment (not Git). First set
  TOR_INDEXNOW_ENABLED=1 on approved public book scope, deploy the reviewed
  edge map and check exact HTTPS proof/negative routes. Only after capacity
  acceptance and explicit operational approval set TOR_INDEXNOW_SEND_ENABLED=1.
  Disable sending independently without clearing the durable queue. Never log
  key, production URL list or provider response body.
- Add actual local HTTP mock/process restart, noindex/paid/hidden/title-edit,
  taxonomy, concurrent claims and persistent queue tests. No real provider
  notification from CI.

## lastmod

The queue accepts a nullable authoritative content-change timestamp, never
the SSR receipt timestamp. It is not yet a complete public lastmod projection.
Chapter XML candidate: the additive migration records actual publication
pointer/content changes, reader title/access/release changes and the book
title/completion header in the owning transaction. The verified shard reads
these timestamps in its existing metadata query. Old rows with no reliable
publication timestamp omit lastmod; a future or unrepresentable timestamp is
omitted. Same-body pointer changes preserve the timestamp (unknown hashes
omit it); no-op title writes, receipt refresh, placement change and renderer
generation changes do not advance it. The release time participates only in
the already-live gate. The fixture checks known, unknown and stable dates.
Book XML now reads a separate metadata/TOC/cover clock and time-driven
published releases through the same live book gate. Book history is repaired
in 64-ID pages by the single managed metadata runtime, alternating with
eligible chapter and topic repair; no HTTP crawler or writer of chapter bodies. Genre/tag/fandom notification projection now uses the existing bounded
sitemap discovery and the live first-page topic predicate. It hashes the
first twenty visible cards, not chapter bodies or counters of visits. A
persistent textual cursor visits at most 32 topics per cycle, rotating kinds;
previously observed topics remain candidates even if they fall out of the
top-1000 map. Only a genuine negative live gate withdraws them. The existing
runtime rotates chapter/book/topic repair within one budget, and requires
the separate taxonomy opt-in for topics. Book-only startup is independent
of chapter preparation. Topic XML combines live first-page metadata, cover, TOC and effective release
clocks with the latest public facet departure. The departure trigger covers
membership removal, deletion and loss of visibility even after the removed
card has disappeared from the join. It records only the facet and time.
Unknown dates are omitted. An edit outside the current first page can change
facet membership and its departure clock. Both projection and XML use the
same clock inputs. The transport fixture uses loopback HTTP under cfg(test)
and keeps both production endpoints on HTTPS. Validate new clock writes,
concurrency, coverage and shard-query cost before operational activation. The notification
projection must reuse authoritative dates, not the receipt clock. Prove the
migration and HTTP fixture on CI before claiming acceptance.

## Capacity

The 10k numeric sitemap ranges are not a crawler-budget bypass. Existing
receipts refresh after 3 days and expire after 7. The required sustained
verification rate is N/(3*86400) per second; at 200k, 1m and 5m it is
0.772, 3.858 and 19.291 respectively. Compare those thresholds against
actual mixed-reader measured worker throughput, not the database-only XML
throughput.

Use the existing S060 encrypted rebuild and AUTH_READ_SEO_LOAD_PASS
fixtures; extend metadata-only tests on a fresh isolated database for
200k/1m/5m rows. Separate full-source verification, dense/sparse/stale
metadata queries, age-out and concurrent readers. Do not silently relax the
4s sitemap budget or extend receipt validity to disguise missed capacity.
Heavy tests must be explicitly invoked, never create millions of records
in normal PR CI. No production activation until an actual measured capacity
report and a reviewed operational cap are available.

Protocol reference: https://www.indexnow.org/documentation
Yandex guidance: https://yandex.com/support/webmaster/en/indexing-options/index-now.html

## Shared technical SEO boundary — ERROR-TRACK (#2157)

Agreed coordination for [#2157 ERROR-TRACK](https://github.com/calex794/tor/pull/2157)
and [#2158 SEO-SCALE-01](https://github.com/calex794/tor/pull/2158). Keep
two PRs, no third subsystem. This section is the canonical cross-PR contract;
the ERROR-TRACK plan references it. These are implementation requirements,
not a claim that either draft already satisfies them.

### Ownership and dependencies

| Responsibility | Owner |
| --- | --- |
| Exact canonical identity, live anonymous ACL, SEO mode, reviewed active generation, eligibility, sitemap, authoritative lastmod | F/H, existing S060 and #2158 |
| Content/public-availability transitions, formerly public URL history, fenced notification queue, IndexNow transport and sender metrics | F/G/H/I, #2158 |
| Real final HTTP 404 observation, redaction, bounded aggregation, admin diagnostics, internal-link tests | I/H/A, #2157 |
| One bounded anonymous HTTP probe and sitemap-to-public-HTTP consistency audit | I/H with F contract, #2157 |
| PostgreSQL/source verification, evidence refresh, dense/sparse/stale sitemap-query performance | F/H, #2158 |
| End-to-end public HTTP regression combining both branches | I, #2157 on integrated main after #2158 |

Reuse the existing typed BookUrl, ChapterUrl, CatalogTopic and
TrustedSeoOrigin identities, and existing search/SEO policy and live verified
chapter predicate. IndexNowPath must be an adapter over these identities,
not another ACL or canonical decision. ERROR-TRACK-06 consumes the emitted
active sitemap and actual anonymous HTTP responses; do not make tor-security
query private books, source storage or SEO queue tables. Where a typed
read-only status is necessary, wire through the existing contract/web boundary.
Do not add a direct dependency between sibling feature crates.

Keep the SEO renderer/source-proof worker distinct from the HTTP diagnostic
probe: a public GET is not an SSR evidence receipt, and an evidence receipt
is not an external availability check. Do not start a second HTTP probe in
SEO-SCALE or a second SEO worker in ERROR-TRACK. No direct writes by the
diagnostic subsystem to SEO eligibility, publication facts, active generation,
lastmod or IndexNow state.

### Common observation and notification rules

| Observation or authoritative transition | Required handling |
| --- | --- |
| New/changed eligible canonical page, including a real return to public eligibility | #2158 queues the current public identity after all live and runtime gates; #2157 does not send |
| Previously public page genuinely withdrawn | #2158 removes it from the live sitemap and queues a withdrawal only when prior public history and current authoritative withdrawal are verified |
| Never-public URL, scanner request, arbitrary 404 or untrusted Referer | No IndexNow entry, no private-resource lookup and no inference about existence |
| Sitemap URL still listed in the active scope but confirmed 404, unexpected redirect, soft 404, wrong canonical or noindex | #2157 records a consistency defect; recheck current sitemap membership/generation to distinguish concurrent legitimate withdrawal |
| 401/403/429/5xx, timeout or inconclusive probe | Record the actual result separately, back off; no inference of deletion or automatic IndexNow notification |
| Recovered HTTP 200 | Availability observation only; revalidate canonical/indexability and actual internal-link repair. #2158 sends only for an authoritative eligible change/restoration, not because a probe returned 200 |
| Receipt expiry, renderer generation change, physical placement change or a transient infrastructure failure | No content lastmod advance or automatic withdrawal notification |

The sitemap audit must inspect the exact active published map, not a pending
renderer generation. Validate expected HTTP status, content type, final URL,
canonical and both HTML robots and X-Robots-Tag. Classify intentionally absent
or noindex pages according to scope; disabled SEO is disabled, not a broken
sitemap. A concurrent edit can make a sampled URL disappear legitimately;
unconfirmed observations and stale samples must not become confirmed defects.

### Shared budget, privacy and reporting

#2157 owns the single read-only HTTP recheck implementation used for both
observed 404 candidates and sitemap checks. Start with one common ceiling of
50 URLs/hour, at most two concurrent requests and a 3s per-request timeout;
share/deduplicate canonical targets and schedule fairly across both sources
with a durable cursor and separate coverage counters. No second 50/hour
allowance. This is a conservative proposed production ceiling, to be verified
on the actual ingress before explicit activation. Full fixture maps are
checked in CI; production checks are bounded samples, never a promise to
visit every URL at million-page scale. No external URL, forwarded headers,
cookies, arbitrary query, DNS override, private network access or SSRF.
Use only trusted canonical same-origin read-only destinations with the
existing path policy. Exact normalized public taxonomy URLs may enter via
the authoritative sitemap, not via a raw query in a request log; do not
relax ERROR-TRACK redaction or snapshot bounds. Overlong/unsafe paths remain
aggregate-only. Diagnostic requests do not create reader views, real-404
counts, synthetic crawler visits or public content-change events.

Keep the existing separate data owners: #2157's bounded sanitized diagnostic
snapshot for real 404s and probe outcomes; #2158's PostgreSQL queue/history
for notification delivery and content changes. No duplicate URL history
table for the same purpose, raw log access for web, shared writer or new
database/service. Present cross-links/read-only typed summaries in the
existing admin shell: error observations and sitemap defect/coverage from
#2157; queue lag, accepted/rejected/retry, evidence/lastmod coverage from
#2158. Keep "notification accepted", "verified crawler visit", and "indexed
by provider" separate; do not infer indexing from HTTP 200/202 or crawler
visits. Verified crawler attribution may reuse existing tor-security only
where actually established; otherwise unknown. No new raw IP/UA/Referer
retention or per-user tracking. If later measuring IndexNow impact, compare
matched eligible URL cohorts only after explicit operational approval, using
actual verified visits/provider reports and reporting unknown coverage.

### Integration and acceptance

1. #2158 owns the shared SEO identity/live-policy/notification/lastmod
   changes; finish its own PostgreSQL, mocked-provider, ACL and capacity
   acceptance first. #2157 can implement logging, aggregation, admin and
   internal-link checks independently in parallel.
2. Finish #2158, merge only after required checks and actual acceptance;
   synchronize #2157 with the resulting main before final ERROR-TRACK-06
   wiring and combined acceptance. Both remain independently default-off
   until their separate operational gates. Do not weaken existing CI or
   force-enable anything on the VPS.
3. Use the existing S060 scheduled_release_http_pg/seo_chapter_sitemap
   fixtures and existing browser/edge Integration CI; one integrated HTTP
   consistency test owner (#2157), no duplicate workflow. #2158 owns
   independent metadata/load/evidence and notification state-machine tests.

Joint negative/regression matrix: valid public page -> sitemap with valid
lastmod and eligible notification; draft/paid/held/hidden/deferred/guest
excerpt -> absent and never-public notification forbidden; legitimate
withdrawal -> absent plus eligible withdrawal only with prior history;
injected stale map -> confirmed defect after membership recheck; 200/noindex,
wrong canonical, soft 404, redirect -> diagnostic defect, not notification;
503/429/timeout -> inconclusive and bounded retry; repaired 200 without
authoritative change -> no notification; unchanged refresh -> unchanged
lastmod and no notification; duplicated/overlapping probe targets -> one
request within the joint cap; restart/overlapping claims -> no lost pending
notification or stale acknowledgement; disabled/missing/stale reports remain
distinct; synthetic CI never contacts a real search engine. Existing ACL,
reader access, EDGE/RIL/security, privacy and performance checks remain
mandatory. Record exact combined SHA, evidence and coverage/limitations.

### Explicit capacity exercise

Follow [#2159](https://github.com/calex794/tor/issues/2159). Use the existing
ignored drop_04d_100k_bounded_worker_import test in the existing
drop_04d_worker_pg_minio target. The optional **TOR isolated SEO capacity**
workflow runs every Sunday at 00:23 UTC (03:23 Moscow). The first Sunday
of each UTC month also attempts the million tier, only after the 200000
tier passes on the same immutable main SHA. The original GitHub run creation
time anchors the calendar across reruns and short delays. Manual dispatch
selects a maximum tier and optionally supplies the exact 40-character
dispatch SHA (defaults to github.sha); 5000000 is manual-only and follows
successful 200000 and 1000000 on that same SHA. Each tier uses a new
GitHub-hosted runner, disposable PG18 and private loopback MinIO; a failed
or resource-refused smaller tier blocks the next. Shared concurrency
prevents overlapping capacity workflows.

The lightweight planner reuses the existing read-only exact-main CI
verification (including all mandatory jobs and branch policy), with a
bounded 1200-second wait. Missing/failed evidence blocks the exercise,
never changes the required CI or starts a duplicate full suite. Scheduled
and manual runs pin the event SHA; dirty tracked code, unexpected refs,
workflow identity or non-isolated credentials refuse admission. Both
IndexNow flags are off. No external delivery, production access, automatic
PR job, write token, or release receipt. The regular guard remains 25k on
ordinary PRs and 100k on main/manual full acceptance.

The dedicated harness sets TOR_SEO_SCALE_DISPOSABLE=1 and
TOR_DROP_LOAD_CHAPTERS only for the existing named ignored test. These
are full PACK imports; the preliminary free-disk admission floors of
6/16/48 GiB are conservative operational limits, not measured footprint
predictions. A larger tier may need a larger isolated runner. Exact SHA,
runner resources, PostgreSQL service accounting, test logs and sample
receipt are retained for 90 days under tier/SHA/attempt-specific artifact
names. The receipt requires the actual import/cardinality
markers and 256 real mixed deliveries, with separately measured baseline
and mixed TOC p95 and refresh p95. The dense receipts are synthetic
metadata stress only; 265 actual delivery operations are expected in
the extended fixture, including the final sparse probe. Compare the
direct sample rate with the nominal early-refresh target, but do not
infer sustained managed-worker, queue or production throughput from
this short sample. No throughput acceptance is implied by PR CI.
