# RUST-NUMERIC-12 / I-02, I-09, RIL-10, E-02, E-07, F-10, AUTH-READ

Original Production audit 48298878880 / artifact 16282826115.
Base main 080c5edfe6cdd386a4d8dce17411971d8f060843 includes FND-06.
All 24 remaining original numeric coordinates classified across five domains.

| Path under crates/ | Prepared | Retained |
| --- | ---: | ---: |
| route_intelligence/src/domain/cost_map.rs | 8 | 0 |
| contracts/src/guest_reading.rs | 2 | 0 |
| contracts/tests/guest_reading_contract.rs | 2 | 0 |
| contracts/tests/reader_manifest_contract.rs | 2 | 0 |
| ads/tests/editorial_pg.rs | 2 | 2 |
| social/src/repositories/group_mail.rs | 1 | 0 |
| social/src/repositories/group_mail/invitations.rs | 1 | 0 |
| social/tests/book_collections_pg.rs | 2 | 0 |
| discussions/src/repositories/public_chapter_comments.rs | 2 | 0 |
| Total | 22 | 2 |

RIL-10 cost-map: check signed counts and route index conversions; replace
ceil(95*n/100) with n-floor(n/20), algebraically identical for every
nonnegative integer n, without multiplication or a narrowing cast.
Preserve existing saturation, fixed 15-route taxonomy, histogram
interval (not exact p95), stable tie ordering and unknown measured SQL
evidence/monetary cost. Check observed request/query/time evidence
before attaching it; do not infer actual DB or monetary cost.

I-02 / AUTH-READ: explicit allowed u8 percentages 10,20,30,50 from
i16. No change to public types, chapter-number rule or free entitlement.
Reject values with matching low bits (e.g. 266) in the contract tests,
including negative extremes. Exact UTF-16 completion test uses checked
length conversion. E-02: checked UTF-16 start/end offsets after existing
limits; preserve original-source quotation and edition/access checks.

E social: compare member count against exact SQL count; checked sum of
active members and pending invitations, reject negative/unrepresentable
counts, keep existing limit 32, authorization, lock order and transaction.
Collection fixture keys use checked signed IDs. F-10: check two Unix
time conversions in editorial tests, retain bounded slot/offset
fixture priorities. The ads test file also appears in #1707, whose
current changes are disjoint from both clock conversions; reconcile
after integration if necessary. No ads runtime or billing change.

New regression controls cover p95 threshold equivalence for 1..1000
and u64 extremes; extreme histogram counts and exact SQL evidence,
guest percentage aliases, invalid/bisected UTF-16 anchors and group
capacity arithmetic. Existing real PG/browser, guest-reader, ads and
cross-crate contract regressions remain required. No dependency, SQL,
schema, public contract, privacy policy, lint suppression or deployment
changes. Local Rust compilation/rustfmt unavailable. Existing Notion
registry not updated in this slice.

## Original queue completion

| Domain | Original diagnostics classified |
| --- | ---: |
| Commerce | 12 |
| Storage | 75 |
| Accounts | 3 |
| Mail | 2 |
| Imports | 13 |
| Ingest | 48 |
| Books | 207 |
| Web | 261 |
| Traffic Behavior | 75 |
| Search | 65 |
| Recommendations | 58 |
| Reading | 53 |
| Observability | 35 |
| Route Intelligence | 8 |
| Contracts | 6 |
| Ads | 4 |
| Social | 4 |
| Discussions | 2 |
| Total | 931 |

Cumulative original-coordinate accounting: 931 classified, 518
prepared corrections (335 integrated and verified by the earlier
596-warning production checkpoint; 183 subsequent candidate
corrections), 413 retained, zero outstanding. Do not equate
classification with integration or demonstrated vulnerabilities.
#1698 is now a combined Search/Recommendations/Reading checkpoint;
avoid independently merging superseded overlapping branches #1702
and #1705. #1709 and this package still require acceptance. After
integration, repeat Default/Production/All-features advisory audits
and all required CI on the exact candidate SHA. Reconcile any new
diagnostics and document remaining intentional casts; 413 is an
accounting estimate, not a measured final warning count.
