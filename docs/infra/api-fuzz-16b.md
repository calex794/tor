# FUZZ-16B — final boundary reconciliation, not a coverage claim

Reviewed against main 29bd33902ce3b1bf810fc64b3dbffeff81e1ae43; FUZZ-15/16A head before integration
f08f1a06d455b74525056d3a3888c2734fb50836. All 30 identities from
docs/contracts/fuzz-boundary-review-v1.json are reconciled exactly once.
No new mutation cases or fuzz engines. The historical boundary-review
manifest remains unchanged as the original inventory.

## Evidence and acceptance

- #1823 merged: run 49449673327 Integration CI SUCCESS, all nine
  workflows successful at cc2851913a91b0cdc7ec7d47d5fa03585679fc01;
  14 targets in main. Latest calibration 49449673370: 22/25 killed,
  three reader survivors. The proposed #1902 fixes these without adding
  mutations. First fuzz CI 49452480405 failed at lock resolution; exact
  Cargo patch applied (335 packages).
- #1902 adds five targets, 19 total / 172 seeds; exact synchronized
  smoke, coverage and unchanged calibration still required. Main
  moved tor-ads tokio from dev to normal dependencies; include that
  already locked dependency edge. No package version changes from
  the resolved lock.
- #1768 historically passed four finance sequences; new import
  sequences not yet accepted. #1763 passed 96 model transitions on
  a historical head but is not merged. #1756 global coverage join has
  successful specialized CI but is blocked by Integration CI; never
  equate target-scope source coverage to whole-project coverage.
- Named selectors below were checked against existing source/tests or
  mandatory CI invocations; this is not a claim of per-test execution
  on the latest main. Keep integration and deterministic evidence
  distinct from coverage-guided fuzzing. No real credentials,
  production network or data required.

## Original 30 boundary families

| Boundary | Evidence class | Related targets | Existing test contour / receipt | Remaining limitation |
|---|---|---|---|---|
| import_preview | fuzz+runtime | import_text, import_zip, import_docx | chapter_file_import_pg; chapter_file_import_http_pg | Transport dispatch and ownership not fuzzed. |
| import_staging_worker | partial+runtime | import_text | chapter_import_jobs_pg; chapter_import_job_finalize_pg; chapter_import_queue_http_pg; chapter_import_worker_contention_pg | FUZZ-14A receipt pending in #1768; S3 verification not pure. |
| chapter_media_upload | fuzz+runtime | media_decode | cover_jobs_pg; cover_worker_pg; paid_reader_private_media_browser.cjs | Multipart, S3 and asset authority remain runtime. |
| cookie_csrf | unit+runtime | — | auth_cookies.rs: csrf_requires_single_cookie_and_matching_hidden_token; cross_origin_is_rejected_even_with_a_correct_csrf_token; auth_postgres | Private web functions; not directly fuzzed. |
| encrypted_pack_range | fuzz+runtime | encrypted_pack, delivery_contracts | paid_grants_s3_pg; drop_06b_pack_chromium.cjs | Transport and live authorization outside pure targets. |
| free_pack_zstd | fuzz+runtime | free_pack_proof | free_pack_read.rs: short_corrupt_appended_frame_wrong_digest_or_oversize_fails_closed; free_expected_inventory_s3; free_inventory_operator_pg_minio | Structured frame proof not all Zstd decoder/stream shapes. |
| registered_chapter_open | partial+runtime | crypto_envelope, encrypted_pack | crypto/open.rs: registered_paid_markdown_roundtrips_only_authenticated_bytes; wrong_kek_and_version_are_rejected_without_plaintext; retained_v1_works_after_v2_key_activation; paid_grants_s3_pg | Private opener not directly fuzzed; malformed authenticated GZIP remains a gap. |
| registered_asset_open | partial+runtime | media_decode, crypto_envelope | crypto/asset.rs: image_aad_is_immutable_to_exact_version_and_not_chapter_aad; invalid_image_formats_and_oversized_images_fail_before_encrypt; paid_grants_s3_pg; paid_reader_private_media_browser.cjs | Private opener not directly fuzzed. |
| browser_grant_decode | runtime | — | paid_grant_webcrypto_e2e.mjs; paid_reader_minio_chromium_e2e.cjs | Browser/WebCrypto kept as deterministic runtime. |
| browser_verified_source | runtime | — | paid_reader_minio_chromium_e2e.cjs; paid_reader_private_media_browser.cjs | Browser adapter not Rust fuzzed. |
| mail_feedback | proposed+runtime | mail_feedback | test_postbox_relay.py; mail_http_pg; tor-mail slices_pg | Relay parser pending #1902; durable replay and Python relay remain runtime. |
| edge_proxy | runtime | — | TOR standalone fallback edge workflow (49449673350 SUCCESS) | Config/HTTP transport checks, not production traffic. |
| operator_restore | runtime-gap | — | ops/verify-pg18-offsite-restore.sh; ops/verify-s3-offsite-restore.sh | Runbooks only; actual restore receipt not established. |
| login_identity_and_return | proposed+runtime | account_validation | return_target.rs: allow_only_fixed_account_and_canonical_reading_paths; reject_external_urls_and_ambiguous_library_paths; reject_malformed_ids_queries_fragments_and_header_injection; auth_dialog_browser.cjs | Alias checks pending #1902; private return-target not fuzzed. |
| session_revocation_and_renewal | unit+runtime | — | credentials_pg; account_sessions_http_pg a_03_; #1763 historical 96 transitions | Generated session model not merged; live state not pure. |
| direct_purchase_command | fuzz+runtime | finance_commands | tor-commerce slices_pg d_02_, d_03_; #1768 historical finance receipt | Database atomicity/replay separate. |
| batch_purchase_command | fuzz+runtime | finance_commands | batch_checkout_pg; s035_contiguous_paid_browser.cjs | Database contention and grant authority separate. |
| grant_authority_and_direct_entitlement | fuzz+runtime | direct_entitlement, delivery_contracts | paid_grants_s3_pg; paid_grant_webcrypto_e2e.mjs | Live account and version binding separate. |
| refund_approval_and_rejection | partial+runtime | finance_commands, finance_allocation | tor-commerce slices_pg d_06_; direct_refund_browser_http_pg; #1768 historical finance receipt | Pure swap and allocation not full refund state. |
| layer_checkout_and_term_access | partial+runtime | finance_commands, finance_allocation, direct_entitlement | layer_reader_minio_chromium_e2e.cjs; layer_free_private_s3_pg; d05_four_live_layer_chromium.cjs | Temporal SQL authorization not pure model. |
| editorial_campaign_command | proposed+runtime | editorial_commands | editorial_pg_browser.cjs | Normalization pending #1902; serving state separate. |
| promo_offer_domain_candidate | unit+candidate | — | promo_offer.rs: external_urls_accept_only_canonical_https_boosty_targets; outbound_url_debug_cannot_leak_promo_query_or_userinfo; #916 | P1b-00 types-only; caller search returned no matches, not proof of no callers. |
| registration_validation | fuzz+runtime | account_validation | auth_postgres; credentials_pg; auth_dialog_browser.cjs | Identity uniqueness and mail delivery separate. |
| password_recovery | partial+runtime | account_validation | credentials_pg; tor-accounts slices_pg; #1763 historical model receipt | Token issuance/consumption and revocation runtime; model not merged. |
| purchase_revenue_allocation | fuzz+runtime | finance_allocation | tor-commerce slices_pg d_06_; d08_finance_pg | Posting and reversal separate from arithmetic. |
| creator_payout_posting | partial+runtime | finance_commands, finance_allocation | d09_payout_posting_pg; d09_payout_mature_pg; s039_payout_step_up_pg; #1768 historical finance receipt | Internal payout effects runtime; no real transfer. |
| book_registration_moderation | unit+runtime | — | moderation_books_pg; tor-accounts slices_pg | SQL roles/revision/transition authority; no direct fuzz oracle. |
| reading_progress_sync | proposed+runtime | reader_manifest, reading_progress | progress_postgres; age_tier_progress_pg; tor-reading slices_pg c_09_; s006_free_progress_reconcile.test.mjs; s006_paid_progress_reconcile.test.mjs | New progress and reader corrections pending #1902. |
| recommendation_feedback | proposed+runtime | recommendation_feedback | feedback_pg; recommendation_preferences_pg; recommendation_feedback_http_pg; REC feedback acceptance | New pure target pending #1902; live exclusions and consent separate. |
| public_search_filters_and_cursor | proposed+runtime | search_filters | catalog.rs: lexical_cursor_rejects_nul_and_preserves_valid_keys; cursor_hex_is_const_and_lowercase_only; search_pg; f03_unicode_pg; search_visual_smoke.cjs | Numeric filters pending #1902; private lexical cursor not fuzzed; SQL collation separate. |

**Classes:** fuzz+runtime = accepted target plus separate runtime
evidence; partial+runtime = related accepted target, not direct proof of
the whole boundary; proposed+runtime = new target/extension requires
acceptance; unit+runtime = deterministic source controls and runtime
contour; unit+candidate = typed candidate with unit controls, actual
serving not established; runtime = separate environment; runtime-gap =
runbook only, execution evidence missing here.

## Closure policy

Do not widen the mutation catalogue or add another engine. Finish
critical existing PRs, preserve remaining limitations in the final
report, and schedule the same pinned engine with varied seeds and
bounded offline synthetic inputs. Private cookie/redirect/openers,
actual restore, global integration H-09 and runtime authority are
explicit limitations, not invented fuzz successes. Every new
production feature must be evaluated against the current inventory
during regular maintenance; this snapshot is not exhaustive coverage
of all evolving source code. FUZZ-17/18 implement reproducible defect
triage and bounded regular campaigns. No deployment.

## Exact-head acceptance and remaining mutation

Head 6a2af862 passed all ten workflows, Integration 25/25
(49539230471), nineteen-target locked build and coverage replay
(49539230593). Mutation calibration 49539230285 detected 24/25:
storage 6/6, imports 10/10, contracts 8/9. The sole survivor was
`guest-percent` (job 152523833260), which erroneously accepts 40% in
`GuestPrefix::excerpt`. The deterministic FZG plain-source witness now
checks every unsupported u8 percentage in both direct and stored
projection paths. The original catalogue, production source and corpus
seeds are unchanged. Synchronize on main c20e71e7 with no overlapping
paths. Fresh exact-head calibration and integrated CI remain mandatory;
no claim of 25/25 or complete fuzz coverage until measured.
