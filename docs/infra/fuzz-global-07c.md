# GLOBAL-07C: reviewed windows in nested runtime logs

Historical checkout: 15638608a2338f81f5e411fd6cda188b7b91e528.
Ordinary coverage run 48778350446; Integration CI run 48778350528.
Jobs 149960960248 (paid-private-e2e import) and 149960960302
(paid-private-e2e paid) completed successfully on that checkout.
The reader-browser job 149960960006 was also reviewed; no additional
isolated harness was attributed from it.

The original 07B automatic audit remains conservative: 888 matched, 144
unresolved. Review of full ordered windows with exact package, source
target, unique test name, a single running announcement and a matching
successful summary yields ten additional named successes. None of the ten
appear as an explicit named success in the sixteen 07B runtime logs.
The manually reviewed historical count is therefore 898/1032 (87.02%),
with 134 attribution gaps. This is not code coverage or proof that
every passing test executed meaningful assertions.

| Job | Package | Target | Test |
|---|---|---|---|
| 149960960248 | tor-web | tests/free_inventory_operator_pg_minio.rs | drop_07d_observed_pages_resume_and_commit_unknown_counts_without_gc |
| 149960960248 | tor-web | tests/free_inventory_operator_pg_minio.rs | drop_quarantine_drill::drop_07i_preserves_newer_version_and_resumes_after_lost_delete_ack |
| 149960960248 | tor-books | tests/free_import_transport_pg.rs | drop_04d_transport_is_immutable_fenced_and_adopts_legacy_single |
| 149960960248 | tor-web | tests/drop_04e_worker_faults.rs | drop_04e_cleanup_failure_keeps_committed_pack_and_does_not_reimport |
| 149960960248 | tor-web | tests/drop_04e_worker_faults.rs | drop_04e_pg_stage_and_mid_batch_failures_roll_back_every_publication |
| 149960960248 | tor-web | tests/drop_04e_worker_faults.rs | drop_04e_real_pack_io_faults_never_publish_partial_editions |
| 149960960248 | tor-web | tests/drop_04d_worker_pg_minio.rs | drop_04d_100k_bounded_worker_import |
| 149960960248 | tor-web | tests/drop_04d_worker_pg_minio.rs | seo_restricted_matrix::auth_read_restricted_matrix |
| 149960960302 | tor-web | tests/g09_operator_http_pg.rs | g09_http_guest_member_csrf_origin_and_revoked_admin_are_denied |
| 149960960302 | tor-web | tests/paid_scheduled_author_pg.rs | s058_paid_private_browser_staging_and_exact_book_slot_release |

The offline audit now exposes isolated-window review candidates from
ambiguous/partial successful runtime jobs. Candidate jobs are separate from
named success and do not change the automatic matched total. They need
manual review: Cargo stderr and child stdout can interleave and a
syntactically complete window alone cannot authenticate its process.
Use full verified logs and the original exact-checkout manifest rules.

No new runtime job, external access, dependencies or production changes.
The next step is explicit process-scoped receipts for the remaining nested
fixtures and targeted disposable tests for genuine execution gaps.
