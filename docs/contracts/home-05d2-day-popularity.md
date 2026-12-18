# HOME-05D2 — daily popularity snapshot

Use the existing F-04 verified-reader projection, not campaign priorities,
anonymous card observations, clicks, likes, or catalogue insertion order.
Count distinct active accounts with a qualifying free-chapter completion in
the last 24 completed UTC hours. Multiple chapters from one account are one
vote per book. Exclude the current owner; a public unowned book is eligible.
Reuse the exact C outbox proof and current public/basic/free publication gate
with weekly rising. Paid completions and unverified rows are not counted.

This is retained verified account activity, not unique humans, all reading,
quality, or a proof of demand. An absent result does not imply zero readers.
Require three distinct qualifying accounts, the existing rising-shelf minimum.
Sort by count descending, then book ID descending. Return at most 512 IDs and
aggregate counts with a database-clock anchor. No user identifiers are returned
or newly stored, and no new observation event, migration or dependency is added.

The internal global refresh rejects a session-scoped repository. Use a
read-only repeatable-read transaction, 1500ms statement timeout, 75ms lock
timeout and 2s total budget; failures are explicit unavailable. The existing
completion time index bounds the period, but the query may still aggregate a
large active window: no per-home-request invocation or speed claim.

Next: shared refresh and bounded live hydration. The snapshot grants no access;
current public visibility and reader exclusions must be reapplied before the
final shelf limit. Do not rank with campaign weights. A stale or unavailable
snapshot must not create fabricated popularity or make the homepage unavailable.
EXPLAIN ANALYZE at real scale, anti-abuse review, integration and browser
acceptance remain required. No public activation or deployment in this slice.
