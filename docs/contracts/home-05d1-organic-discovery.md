# HOME-05D1: organic discovery evidence

First bounded data-owner slice of HOME-05D; not a new public shelf.

- Reuse the anonymous hourly FLOW aggregates, with no identity, profile history,
  financial signal, or new migration.
- Accept at most 512 unique positive candidate book IDs from a trusted internal
  caller. Read a completed UTC 24-hour window with the existing proof TTL grace.
- Complete collector health and counters must share one repeatable-read
  transaction. Require at least 20 rendered cards, at least 80% coverage and
  consistent counts. Missing, unhealthy, or inadequate evidence is unknown.
- Only organic home observations (campaign zero, empty slot) count. Ads,
  other surfaces and open or previous hours do not contribute.
- Confirmed low exposure means fewer than 5 qualified observed views, including
  measured zero; unknown is never low. Reuse the existing FLOW thresholds.
  Low exposure is not proof of reader demand or book quality.
- Per-candidate lookup uses the existing (book_id, bucket) aggregate index;
  no catalogue-wide sort or per-card network calls. Actual EXPLAIN/load remains
  an acceptance requirement. The read has a 950ms hard overall timeout, intended
  for bounded aggregate preparation, not a new synchronous homepage dependency.
- Candidate IDs do not authorize discovery. The consumer must recheck live ACL,
  explicit exclusions, and relevance before rendering. No public activation.

Next: define separate aggregate popularity ranking (verified reader activity,
not campaign priority or exposure counts), shared refresh outside the request
path, and a live-filtered low-exposure shelf. Validate on a populated PostgreSQL
catalogue and compare relevance/diversity without creating personal ad histories.
