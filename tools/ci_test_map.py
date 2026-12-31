"""I-07: existing CI suites and their Cargo entry points (no test replacement)."""
import json
from pathlib import Path

def acceptance_event(event_name: str, head_ref: str = "") -> str:
    """A PR with a dedicated '100k' branch-name segment requests full CI.

    This only escalates PR workloads; non-PR events can never be reduced.
    GitHub supplies the head ref, consistently across selector and gate jobs.
    """
    segments = head_ref.replace("/", "-").split("-")
    if event_name == "pull_request" and "100k" in segments:
        return "pull_request_full"
    return event_name


def read_ci_event(env):
    """Missing or malformed event metadata must never enable draft shortcuts."""
    try:
        event = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
    except (OSError, KeyError, TypeError, ValueError):
        return {}
    return event if isinstance(event, dict) else {}


def is_draft_pr(event_name, event):
    request = event.get("pull_request") if isinstance(event, dict) else None
    return (event_name == "pull_request" and isinstance(request, dict)
            and request.get("draft") is True)


def integration_mode(event_name, head_ref, event):
    """Ordinary drafts get fast feedback, never acceptance evidence."""
    if not is_draft_pr(event_name, event) or not head_ref:
        return "full"
    segments = "-" + head_ref.replace("/", "-") + "-"
    # Keep explicitly requested benchmark, coverage and diagnostics jobs.
    if (acceptance_event(event_name, head_ref) != "pull_request"
            or head_ref.startswith("test/")
            or any(marker in segments for marker in (
                "-test-coverage-", "-drop-u-scale-reader-",
                "-drop-u-scale-million-", "-ci-diagnostics-",
                "-paid-e2e-benchmark-",
            ))):
        return "full"
    return "quick"


# A suite consumes its roots plus their transitive local Cargo dependencies.
SUITES = {
    "rust": ("rust-demo.yml", ("*",)),
    "postgres": ("tor-pg-runtime.yml", ("*",)),
    "rec_browser": ("tor-pg-rec-browser.yml", ("tor-web", "tor-migrations", "tor-recommendations", "tor-reading", "tor-traffic_behavior", "tor-search", "tor-ads")),
    "reading_analytics": ("tor-pg-reading-analytics.yml", ("tor-reading", "tor-web", "tor-recommendations", "tor-traffic_behavior", "tor-search", "tor-ads", "tor-migrations")),
    "migrations": ("postgres-migrations.yml", ("tor-migrations",)),
    "reader_browser": ("tor-reader-visual.yml", ("tor-web", "tor-migrations", "tor-observability")),
    "visual": ("visual-smoke.yml", ("tor-web", "tor-observability")),
    "cover_browser": ("tor-cover-browser.yml", ("tor-web", "tor-migrations", "tor-ingest")),
    "image": ("image-pipeline.yml", ("tor-ingest",)),
    "crypto": ("storage-crypto.yml", ("tor-storage", "tor-contracts")),
    "storage_s3": ("storage-s3.yml", ("tor-storage",)),
    "cover_s3": ("tor-cover-s3.yml", ("tor-web", "tor-ingest")),
    "search_load": ("tor-f02-load.yml", ("tor-search", "tor-migrations")),
    "paid_e2e": ("tor-paid-grant-e2e.yml", ("tor-web", "tor-migrations")),
    "backup_recovery": ("tor-disaster-recovery.yml", ("tor-web", "tor-migrations")),
    "purchased_recovery": ("tor-s334-restore.yml", ("tor-web", "tor-migrations")),
}

# One automatic CI workflow executes all suites; legacy workflow files remain manual-only.
CI_WORKFLOW = "tor-integration.yml"
CI_REQUIRED_JOB = "ci-required"
SUITE_JOB_IDS = {
    "rust": "demo",
    "postgres": "postgres-runtime",
    "rec_browser": "pg-rec-browser",
    "reading_analytics": "pg-reading-analytics",
    "migrations": "migrations",
    "reader_browser": "reader-browser",
    "visual": "visual",
    "cover_browser": "author-cover",
    "image": "image",
    "crypto": "crypto",
    "storage_s3": "s3-provider",
    "cover_s3": "s3-cover-build",
    "search_load": "f02-100k",
    "paid_e2e": "paid-private-e2e",
    "backup_recovery": "sealed-remote-copy",
    "purchased_recovery": "purchased-v1-recovery",
}

# GitHub's Jobs API expands matrix children into distinct display names.
# Keep logical job IDs above for workflow needs/selection; release evidence
# must independently verify EVERY child. Architecture tests bind these
# reviewed axes to the actual integration workflow.
PAID_E2E_LANES = ("paid", "free", "import")
SUITE_JOB_MATRICES = {
    "paid_e2e": ("lane", PAID_E2E_LANES),
    "rust": ("lane", ("tests", "release")),
    "postgres": ("shard", ("foundation", "reading", "commerce")),
    "rec_browser": ("lane", ("current", "historical")),
}


def suite_api_job_names():
    """Exact GitHub Jobs API names for each logical mandatory suite."""
    return {
        suite: tuple(f"{job_id} ({value})" for value in SUITE_JOB_MATRICES[suite][1])
        if suite in SUITE_JOB_MATRICES else (job_id,)
        for suite, job_id in SUITE_JOB_IDS.items()
    }


# Deployment workflows contact the VPS: operator dispatch only, never automatic CI.
MANUAL_WORKFLOWS = {
    "tor-vps-staging.yml", "tor-update-site.yml", "tor-release-maintenance.yml",
    "chapter-import-s3.yml",
}
# The release engine is not independently dispatchable; only reviewed manual callers.
RELEASE_ENGINE_WORKFLOWS = {"tor-one-click-release.yml"}
# Isolated manual build proof only: no release/signing, environment, SSH or S3 access.
BUILD_ONLY_WORKFLOWS = {"tor-s3-candidate-build.yml"}
# Safe local-only performance workflows run for changes to their harness, and
# can also be started manually. They never contact live infrastructure.
PERFORMANCE_WORKFLOWS = {
    "tor-home-unified.yml", "tor-http-load.yml", "tor-f04-sandbox.yml",
    "perf-static-import-ab.yml", "tor-flow-scale-30.yml",
    "tor-binary-size.yml",
}
# Dedicated throwaway network-namespace ingress test: no PostgreSQL, no live hosts.
ISOLATED_GATEWAY_WORKFLOWS = {"tor-vps-ingress.yml", "tor-fallback-edge.yml", "tor-deploy-vm.yml"}
# Additional exact-head PG/HTTP/Chromium acceptance; never a deployment gate.
ACCEPTANCE_WORKFLOWS = {
    "rec-feedback-acceptance.yml", "tor-fnd06-two-release.yml",
    "tor-binary-size-release-acceptance.yml",
    "tor-seo-capacity.yml",
}
POSTGRES_SUITES = {
    "postgres", "rec_browser", "reading_analytics", "migrations", "reader_browser", "cover_browser", "cover_s3",
    "search_load", "paid_e2e", "backup_recovery", "purchased_recovery",
}
BROWSER_SUITES = {"rec_browser", "reader_browser", "visual", "cover_browser", "paid_e2e"}

# These production areas can change access, money, publication, or delivery.
# They must run the complete available B/C/D/G/H/I pack regardless of the graph.
CRITICAL_PACKAGES = {
    "tor-ads",  # Editorial availability and fresh administrator authority.
    "tor-contracts", "tor-accounts", "tor-books", "tor-reading", "tor-commerce",
    "tor-storage", "tor-ingest", "tor-imports", "tor-migrations", "tor-traffic_behavior",
    "tor-route_intelligence", "tor-support", "tor-referrals", "tor-social", "tor-mail",
}
KNOWN_PACKAGES = CRITICAL_PACKAGES | {
    "tor-web", "tor-search", "tor-recommendations", "tor-observability",
    "tor-discussions", "tor-security",
}

# Standalone test/harness edits do not change the library consumed by other suites.
# New/unclassified tests deliberately fall back to full, never to an empty pack.
TEST_SUITES = {
    "tools/rec13_browser_acceptance.sh": {"rec_browser"},
    "tools/rec13_browser.cjs": {"rec_browser"},
    "tools/audience_pg_browser.cjs": {"rec_browser"},
    "tools/flow_report_visual.cjs": {"reader_browser", "rec_browser"},
    "tools/rec_shares_admin_pg_browser.cjs": {"rec_browser"},
    "crates/recommendations/tests/catalog_feed_pg.rs": {"rust", "postgres", "rec_browser"},
    "crates/recommendations/tests/catalog_feed_pg/contextual_scale.rs": {"rust", "rec_browser"},
    "crates/search/tests/seo_pg/analytics.rs": {"rust", "reading_analytics"},
    "crates/recommendations/tests/feedback_pg.rs": {"rust", "postgres"},
    "crates/recommendations/tests/generations_pg.rs": {"rust", "postgres"},
    "crates/web/tests/recommendation_feedback_http_pg.rs": {"rust", "postgres"},
    "crates/ingest/tests/image_pipeline.rs": {"rust", "image"},
    "crates/ingest/tests/s3_provider.rs": {"rust", "cover_s3", "cover_browser"},
    "crates/ingest/tests/cover_jobs_pg.rs": {"rust", "postgres"},
    "crates/ingest/tests/outbox_pg.rs": {"rust", "postgres"},
    "crates/imports/tests/chapter_import_jobs_pg.rs": {"rust", "postgres"},
    "crates/books/tests/chapter_import_job_finalize_pg.rs": {"rust", "postgres"},
    "crates/web/tests/chapter_import_queue_http_pg.rs": {"rust", "postgres"},
    "crates/storage/tests/crypto_webcrypto.mjs": {"crypto"},
    "crates/storage/tests/private_objects.rs": {"rust", "crypto"},
    "crates/storage/tests/s3_private_provider.rs": {"rust", "storage_s3"},
    "crates/storage/tests/storage_registry_pg.rs": {"rust", "postgres"},
    "crates/contracts/tests/paid_delivery_contract.rs": {"rust", "crypto"},
    "crates/search/tests/f02_load_pg.rs": {"rust", "search_load"},
    "crates/search/tests/f04_rising_perf_pg.rs": {"rust", "search_load"},
    "crates/search/tests/search_pg.rs": {"rust", "postgres"},
    "crates/search/tests/catalog_window_pg.rs": {"rust", "postgres"},
    "crates/web/tests/catalog_pagination_http_pg.rs": {"rust", "postgres"},
    "crates/reading/tests/book_likes_pg.rs": {"rust", "postgres"},
    "crates/web/tests/book_likes_http_pg.rs": {"rust", "postgres"},
    "crates/search/tests/perf233_projection_pg.rs": {"rust", "postgres"},
    "crates/search/tests/f03_unicode_pg.rs": {"rust", "postgres"},
    "crates/referrals/tests/slices_pg.rs": {"rust", "postgres"},
    "crates/social/tests/slices_pg.rs": {"rust", "postgres"},
    "crates/support/tests/slices_pg.rs": {"rust", "postgres"},
    "crates/mail/tests/slices_pg.rs": {"rust", "postgres"},
    "crates/web/tests/support_http_pg.rs": {"rust", "postgres"},
    "crates/accounts/tests/referral_signup_decision_pg.rs": {"rust", "postgres"},
    "crates/recommendations/tests/slices_pg.rs": {"rust", "postgres"},
    "crates/discussions/tests/slices_pg.rs": {"rust", "postgres"},
    "crates/discussions/tests/public_book_comments_pg.rs": {"rust", "postgres"},
    "crates/observability/tests/store_sqlite.rs": {"rust"},
    "crates/observability/tests/trace_store_daemon.rs": {"rust"},
    "tools/visual-smoke.cjs": {"visual"},
    "tools/tor_appearance_browser_smoke.cjs": {"visual"},
    "tools/operator_trace_visual_smoke.cjs": {"visual"},
    "tools/operator_trace_pg_smoke.py": {"reader_browser"},
    "tools/quality_guardian.py": {"migrations"},
    "tools/quality_guardian/flow.sql": {"migrations"},
    "tools/quality_guardian/finance.sql": {"migrations"},
    "tools/quality_guardian/history.sql": {"migrations"},
    "tools/quality_guardian/storage.sql": {"migrations"},
    "tools/operator_trace_pg_browser.cjs": {"reader_browser"},
    "tools/enot_import_overview.cjs": {"paid_e2e"},
    "tools/newboo_cover_visual_smoke.cjs": {"visual"},
    "tools/reader_visual_smoke.cjs": {"reader_browser"},
    "tools/home_spotlight_visual_smoke.cjs": {"reader_browser"},
    "tools/ui_private_matrix.cjs": {"reader_browser"},
    "tools/client_perf_browser.cjs": {"reader_browser"},
    "tools/client_perf_metrics.cjs": {"reader_browser", "paid_e2e", "rec_browser", "cover_browser"},
    "tools/client_perf_home.cjs": {"rec_browser", "cover_browser"},
    "tools/client_perf_rich_home.cjs": {"cover_browser"},
    "tools/client_perf_real_paid_media.cjs": {"paid_e2e"},
    "tools/client_perf_real_paid_toc.cjs": {"paid_e2e"},
    "tools/client_perf_metrics.test.cjs": {"reader_browser"},
    "tools/client_perf_assets_ab.cjs": {"reader_browser"},
    "tools/client_perf_assets_ab.test.cjs": {"reader_browser"},
    "tools/client_perf_private_toc.cjs": {"reader_browser"},
    "tools/client_perf_scale.cjs": {"reader_browser"},
    "tools/client_perf_scale_fixture.sql": {"reader_browser"},
    "tools/client_perf_session.cjs": {"reader_browser"},
    "tools/client_perf_session_fixture.sql": {"reader_browser"},
    "tools/client_perf_acceptance.cjs": {"reader_browser"},
    "tools/client_perf_acceptance.test.cjs": {"reader_browser"},
    "tools/auth_dialog_browser.cjs": {"reader_browser"},
    "tools/mail_browser_pg.cjs": {"reader_browser"},
    "tools/support_browser_pg.cjs": {"reader_browser"},
    "tools/referral_share_browser_smoke.cjs": {"reader_browser"},
    "tools/author_chapter_visual_smoke.cjs": {"reader_browser"},
    "tools/enot_registration_review.cjs": {"reader_browser"},
    "tools/enot_restart_browser.cjs": {"reader_browser"},
    "tools/loop_01_browser_smoke.cjs": {"reader_browser"},
    "tools/chapter_file_import_browser.cjs": {"reader_browser"},
    "tools/search_visual_smoke.cjs": {"reader_browser"},
    "tools/ranking_visual_smoke.cjs": {"reader_browser"},
    "tools/author_cover_pg_visual_smoke.cjs": {"cover_browser"},
    "tools/paid_reader_browser_smoke.cjs": {"reader_browser"},
    "tools/client_perf_media.cjs": {"reader_browser"},
    "tools/client_perf_raster.cjs": {"reader_browser"},
    "tools/client_perf_free_media.cjs": {"reader_browser"},
    "tools/paid_reader_minio_chromium_e2e.cjs": {"paid_e2e"},
    "tools/drop_06b_pack_chromium.cjs": {"paid_e2e"},
    "tools/d05_layer_toc_chromium.cjs": {"paid_e2e"},
    "crates/web/tests/drop_04a_pack_direct_pg_minio/retained_layer_pack.rs": {"rust", "paid_e2e"},
    "crates/web/tests/layer_free_private_s3_pg.rs": {"rust", "paid_e2e"},
    "tools/d05_layer_free_reader_contract.test.mjs": {"rust", "paid_e2e"},
    "crates/web/tests/layer_free_browser_contract.rs": {"rust", "paid_e2e"},
    "crates/web/tests/drop_04a_pack_direct_pg_minio.rs": {"rust", "paid_e2e"},
    "crates/web/tests/drop_04d_worker_pg_minio.rs": {"rust", "paid_e2e"},
    "crates/web/tests/drop_04e_worker_faults.rs": {"rust", "paid_e2e"},
    "crates/web/tests/drop_04e_worker_faults/proxy.rs": {"rust", "paid_e2e"},
    "crates/web/tests/drop_04d_worker_pg_minio/support.rs": {"rust", "paid_e2e"},
    "crates/web/tests/drop_04d_worker_pg_minio/candidate_profile.rs": {"rust", "paid_e2e"},
    "crates/web/tests/drop_04d_worker_pg_minio/catalog_concurrency.rs": {"rust", "paid_e2e"},
    "crates/web/tests/drop_04d_worker_pg_minio/catalog_import.rs": {"rust", "paid_e2e"},
    "crates/web/tests/drop_04d_worker_pg_minio/catalog_formats.rs": {"rust", "paid_e2e"},
    "crates/web/tests/drop_04d_worker_pg_minio/catalog_provider.rs": {"rust", "paid_e2e"},
    "crates/books/tests/free_import_transport_pg.rs": {"rust", "paid_e2e"},
    "tools/drop_04d_worker_ci.sh": {"paid_e2e"},
    "tools/paid_grant_webcrypto_e2e.mjs": {"paid_e2e", "purchased_recovery"},
    "tools/checkout_http_pg_smoke.py": {"postgres"},
    "tools/tor_pg_restart_smoke.sh": {"postgres"},
    "tools/tor_pg_backup_restore_smoke.sh": {"postgres"},
    "tools/stage_recovery_ci_release.py": {"postgres"},
    "tools/s061_cutover_pg_smoke.py": {"postgres"},
    "tools/s061_session_continuity.py": {"postgres"},
    "tools/tor_recovery_auth.py": {"postgres"},
    "tools/tor_dr_archive_crypto.cjs": {"backup_recovery", "purchased_recovery"},
    "tools/tor_dr_s3_backup_smoke.sh": {"backup_recovery"},
    "tools/drop07_pack_restore_ci.sh": {"backup_recovery"},
    "crates/web/tests/fnd05_restored_free_rights_pg_s3.rs": {"rust", "backup_recovery"},
    "crates/web/tests/fnd05_restored_cover_pg_s3.rs": {"rust", "backup_recovery"},
    "tools/tor_s334_paid_restore_smoke.sh": {"purchased_recovery"},
    "tools/i11_s334_paid_recovery_facts.sql": {"purchased_recovery"},
}

# Explicit PG integration test targets currently executed by the mandatory
# postgres-runtime job (and the full Rust workspace baseline). A test-only PR
# must run both suites, not all other infrastructure/browser suites.
# NEVER add production src or unknown tests here; test_ci_workflow_wiring.py
# verifies every target is directly invoked in both PG workflows and no other
# specialized job. Changes to this authority map itself always use full CI.
POSTGRES_RUNTIME_ONLY_TEST_FILES = frozenset({
    "crates/migrations/tests/e08_installed_upgrade_pg.rs",
    "crates/traffic_behavior/tests/ril_rollups_pg.rs",
    "crates/traffic_behavior/tests/ril_costs_pg.rs",
    "crates/traffic_behavior/tests/ril_sql_costs_pg.rs",
    "crates/web/tests/ril_sqlx_http_pg.rs",
    "crates/search/tests/f04_rising_pg.rs",
    "crates/storage/tests/keyring_rotation_pg.rs",
    "crates/storage/tests/admin_s3_step_up_pg.rs",
    "crates/storage/tests/storage_gc_pg.rs",
    "crates/storage/tests/storage_reconciliation_pg.rs",
    "crates/storage/tests/storage_paid_grant_pg.rs",
    "crates/storage/tests/storage_paid_asset_pg.rs",
    "crates/ingest/tests/outbox_pg.rs",
    "crates/web/tests/admin_jobs_http_pg.rs",
    "crates/web/tests/cover_worker_pg.rs",
    "crates/books/tests/postgres_catalog.rs",
    "crates/books/tests/shadow_age_visibility_pg.rs",
    "crates/search/tests/actor_catalog_age_pg.rs",
    "crates/books/tests/authoring_pg.rs",
    "crates/books/tests/book_lifecycle_pg.rs",
    "crates/books/tests/chapter_file_import_pg.rs",
    "crates/books/tests/book_members_pg.rs",
    "crates/books/tests/book_related_pg.rs",
    "crates/web/tests/public_related_http_pg.rs",
    "crates/books/tests/title_suggestions_pg.rs",
    "crates/books/tests/revenue_shares_pg.rs",
    "crates/web/tests/s020_age_editor_http_pg.rs",
    "crates/web/tests/s020_age_editor_browser_pg.rs",
    "crates/books/tests/seo_description_pg.rs",
    "crates/books/tests/free_immediate_publish_pg.rs",
    "crates/books/tests/free_published_edit_pg.rs",
    "crates/books/tests/chapter_release_pg.rs",
    "crates/books/tests/scheduled_release_pg.rs",
    "crates/books/tests/book_delayed_schedule_pg.rs",
    "crates/books/tests/book_slot_occurrences_pg.rs",
    "crates/books/tests/book_slot_frontier_pg.rs",
    "crates/books/tests/book_slot_release_pg.rs",
    "crates/books/tests/book_slot_paid_release_pg.rs",
    "crates/web/tests/scheduled_release_http_pg.rs",
    "crates/books/tests/paid_storage_pg.rs",
    "crates/books/tests/paid_published_edit_pg.rs",
    "crates/books/tests/paid_assets_pg.rs",
    "crates/reading/tests/postgres_reading.rs",
    "crates/reading/tests/age_tier_reader_pg.rs",
    "crates/reading/tests/seo_public_book_pg.rs",
    "crates/reading/tests/progress_postgres.rs",
    "crates/reading/tests/age_tier_progress_pg.rs",
    "crates/reading/tests/slices_pg.rs",
    "crates/reading/tests/completion_pg.rs",
    "crates/reading/tests/chapter_thanks_pg.rs",
    "crates/reading/tests/book_stats_pg.rs",
    "crates/reading/tests/continuation_demand_pg.rs",
    "crates/reading/tests/follow_updates_pg.rs",
    "crates/web/tests/continuation_demand_http_pg.rs",
    "crates/reading/tests/paid_completion_pg.rs",
    "crates/reading/tests/paid_tier_entitlement_pg.rs",
    "crates/reading/tests/library_postgres.rs",
    "crates/reading/tests/library_age_pg.rs",
    "crates/reading/tests/library_saved_free_pg.rs",
    "crates/web/tests/c08_saved_free_http_pg.rs",
    "crates/web/tests/c08_pending_library_http_pg.rs",
    "crates/web/tests/book_follow_http_pg.rs",
    "crates/web/tests/chapter_file_import_http_pg.rs",
    "crates/web/tests/auth_postgres.rs",
    "crates/recommendations/tests/book_stars_pg.rs",
    "crates/recommendations/tests/completion_consumer_pg.rs",
    "crates/recommendations/tests/achievements_pg.rs",
    "crates/discussions/tests/text_issues_pg.rs",
    "crates/commerce/tests/slices_pg.rs",
    "crates/commerce/tests/batch_checkout_pg.rs",
    "crates/commerce/tests/reader_follow_links_pg.rs",
    "crates/commerce/tests/layers_pg.rs",
    "crates/web/tests/layer_picker_http_pg.rs",
    "crates/web/tests/layer_checkout_http_pg.rs",
    "crates/web/tests/layer_storefront_http_pg.rs",
    "crates/commerce/tests/direct_swap_pg.rs",
    "crates/commerce/tests/d08_finance_pg.rs",
    "crates/web/tests/postgres_http.rs",
    "crates/web/tests/direct_swap_browser_http_pg.rs",
    "crates/web/tests/direct_refund_browser_http_pg.rs",
    "crates/web/tests/free_save_browser_pg.rs",
    "crates/web/tests/book_stars_http_pg.rs",
    "crates/web/tests/chapter_thanks_http_pg.rs",
    "crates/web/tests/book_stats_http_pg.rs",
    "crates/web/tests/book_comments_http_pg.rs",
    "crates/web/tests/paid_grants_http_pg.rs",
    "crates/web/tests/ril_behavior_consent_pg.rs",
    "crates/web/tests/password_change_http_pg.rs",
    "crates/social/tests/chapter_release_notifications_pg.rs",
    "crates/social/tests/book_collections_pg.rs",
    "crates/web/tests/s009_collections_http_pg.rs",
    "crates/web/tests/mail_http_pg.rs",
    "crates/accounts/tests/access_audit_pg.rs",
    "crates/accounts/tests/auth_observation_pg.rs",
    "crates/accounts/tests/credentials_pg.rs",
    "crates/accounts/tests/slices_pg.rs",
    "crates/web/tests/moderation_books_pg.rs",
    "crates/web/tests/account_settings_http_pg.rs",
    "crates/reading/tests/notification_preferences_pg.rs",
    "crates/web/tests/account_access_audit_pg.rs",
    "crates/web/tests/account_sessions_http_pg.rs",
})
TEST_SUITES.update({path: {"rust", "postgres"} for path in POSTGRES_RUNTIME_ONLY_TEST_FILES})

# Exact 36 analytics targets assigned to the isolated lane, never skipped.
READING_ANALYTICS_TEST_FILES = frozenset({
    "crates/ads/tests/editorial_pg.rs",
    "crates/reading/tests/audience_book_returns_pg.rs",
    "crates/reading/tests/audience_closed_pg.rs",
    "crates/reading/tests/audience_group_returns_pg.rs",
    "crates/reading/tests/audience_pg.rs",
    "crates/reading/tests/audience_returns_pg.rs",
    "crates/reading/tests/collection_retirement_pg.rs",
    "crates/reading/tests/flow_capture_pg.rs",
    "crates/recommendations/tests/audience_books_pg.rs",
    "crates/recommendations/tests/audience_groups_pg.rs",
    "crates/recommendations/tests/audience_sources_pg.rs",
    "crates/recommendations/tests/exposure_health_pg.rs",
    "crates/recommendations/tests/exposure_pg.rs",
    "crates/recommendations/tests/flow_funnel_pg.rs",
    "crates/recommendations/tests/flow_genres_pg.rs",
    "crates/recommendations/tests/flow_signals_pg.rs",
    "crates/recommendations/tests/flow_visits_pg.rs",
    "crates/search/tests/public_pages_pg.rs",
    "crates/search/tests/seo_pg.rs",
    "crates/traffic_behavior/tests/flow_audience_pg.rs",
    "crates/web/tests/audience_book_returns_http_pg.rs",
    "crates/web/tests/audience_books_http_pg.rs",
    "crates/web/tests/audience_group_returns_http_pg.rs",
    "crates/web/tests/audience_groups_http_pg.rs",
    "crates/web/tests/audience_hours_http_pg.rs",
    "crates/web/tests/audience_http_pg.rs",
    "crates/web/tests/audience_returns_http_pg.rs",
    "crates/web/tests/audience_sources_http_pg.rs",
    "crates/web/tests/editorial_http_pg.rs",
    "crates/web/tests/exposure_http_pg.rs",
    "crates/web/tests/exposure_report_http_pg.rs",
    "crates/web/tests/flow_funnel_http_pg.rs",
    "crates/web/tests/flow_signals_http_pg.rs",
    "crates/web/tests/flow_visits_http_pg.rs",
    "crates/web/tests/recommendation_share_admin_pg.rs",
    "crates/web/tests/recommendations_admin_policy_http_pg.rs",
})
TEST_SUITES.update({path: {"rust", "reading_analytics"} for path in READING_ANALYTICS_TEST_FILES})
TEST_SUITES["crates/web/tests/support/audience_return_dates.rs"] = {"rust", "reading_analytics"}
TEST_SUITES["crates/web/tests/support/audience_http_fixture.rs"] = {"rust", "reading_analytics"}
# REUSE-07A: both FLOW entry points consume these exact shared test sources.
for path in (
    "crates/web/tests/support/flow_http_fixture.rs",
    "crates/web/tests/support/flow_paid_scenario.rs",
    "crates/web/tests/flow_funnel_http_pg/paid.rs",
    "crates/web/tests/flow_visits_http_pg/paid.rs",
):
    TEST_SUITES[path] = {"rust", "reading_analytics"}

# Only prose in these locations is cheap. Contracts/fixtures/configuration are not.
PROSE_FILES = {"README.md", "AGENTS.md", "docs/development.md"}
PROSE_PREFIXES = ("docs/research/", "docs/ci/")


# I-07/I-09: exact-path tools executed ONLY by Repository rules.
# Verified against all 18 CI workflows on 2026-10-29: CI metrics is a
# read-only Actions reporting script; its tests run in rules.yml architecture.
# Do not broaden to other tools/architecture tests. Every push to main still
# runs the complete configured integration pack.
RULES_ONLY_FILES = frozenset({
    "tools/ci_metrics.py",
    "tests/architecture/test_ci_metrics.py",
})


def workflow_gate(suite):
    """A failed/missing planner runs the suite; cancellation can still stop it."""
    return (
        "${{ !cancelled() && (needs.select.result != 'success' || "
        f"fromJSON(needs.select.outputs.suites || '{{\"{suite}\":true}}').{suite}) "
        "}}"
    )
