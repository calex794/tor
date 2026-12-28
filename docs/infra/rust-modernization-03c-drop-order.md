# RUST-MODERN-03C / I-02 — explicit temporary destruction boundaries (S062)

First production slice on main 09517c129f1474fd980d4a34f72091aa7468d0bf. The initial production audit
(#1638) reported 147 tail_expr_drop_order locations. This slice addresses 23
baseline diagnostic locations in 18 source files; exact reduction must be
verified by rustc.

## Review and intent

- Completed SQLx commit futures: finish the commit and map errors before
  returning success. No changes to SQL, isolation, commit/rollback policy.
- Borrowed connection / preview transaction: await to completion, then release
  the connection or read-only transaction explicitly before returning its
  owned result. The preview still does not commit.
- Entitlement and refund preflight: finish the awaited result before matching
  or constructing the quote. Validate the target version before the refund
  gate, as before. No change to payment, authorization, price or version rules.
- Mail: drop the completed or cancelled timeout future while the dispatch
  serialization guard, operator grant, connection and zeroizing message
  buffer remain in scope. Keep original timeout and failure mapping.
- Storage: finish the exact-version proof and final PACK authorization before
  using their owned result. No new read or retry; the final authorization
  comparison still precedes delivery of any source.
- Background workers: await/receive the result before matching, without
  changing timeouts, worker loop transitions or shutdown conditions.

This intentionally makes temporary cleanup explicit and earlier where the
future has completed or has been cancelled by its existing deadline. Do not
claim identical destructor scheduling or runtime performance until tested.
No new allocations, dependencies, unsafe code, SQL statements, features,
release, manifest or Edition changes.

## Diagnostic targets

| Crate | Baseline locations |
| --- | ---: |
| books | 3 |
| commerce | 5 |
| mail | 8 |
| storage | 4 |
| reading | 1 |
| traffic_behavior | 2 |
| Total | 23 |

## Acceptance and remaining work

Existing Repository rules, formatting, Clippy, workspace tests, PG/S3/HTTP,
mail transport and worker acceptance must pass. Run the independent #1638
audit on the combined modernization snapshot after integration; report actual
compiler diagnostic reductions per feature profile. No blanket lint allow
and no mechanical rewriting of unmatched or ambiguous cases. Do not merge
or deploy while required checks fail. Review remaining test and web locations
in separate bounded groups.


## Second slice — remaining non-Web baseline

Addresses the other 23 non-Web baseline locations (46 out of the original
147 in total for this PR). Original diagnostic coordinates are from the
same Production audit, not a new successful compiler run.

| Crate | Additional baseline locations |
| --- | ---: |
| Accounts | 4 |
| Commerce | 1 |
| Mail | 1 |
| Reading | 2 |
| Search | 1 |
| Social | 5 |
| Storage | 7 |
| Support | 1 |
| Traffic Behavior | 1 |
| Total | 23 |

Explicit awaited bindings preserve the order of query evaluation and
scope of transaction locks. Social projection still takes the pair lock
before checking a block; every membership branch and the group lock /
offer check remain in the original order. Default denial is unchanged.
The SEO response size limit, reconciliation cursor termination, transport
disconnect, and worker shutdown conditions are unchanged. JoinSet drain
loops use is_empty and join_next exclusively in the owning task; no new
tasks are inserted during the drain. Retain all original assertions.
No new allocations on the hot path, new dependency or lint suppression.
The existing 999-line Social integration file remains within its limit.
Also applied the exact CI rustfmt diff to paid_free_opening.rs.

Remaining baseline: 101 Web locations, subject to fresh compiler evidence.
Do not merge until current CI has passed.


## Third slice — Web HTTP and administrative handlers

Addresses 34 baseline diagnostic locations in 23 Web production files:
admin mail/storage/refunds and SEO, comments and ratings, registration
resend, Layer authoring, library views, cover moderation, reply read state,
retention, Surprise, text issues and chapter/package image publication.

The changes bind each completed operation result before matching it; the
existing match arms, request/session checks, CSRF, timeout parameters, error
mapping, redirects and database/service calls are retained. The mail
transport probe maps the original failure before returning success.

Coverage accounting: 46 non-Web + 34 Web = 80 of 147 baseline
tail_expr_drop_order locations addressed in this PR. 67 Web locations
remain to review, including workers, S3/reading paths and integration tests.
These are baseline target counts, not measured compiler reductions.
The static pilot's prior failure occurred at immutable snapshot preparation
before analysis; do not weaken that integrity check or infer a regression
from the failed setup. Required CI and a new compiler audit are pending.

## CI repair and main synchronization

The third slice passed formatting, release compilation, S3/reader, commerce,
reading and other selected integration jobs. Accounts scoped-action testing
failed to compile because one Result layer was not unwrapped; restore the
original success assertion, including both JoinError and SQL error checks.
The RIL mail probe validator uses an exact normalized function body. Update
its canonical body to the equivalent explicit successful return, preserving
its exact equality (credentials, transport probe and BAD_GATEWAY propagation).
New negative controls prove that bypassing the probe, swallowing its failure,
or changing the mapped failure still fails the validator. No broader allow.
The PERF-STATIC run stopped before analysis because the recorded event base
was stale relative to the actual merge parent. Synchronize with main, without
changing the snapshot validation or claiming the pilot passed. The two sets
of file changes from the previous main ancestor were disjoint.


## Fourth slice — remaining Web runtime and worker locations

Addresses 46 further baseline diagnostic coordinates in 26 source files
(including the duplicate diagnostic path for verified_grant.rs included
in the test target). The old audit also has 21 remaining example/integration
test coordinates. The count is coverage of reviewed source locations,
not a measured lint reduction.

- Complete the registration lookup and handle the existing error before
  queueing. Preserve resend priority, intent selection and batch limit.
- Await lookup, read, proof, grant and comment results before matching.
  Preserve every response arm, authorization and final version check.
- Complete or cancel timeout futures before continuing shutdown, lease
  renewal and worker iterations; keep original deadlines, backoff and
  fenced commit behavior.
- Keep the existing inventory reservation, exact-byte verification,
  encrypted storage audit, and public/paid chapter separation. No new
  SQL or S3 requests, fan-out, retry or dependency.
- Keep original paid opening reserve/stage/promote ordering and propagate
  the same errors; no fallback to another source.

CI repair: integration run 48146843905 passed 23/25 jobs, with the
demo lints and required aggregate failing because the auth-spray JoinSet
drain did not unwrap the inner repository Result. Restore the original
two error checks after selecting the completed task; do not ignore the
Result. Repository rules, REC feedback acceptance and PERF-STATIC passed
on the preceding commit. The new revision requires independent acceptance.

Coverage after this slice: 126 of 147 tail_expr_drop_order baseline
coordinates (46 non-Web, 80 Web). All working Web source files in the
original report have been reviewed. Remaining: 21 example/test coordinates,
then a fresh audit on the integrated current main. No edition switch,
lint suppression or deployment in this slice.


## Fifth slice — remaining baseline example and test coordinates

Addresses the final 21 baseline tail_expr_drop_order diagnostic coordinates
in 15 files. The two verified_grant coordinates with a tests/../src path
were addressed by the previous source edit, not counted again here.

- Operator examples retain their original safety/loopback/approved archive
  guards, exact evidence, error handling and iteration bounds. Explicitly
  release the archive store only after its operation completes.
- Auth/SEO and cover tests retain the same response status, private headers,
  content absence, owner-only visibility and worker result checks.
- Contention fixtures retain every original task, JoinError assertion,
  timeout, sample count and latency threshold. JoinSet iteration owns the
  set; no producer can insert work during these drains.
- S3 pagination and HTTP chunk checks retain page sizes, EOF handling,
  error propagation, byte limits and exact object identities.
- Preserve guest-prefix revision assertions after deletion fencing,
  restore scenarios, disposable fixture boundaries and paid/free separation.
- Apply the exact preceding CI formatting fix in guest_prefix_worker/runtime.rs.

The complete original 147 tail_expr_drop_order coordinates now have an
associated review/edit. This is coverage of the old report, not a proven
zero-warning result. The original 204 Edition compatibility coordinates
are covered across #1641, #1643 and this PR; the combined current-main
compiler audit remains mandatory. No edition switch or deployment.
Synchronized with main 8f07eac5a183967645e4f59e5979b89cea8a864c after verifying
19 disjoint new main files and retaining all existing PR files.
