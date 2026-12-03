# PERF-STATIC-07 / B / S023 / S349 — reservation and checkpoint costs

Fresh SINGLE import reservation now uses one fixed parameterized INSERT over
a bounded metadata recordset instead of one INSERT per source. Only title,
index, number, SHA-256, byte length and UTF-16 coordinates are serialized;
chapter bodies never enter the metadata payload. Sequence IDs are allocated
inside PostgreSQL, results ordered by explicit input index, and the same
book lock, transaction, immutable constraints and replay path remain.

The verified-upload checkpoint still commits per object. A successful new
immutable INSERT RETURNING needs no redundant SELECT. On conflict, a
separate statement checks the committed receipt AND its owner, command,
chapter, version, digest, size and bucket. This also closes the old replay
check's missing owner/command/chapter predicates. Concurrent exact retries
remain successful; mismatches fail closed. No mutable receipt UPSERT or
deferred checkpoint flush.

Changed fresh-path statement count: N reservation inserts + 2*N receipt
statements become 1 + N, excluding unchanged queries, transaction overhead,
S3 verification and finalization. For 500 objects this section expects
1500 -> 501 statements. Replay/failed inserts still use two statements.
These are structural counts, not a measured latency claim.

Existing disposable PG18 acceptance includes a 500-source reverse-order
fixture verifying IDs, title, SHA, byte length, UTF-16 coordinates, exact
concurrent checkpoint replay, wrong bucket/owner/key/chapter rejection,
one durable checkpoint surviving re-prepare, and no live chapters before
finalization. No schema, dependency, runtime flag or S3 I/O changes.
