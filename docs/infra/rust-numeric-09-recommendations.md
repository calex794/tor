# RUST-NUMERIC-09 / F-05, REC-08, REC-13, FLOW: Recommendations

Original Production audit 48298878880 / artifact 16282826115.
Base main 7e13a9cca359242c7ece1f2346a2f590f19b6d27.
All 58 original numeric diagnostics classified: 41 prepared corrections
(38 source-path coordinates, three separate tests), 17 retained.

| Path under crates/recommendations | Prepared | Retained |
| --- | ---: | ---: |
| src/domain/feedback.rs | 1 | 0 |
| src/repositories/audience/books.rs | 2 | 0 |
| src/repositories/audience/groups.rs | 1 | 0 |
| src/repositories/exposure/write.rs | 2 | 0 |
| src/repositories/feedback/assignments.rs | 3 | 0 |
| src/repositories/feedback/contextual/build.rs | 1 | 0 |
| src/repositories/feedback/contextual/serving.rs | 1 | 0 |
| src/repositories/feedback/organic.rs | 3 | 0 |
| src/repositories/feedback/retirement.rs | 1 | 0 |
| src/repositories/feedback/serving.rs | 1 | 0 |
| src/repositories/feedback/shelf.rs | 2 | 0 |
| src/repositories/postgres.rs | 5 | 0 |
| src/repositories/surprises/decisions.rs | 5 | 0 |
| src/repositories/visits/observe.rs | 0 | 2 |
| src/services/ranking.rs | 7 | 1 |
| src/services/reader_end_shelf.rs | 3 | 2 |
| src/services/reader_end_shelf/policy.rs | 0 | 4 |
| src/services/surprise_schedule.rs | 0 | 3 |
| tests/analytics_invalidation_pg/books.rs | 0 | 1 |
| tests/analytics_invalidation_pg/groups.rs | 1 | 0 |
| tests/analytics_invalidation_pg/retirement.rs | 0 | 1 |
| tests/analytics_invalidation_pg/sources.rs | 0 | 2 |
| tests/audience_groups_pg.rs | 1 | 0 |
| tests/exposure_pg/fixtures.rs | 1 | 0 |
| tests/ret04_minimum_inventory.rs | 0 | 1 |
| Total | 41 | 17 |

Shared daily admission validation checks nonnegative stored counts and
checked addition before issuing recommendation/organic tickets; keep
the 1,000/day, 20-item and existing deduplication/admission semantics.
Pending observation capacity checks use the same fail-closed approach,
preserving the 100,000-proof and 64-proof batch limits. Convert pruning
counts before commit. Neither a new quota nor a new SQL query is added.

Check report page sizes, SQL limits, positions, retirement counts,
ranking revisions/epochs and comparison counts before narrowing or
changing sign. Preserve live access and consent predicates, existing
transactions, locking and storage. For personal rankings, compute the
midpoint of the positive tier gap in i128 and check the i64 result;
check bounded positions and rebalance indices. Preserve floor-half,
tie ordering and 500-book policy. Reader-end shelf uses Reverse(index)
for the identical tie priority and explicit bit-pattern conversions for
hashing. No algorithm, source weight, RNG, hash or distribution change.
Surprise scheduling checks the persisted probability before selecting
an arm. Opaque u64 tickets retain their complete 64-bit patterns in
signed BIGINT via explicit byte reinterpretation, not checked positive
conversion. Existing valid behavior is unchanged. An older open #837
touches surprises/decisions.rs and will require reconciliation if revived.

Retained positions: the two visit timing constants (300 and 5 seconds)
are exactly representable f64 values. The confidence ratio is intentionally
approximate, never an exact persisted counter. Four shelf-policy warnings
cover two conversions after explicit 0..=100 and total-100 checks. The
two shelf pool fixture indices, two surprise sample fixture indices,
and fixed-window modulo draw are bounded. The five retained separate
test positions cover small book/sample indices and positive, explicitly
enumerated periods and retirement limits. No suppression.

New unit regression controls cover quota limits, overflow, negative
stored counts, maximum pending proof capacity, midpoint/rebalance at
i64 endpoints, invalid signed positions, invalid/duplicate shelf IDs,
extreme rotation and extreme policy inputs. Existing real PG exposure,
ranking, audience, retirement and recommendation golden tests remain
required. Strengthened exact group counts and fixture deletion count.
No local compilation or rustfmt available; CI not yet verified.
No SQL, schema, API, dependency, privacy, lint-gate or deployment change.
Existing Notion registry not updated in this slice.

Global original audit: 819/931 classified; 431 prepared corrections
(335 merged at previous checkpoint, 96 pending including Search),
388 retained, 112 outstanding. These are original diagnostic coordinates,
not demonstrated production failures or measured new lint reduction.
