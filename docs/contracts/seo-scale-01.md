# SEO-SCALE-01 — F-08 / F-13 / G-10 / S060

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
The current draft includes a PostgreSQL live gate and transport but does not
register a managed worker or connect publication producers yet.

Before runtime activation:
- Attach producers to committed ChapterPublished and all actual public metadata,
  tariff, policy, moderation, deletion and taxonomy transitions. Use the existing
  outbox/managed worker infrastructure. Reconcile missed changes without sending
  never-public paths. Do not equate physical storage or renderer refresh with edits.
- Recheck current public/withdrawn claim and global SEO mode before egress.
  Require the verified active generation for chapter inclusion; no privilege
  expansion. Batch <=500, one fixed endpoint, no redirects. Defer 429 and 5xx;
  retain rejected requests with bounded retry/diagnostics, including HTTP 202
  key verification pending. Add HTTP-date Retry-After handling and backoff.
- Serve the exact operator-supplied root verification file through the reviewed
  edge and route registry. Default off, independently of sitemap preparation.
  No API key, production URL list or raw provider response in logs.
- Add actual local HTTP mock/process restart, noindex/paid/hidden/title-edit,
  taxonomy, concurrent claims and persistent queue tests. No real provider
  notification from CI.

## lastmod

The queue accepts a nullable authoritative content-change timestamp, never
the SSR receipt timestamp. It is not yet a complete public lastmod projection.
Before adding the tag to XML, wire the actual current published revision and
significant book/topic metadata changes; omit dates whose provenance is
unknown. Same content, a receipt refresh, placement change or a new renderer
generation must not advance lastmod. Check delayed release and retraction.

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
