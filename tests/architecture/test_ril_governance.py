"""RIL-08 CI-negative tests: guard removal must break a check, not just docs."""
from __future__ import annotations

import json
import re
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from check_ril_governance import check  # noqa: E402

INVENTORY = "docs/contracts/ril-route-guards-v1.json"


class RilGovernanceTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        for src in (ROOT / "crates").glob("*/src/**/*.rs"):
            self.copy(src)
        self.copy(ROOT / INVENTORY)

    def copy(self, src: Path):
        target = self.root / src.relative_to(ROOT)
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, target)

    def mutate(self, path: str, before: str, after: str, start: str = ""):
        target = self.root / path
        source = target.read_text(encoding="utf-8")
        if start:
            begin = source.index(start)
            prefix = source[:begin]
            source = source[begin:]
        else:
            prefix = ""
        self.assertIn(before, source)
        target.write_text(prefix + source.replace(before, after, 1), encoding="utf-8")

    def assert_detected(self, fragment: str):
        findings = check(self.root)
        self.assertTrue(any(fragment in finding for finding in findings), findings)

    def test_current_registration_and_guards_are_consistent(self):
        self.assertEqual([], check(self.root))

    def test_admin_reader_alias_requires_the_shared_view(self):
        self.mutate("crates/web/src/paid_grants_http/admin_reader.rs",
                    "match authorized_view(", "match unverified_view(")
        self.assert_detected("admin shell lacks sealed D entitlement or current-view delegation")

    def test_admin_reader_shared_view_requires_the_sealed_entitlement(self):
        self.mutate("crates/web/src/paid_grants_http/admin_reader.rs",
                    ".resolve_entitlement(actor, chapter_id, None)",
                    ".unverified_entitlement(actor, chapter_id, None)")
        self.assert_detected("admin shell lacks sealed D entitlement or current-view delegation")
        self.assert_detected("canonical admin mode lacks live A/D reader delegation")

    def test_admin_reader_shared_view_requires_current_metadata(self):
        self.mutate("crates/web/src/paid_grants_http/admin_reader.rs",
                    ".current_reader_view(actor, pinned, s3_origin.is_some())",
                    ".unverified_reader_view(actor, pinned, s3_origin.is_some())")
        self.assert_detected("canonical admin mode lacks live A/D reader delegation")

    def test_canonical_admin_reader_requires_live_role(self):
        self.mutate("crates/web/src/public_reader_http.rs",
                    "actor.filter(|actor| actor.administrator)", "actor.filter(|_| true)")
        self.assert_detected("canonical admin mode lacks live A/D reader delegation")

    def test_canonical_admin_reader_requires_shared_view(self):
        self.mutate("crates/web/src/public_reader_http.rs",
                    "admin_reader::authorized_view(", "admin_reader::unverified_view(")
        self.assert_detected("canonical admin mode lacks live A/D reader delegation")

    def test_panda_admin_web_requires_role(self):
        self.mutate("crates/web/src/auth/admin_panda_test.rs", "!actor.administrator", "false")
        self.assert_detected("Panda Admin test requires live role")

    def test_panda_admin_web_requires_csrf(self):
        self.mutate("crates/web/src/auth/admin_panda_test.rs",
                    "state.cookies.valid_csrf(&headers, &form.csrf_token)", "true")
        self.assert_detected("Panda Admin test requires live role")

    def test_panda_admin_web_requires_exact_configured_recipient(self):
        self.mutate("crates/ingest/src/repositories/panda_admin_test.rs",
                    "c.chat_id=$3 AND c.telegram_user_id=$3", "TRUE")
        self.assert_detected("Panda Admin test requires live role")

    def test_seo_rollout_requires_a_live_admin(self):
        self.mutate("crates/web/src/auth/admin_seo.rs", "!actor.administrator", "false")
        self.assert_detected("S060 requires administrator")

    def test_seo_rollout_requires_a_revision_and_audit(self):
        self.mutate("crates/search/src/repositories/seo_rollout.rs",
                    "INSERT INTO seo_chapter_rollout_audit", "SELECT")
        self.assert_detected("S060 requires administrator")

    def test_seo_rollout_cannot_skip_csrf(self):
        self.mutate("crates/web/src/auth/admin_seo.rs",
                    "state.cookies.valid_csrf(&headers, csrf)", "true")
        self.assert_detected("missing Origin+CSRF rejection")

    def test_library_preferences_require_actor_bound_call(self):
        self.mutate("crates/web/src/auth/library_actions.rs",
                    ".set_shelf_preference(actor, &digest, book_id, preference)",
                    ".set_shelf_preference(1, &digest, book_id, preference)")
        self.assert_detected("POST /me/library/{id}/preferences [library_actions::browser_preferences]: missing actor-bound scoped repository call")

    def test_library_favorite_requires_actor_bound_call(self):
        self.mutate("crates/web/src/auth/library_actions.rs",
                    ".set_shelf_favorite(actor, &digest, book_id, favorite)",
                    ".set_shelf_favorite(1, &digest, book_id, favorite)")
        self.assert_detected("POST /me/library/{id}/preferences [library_actions::browser_preferences]: missing actor-bound scoped repository call")

    def test_library_favorite_cannot_overwrite_reading_state(self):
        self.mutate("crates/reading/src/repositories/library/shelf.rs",
                    "ELSE li.reading_state END", "ELSE NULL END",
                    start="async fn set_shelf_fields(")
        self.assert_detected("POST /me/library/{id}/preferences [library_actions::browser_preferences]: missing actor-bound scoped repository call")

    def test_library_favorite_requires_session_bound_delegate(self):
        self.mutate("crates/reading/src/repositories/library/shelf.rs",
                    "session_digest,\n            book_id,",
                    "&[0; 32],\n            book_id,",
                    start="pub async fn set_shelf_favorite(")
        self.assert_detected("POST /me/library/{id}/preferences [library_actions::browser_preferences]: missing actor-bound scoped repository call")

    def test_library_preferences_require_live_session(self):
        self.mutate("crates/reading/src/repositories/library/shelf.rs",
                    "sess.revoked_at IS NULL", "TRUE",
                    start="async fn set_shelf_fields(")
        self.assert_detected("POST /me/library/{id}/preferences [library_actions::browser_preferences]: missing actor-bound scoped repository call")

    def test_library_preferences_require_eligibility(self):
        self.mutate("crates/reading/src/repositories/library/shelf.rs",
                    "shelf_eligibility!()", '"AND TRUE"',
                    start="async fn set_shelf_fields(")
        self.assert_detected("POST /me/library/{id}/preferences [library_actions::browser_preferences]: missing actor-bound scoped repository call")

    def test_refund_rejection_requires_live_role(self):
        self.mutate("crates/web/src/auth/admin_refund_review/rejection.rs",
                    "if !verified.administrator", "if false")
        self.assert_detected("S036 rejection lacks separate opt-in")

    def test_refund_rejection_requires_separate_proof(self):
        self.mutate("crates/web/src/auth/admin_refund_review/rejection.rs",
                    ".issue_administrator_refund_rejection_step_up(",
                    ".issue_administrator_refund_step_up(")
        self.assert_detected("S036 rejection lacks separate opt-in")

    def test_refund_rejection_requires_proof_consumption(self):
        self.mutate("crates/commerce/src/repositories/refund_decisions.rs",
                    "($8 OR step_up_used_at IS NULL)", "TRUE")
        self.assert_detected("S036 rejection lacks separate opt-in")

    def test_system_mail_admin_role_and_csrf_are_required(self):
        self.mutate(
            "crates/web/src/auth/admin_mail_cost/mod.rs",
            "if !actor.administrator",
            "if false",
        )
        self.assert_detected("system mail missing live role")

    def test_system_mail_post_cannot_skip_csrf(self):
        self.mutate(
            "crates/web/src/auth/admin_mail_cost/mod.rs",
            "if !valid_csrf(&state, &headers, &form.csrf_token)",
            "if false",
            start="async fn save(",
        )
        self.assert_detected("POST /odmen/system-mail [save]")

    def test_system_mail_reconciliation_cannot_skip_csrf(self):
        self.mutate(
            "crates/web/src/auth/admin_mail_cost/mod.rs",
            "if !valid_csrf(&state, &headers, &form.csrf_token)",
            "if false",
            start="async fn reconcile(",
        )
        self.assert_detected("POST /odmen/system-mail/reconcile [reconcile]")

    def test_system_mail_reconciliation_requires_stopped_budget(self):
        self.mutate(
            "crates/mail/src/repositories/cost/admin/reconciliation.rs",
            "snapshot.limits.enabled || snapshot.boundary_pause",
            "false",
        )
        self.assert_detected("POST /odmen/system-mail/reconcile [reconcile]")

    def test_postbox_profile_requires_password_step_up(self):
        self.mutate(
            "crates/web/src/auth/admin_mail_cost/mod.rs",
            ".issue_administrator_postbox_step_up(",
            ".skip_administrator_postbox_step_up(",
        )
        self.assert_detected("POST /odmen/system-mail/profile [save_profile]")

    def test_mail_activation_rejects_missing_confirmation_guards(self):
        path = "crates/web/src/auth/admin_mail_cost/activation.rs"
        target = self.root / path
        original = target.read_text(encoding="utf-8")
        for before, after in (
            ("!valid_csrf(&state, &headers, &form.csrf_token)", "false"),
            (".precheck_review(", ".skip_precheck("),
            ("scope_for(&launch, &control, &digest, form.mode)", "unchecked_scope(&launch, &control, &digest, form.mode)"),
            ("control.run_operator_test(&active, actor, &digest)", "unchecked_send(&active, actor, &digest)"),
            ("verify_password_for_step_up(&password, &hash)", "unchecked_password(&password, &hash)"),
            ("profile::probe_candidate(&master, &candidate)", "profile::skip_probe(&master, &candidate)"),
            (".issue_administrator_mail_activation_step_up(", ".unchecked_step_up("),
            (".admin_check_dispatch_delivery(", ".unchecked_delivery("),
            (".admin_activate_with_delivery(", ".unchecked_activate("),
            (".complete_activation(intent, &active)", ".unchecked_activation(intent, &active)"),
        ):
            with self.subTest(before=before):
                try:
                    self.mutate(path, before, after, start="pub(super) async fn confirm(")
                    self.assert_detected("POST /odmen/system-mail/activation/confirm")
                finally:
                    target.write_text(original, encoding="utf-8")

    def test_mail_dispatch_requires_transactional_delivery_gate(self):
        for path, before, after in (
            (
                "crates/mail/src/repositories/launch/activation.rs",
                "!super::delivery::verified(&mut tx, actor, &current, code).await?",
                "false",
            ),
            (
                "crates/mail/src/repositories/launch/delivery.rs",
                "a.profile_digest=$3",
                "true",
            ),
            (
                "crates/mail/src/repositories/launch/delivery.rs",
                "m.status='accepted'",
                "true",
            ),
            (
                "crates/mail/src/repositories/launch/delivery.rs",
                "c.evidence_sha256<>a.evidence_sha256",
                "true",
            ),
            (
                "crates/mail/src/domain/quota/identity/mod.rs",
                "mac.verify_slice(&bytes[..]).is_ok()",
                "true",
            ),
        ):
            target = self.root / path
            original = target.read_text(encoding="utf-8")
            with self.subTest(path=path, before=before):
                try:
                    self.mutate(path, before, after)
                    self.assert_detected("POST /odmen/system-mail/activation/confirm")
                finally:
                    target.write_text(original, encoding="utf-8")

    def test_operator_mail_test_requires_exact_configured_recipient(self):
        self.mutate(
            "crates/mail/src/repositories/launch/operator_test.rs",
            "|| recipient != allowlisted_recipient",
            "|| false",
        )
        self.assert_detected("POST /odmen/system-mail/activation/review")
        self.assert_detected("POST /odmen/system-mail/activation/confirm")

    def test_operator_mail_test_cannot_skip_process_authorization(self):
        self.mutate(
            "crates/web/src/flow_runtime/mail.rs",
            ".authorize_operator_test(snapshot, actor, session)",
            ".unchecked_test(snapshot, actor, session)",
        )
        self.assert_detected("POST /odmen/system-mail/activation/confirm")

    def test_shared_postbox_probe_cannot_skip_authentication(self):
        self.mutate(
            "crates/web/src/auth/admin_mail_cost/profile.rs",
            ".probe(&credentials)", ".unchecked_probe(&credentials)",
        )
        self.assert_detected("POST /odmen/system-mail/probe [probe_profile]")
        self.assert_detected("POST /odmen/system-mail/activation/confirm")

    def test_postbox_probe_requires_exact_candidate_after_network(self):
        self.mutate(
            "crates/web/src/auth/admin_mail_cost/mod.rs",
            "admin_confirm_probe(&digest, &candidate)",
            "skip_confirm_probe(&digest, &candidate)",
        )
        self.assert_detected("POST /odmen/system-mail/probe [probe_profile]")

    def test_postbox_relay_must_verify_actual_mac(self):
        self.mutate(
            "crates/mail/src/domain/postbox/relay.rs",
            "mac.verify_slice(&provided)",
            "mac.skip_verification(&provided)",
        )
        self.assert_detected("Postbox relay missing signature")

    def test_system_mail_repository_requires_live_role_lock(self):
        self.mutate(
            "crates/mail/src/repositories/cost/admin.rs",
            "FOR SHARE OF s,u,r",
            "FOR SHARE OF s",
        )
        self.assert_detected("system mail missing live role")

    def test_registration_automatic_mode_cannot_skip_owner_session(self):
        self.mutate(
            "crates/web/src/auth/email_confirmation.rs",
            "if form.mode == ConfirmationMode::Automatic && actor.is_none()",
            "if false",
        )
        self.assert_detected("email confirmation missing automatic-owner")

    def test_registration_resend_cannot_skip_rate_limit(self):
        self.mutate(
            "crates/web/src/auth/email_confirmation.rs",
            '"email-confirm-resend"',
            '"unreviewed-action"',
        )
        self.assert_detected("email resend missing authenticated bounded source gate")

    def test_registration_resend_cannot_skip_verified_state(self):
        self.mutate(
            "crates/web/src/auth/email_confirmation.rs",
            "Ok(Some(RegistrationEmailState::Verified))",
            "Ok(Some(RegistrationEmailState::CodeActive))",
        )
        self.assert_detected("email resend missing authenticated bounded source gate")

    def test_registration_manual_mode_cannot_skip_explicit_mode(self):
        self.mutate(
            "crates/web/src/auth/email_confirmation.rs",
            "if form.mode != ConfirmationMode::Manual",
            "if false",
        )
        self.assert_detected("email confirmation missing automatic-owner")

    def test_registration_manual_mode_cannot_skip_rate_limit(self):
        self.mutate(
            "crates/web/src/auth/login_limiter.rs",
            ".permit_auth_attempt(&key, 300, 600)",
            ".permit_auth_attempt(&key, 30000, 600)",
        )
        self.assert_detected("email confirmation missing bounded anonymous rate limit")

    def test_s018_email_proof_routes_require_actor_scope_and_csrf(self):
        self.mutate(
            "crates/web/src/auth/notification_settings.rs",
            ".confirm_opt_in(actor, &digest)",
            ".confirm_opt_in(0, &digest)",
        )
        self.assert_detected("/me/notification-email/confirm")

    def test_s018_email_proof_request_cannot_skip_csrf(self):
        # Disable only this handler's Origin call; unrelated routes must not
        # camouflage missing request authorization.
        self.mutate(
            "crates/web/src/auth/notification_settings.rs",
            "state.cookies.same_origin(&headers)",
            "state.cookies.unchecked_origin(&headers)",
            start="pub(super) async fn request_email_proof(",
        )
        self.assert_detected("/me/notification-email/request")

    def test_audience_rejects_removed_administrator_check(self):
        self.mutate("crates/web/src/auth/audience_http.rs", "!actor.administrator", "false")
        self.assert_detected("missing independent administrator role guard")

    def test_audience_cannot_downgrade_to_a_normal_session(self):
        path = self.root / INVENTORY
        original = path.read_text(encoding="utf-8")
        for route in ("/odmen/audience", "/odmen/audience/books", "/odmen/audience/groups",
                      "/odmen/audience/returns", "/odmen/audience/visits", "/odmen/audience/funnel"):
            with self.subTest(route=route):
                inventory = json.loads(original)
                row = next(row for row in inventory["routes"] if row["template"] == route)
                row["policy"] = "session"
                path.write_text(json.dumps(inventory), encoding="utf-8")
                self.assert_detected("FLOW audience must remain administrator-only")

    def test_audience_visits_cannot_ignore_authorization_failure(self):
        self.mutate(
            "crates/web/src/auth/audience_http/visits.rs",
            "Ok(Err(status)) => return secure(status)", "Ok(Err(_)) => {}",
        )
        self.assert_detected("FLOW visits must reject failed authorization before reading")

    def test_audience_visits_cannot_ignore_authorization_timeout(self):
        self.mutate(
            "crates/web/src/auth/audience_http/visits.rs",
            "Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE)", "Err(_) => {}",
        )
        self.assert_detected("FLOW visits must reject failed authorization before reading")

    def test_audience_funnel_cannot_skip_live_parent_authorization(self):
        self.mutate(
            "crates/web/src/auth/audience_http/funnel.rs",
            "administrator(&state, &headers)", "unverified_administrator(&state, &headers)",
        )
        self.assert_detected("FLOW funnel must keep its secure report behind live authorization and one deadline")

    def test_audience_funnel_cannot_ignore_authorization_failure_or_timeout(self):
        path = self.root / "crates/web/src/auth/audience_http/funnel.rs"
        original = path.read_text(encoding="utf-8")
        for before, after in (
            ("Ok(Err(status)) => return secure(status)", "Ok(Err(_)) => {}"),
            ("Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE)", "Err(_) => {}"),
        ):
            with self.subTest(before=before):
                self.assertIn(before, original)
                path.write_text(original.replace(before, after, 1), encoding="utf-8")
                self.assert_detected("FLOW funnel must keep its secure report behind live authorization and one deadline")

    def test_audience_funnel_cannot_read_without_shared_deadline(self):
        self.mutate(
            "crates/web/src/auth/audience_http/funnel.rs",
            "timeout_at(deadline, state.funnel.report(days)).await",
            "state.funnel.report(days).await",
        )
        self.assert_detected("FLOW funnel must keep its secure report behind live authorization and one deadline")

    def test_audience_funnel_cannot_restart_shared_deadline(self):
        self.mutate(
            "crates/web/src/auth/audience_http/funnel.rs",
            "    let report = match timeout_at(deadline, state.funnel.report(days)).await {",
            "    let deadline = Instant::now() + Duration::from_millis(950);\n"
            "    let report = match timeout_at(deadline, state.funnel.report(days)).await {",
        )
        self.assert_detected("FLOW funnel must keep its secure report behind live authorization and one deadline")

    def test_audience_funnel_cannot_conditionally_authorize(self):
        self.mutate(
            "crates/web/src/auth/audience_http/funnel.rs",
            "    match timeout_at(deadline, administrator(&state, &headers)).await {",
            "    if headers.contains_key(\"x-require-auth\") {\n"
            "    match timeout_at(deadline, administrator(&state, &headers)).await {",
        )
        self.mutate(
            "crates/web/src/auth/audience_http/funnel.rs",
            "    }\n    let days = match query",
            "    }\n    }\n    let days = match query",
        )
        self.assert_detected("FLOW funnel must keep its secure report behind live authorization and one deadline")

    def test_audience_funnel_cannot_return_unsecured_report(self):
        self.mutate(
            "crates/web/src/auth/audience_http/funnel.rs",
            "    secure((", "    public_response((",
        )
        self.assert_detected("FLOW funnel must keep its secure report behind live authorization and one deadline")

    def test_audience_funnel_cannot_return_unsecured_invalid_query(self):
        self.mutate(
            "crates/web/src/auth/audience_http/funnel.rs",
            "Err(status) => return secure(status)", "Err(status) => return public_response(status)",
        )
        self.assert_detected("FLOW funnel must keep its secure report behind live authorization and one deadline")

    def test_retired_flow_consent_cannot_write_for_any_actor(self):
        self.mutate(
            "crates/web/src/recommendation_http/pages.rs",
            "    api::retired()\n}",
            '    let _ = state.store.set_flow_consent(0, true, 0, "test").await;\n'
            '    api::retired()\n}',
            start="pub(super) async fn consent(",
        )
        self.assert_detected("retired collection route must terminate in private 410 without analytics work")

    def test_canonical_reading_cannot_skip_live_authority(self):
        self.mutate("crates/web/src/auth/audience_http/canonical.rs",
                    "administrator(&state, &headers)", "unverified(&state, &headers)")
        self.assert_detected("FLOW canonical must reject failed authorization before reading")

    def test_canonical_reading_cannot_ignore_authority_failure(self):
        self.mutate("crates/web/src/auth/audience_http/canonical.rs",
                    "Ok(Err(status)) => return secure(status)", "Ok(Err(_)) => {}")
        self.assert_detected("FLOW canonical must reject failed authorization before reading")

    def test_audience_books_cannot_skip_parent_authorization(self):
        self.mutate(
            "crates/web/src/auth/audience_http/books.rs",
            "administrator(&state, &headers)", "unverified_administrator(&state, &headers)",
        )
        self.assert_detected("FLOW books must reject failed authorization before reading")

    def test_audience_books_cannot_ignore_authorization_failure(self):
        self.mutate(
            "crates/web/src/auth/audience_http/books.rs",
            "Ok(Err(status)) => return secure(status)", "Ok(Err(_)) => {}",
        )
        self.assert_detected("FLOW books must reject failed authorization before reading")

    def test_audience_books_checks_the_live_parent_role_guard(self):
        self.mutate("crates/web/src/auth/audience_http.rs", "!actor.administrator", "false")
        findings = check(self.root)
        self.assertTrue(any(
            "/odmen/audience/books" in finding
            and "missing independent administrator role guard" in finding
            for finding in findings
        ), findings)

    def test_audience_groups_cannot_skip_parent_authorization(self):
        self.mutate(
            "crates/web/src/auth/audience_http/groups.rs",
            "administrator(&state, &headers)", "unverified_administrator(&state, &headers)",
        )
        self.assert_detected("FLOW groups must reject failed authorization before reading")

    def test_audience_groups_cannot_ignore_authorization_failure(self):
        self.mutate(
            "crates/web/src/auth/audience_http/groups.rs",
            "Ok(Err(status)) => return secure(status)", "Ok(Err(_)) => {}",
        )
        self.assert_detected("FLOW groups must reject failed authorization before reading")

    def test_audience_groups_checks_the_live_parent_role_guard(self):
        self.mutate("crates/web/src/auth/audience_http.rs", "!actor.administrator", "false")
        findings = check(self.root)
        self.assertTrue(any(
            "/odmen/audience/groups" in finding
            and "missing independent administrator role guard" in finding
            for finding in findings
        ), findings)

    def test_audience_returns_cannot_skip_parent_authorization(self):
        self.mutate(
            "crates/web/src/auth/audience_http/returns.rs",
            "administrator(&state, &headers)", "unverified_administrator(&state, &headers)",
        )
        self.assert_detected("FLOW returns must reject failed authorization before reading")

    def test_audience_returns_cannot_ignore_authorization_failure(self):
        self.mutate(
            "crates/web/src/auth/audience_http/returns.rs",
            "Ok(Err(status)) => return secure(status)", "Ok(Err(_)) => {}",
        )
        self.assert_detected("FLOW returns must reject failed authorization before reading")

    def test_audience_returns_cannot_ignore_authorization_timeout(self):
        self.mutate(
            "crates/web/src/auth/audience_http/returns.rs",
            "Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE)", "Err(_) => {}",
        )
        self.assert_detected("FLOW returns must reject failed authorization before reading")

    def test_audience_returns_checks_the_live_parent_role_guard(self):
        self.mutate("crates/web/src/auth/audience_http.rs", "!actor.administrator", "false")
        findings = check(self.root)
        self.assertTrue(any(
            "/odmen/audience/returns" in finding
            and "missing independent administrator role guard" in finding
            for finding in findings
        ), findings)

    def test_audience_book_returns_cannot_read_before_authorization(self):
        path = "crates/web/src/auth/audience_http/returns.rs"
        guard = (
            "    match timeout_at(deadline, administrator(&state, &headers)).await {\n"
            "        Ok(Ok(())) => {}\n"
            "        Ok(Err(status)) => return secure(status),\n"
            "        Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE),\n"
            "    }\n"
        )
        global_read = (
            "    let report = match timeout_at(deadline, state.returns.returns_report(days)).await {"
        )
        self.mutate(path, guard, "")
        self.mutate(
            path, global_read, guard + global_read,
        )
        self.assert_detected(
            "FLOW returns must keep all three report reads behind live authorization and its deadline"
        )

    def test_audience_group_returns_cannot_read_before_authorization(self):
        path = "crates/web/src/auth/audience_http/returns.rs"
        guard = (
            "    match timeout_at(deadline, administrator(&state, &headers)).await {\n"
            "        Ok(Ok(())) => {}\n"
            "        Ok(Err(status)) => return secure(status),\n"
            "        Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE),\n"
            "    }\n"
        )
        # Keep the book and global reads guarded, but let a group return first.
        self.mutate(path, guard, "")
        self.mutate(
            path,
            "    if let Some(book) = query.book_id {",
            guard + "    if let Some(book) = query.book_id {",
        )
        self.assert_detected(
            "FLOW returns must keep all three report reads behind live authorization and its deadline"
        )

    def test_audience_returns_no_branch_can_drop_the_shared_timeout(self):
        path = "crates/web/src/auth/audience_http/returns.rs"
        target = self.root / path
        original = target.read_text(encoding="utf-8")
        for operation in (
            "returns_report(days)", "book_returns_report(book, days)",
            "group_book_returns_report(&group_query)",
        ):
            with self.subTest(operation=operation):
                target.write_text(original, encoding="utf-8")
                bounded = re.search(
                    rf"timeout_at\(\s*deadline,\s*state\.returns\."
                    rf"{re.escape(operation)}\s*,?\s*\)\s*\.await",
                    original,
                )
                self.assertIsNotNone(bounded, operation)
                self.mutate(
                    path,
                    bounded.group(0),
                    f"Ok::<_, tokio::time::error::Elapsed>(state.returns.{operation}.await)",
                )
                self.assert_detected(
                    "FLOW returns must keep all three report reads behind live authorization and its deadline"
                )

    def test_audience_book_returns_cannot_ignore_denied_authorization(self):
        self.mutate(
            "crates/web/src/auth/audience_http/returns.rs",
            "Ok(Err(status)) => return secure(status),",
            "Ok(Err(status)) if query.as_ref().is_ok_and(|Query(query)| query.book_id.is_none())"
            " => return secure(status),\n        Ok(Err(_)) => {},",
        )
        self.assert_detected(
            "FLOW returns must keep all three report reads behind live authorization and its deadline"
        )

    def test_audience_group_returns_cannot_ignore_denied_authorization(self):
        self.mutate(
            "crates/web/src/auth/audience_http/returns.rs",
            "Ok(Err(status)) => return secure(status),",
            "Ok(Err(status)) if query.as_ref().is_ok_and(|Query(query)| query.kind.is_none())"
            " => return secure(status),\n        Ok(Err(_)) => {},",
        )
        self.assert_detected(
            "FLOW returns must keep all three report reads behind live authorization and its deadline"
        )

    def test_audience_returns_cannot_restart_the_request_deadline_for_a_book(self):
        self.mutate(
            "crates/web/src/auth/audience_http/returns.rs",
            "if let Some(book) = query.book_id {",
            "if let Some(book) = query.book_id {\n"
            "        let deadline = Instant::now() + Duration::from_millis(950);",
        )
        self.assert_detected(
            "FLOW returns must keep all three report reads behind live authorization and its deadline"
        )

    def test_audience_returns_cannot_restart_the_request_deadline_for_a_group(self):
        self.mutate(
            "crates/web/src/auth/audience_http/returns.rs",
            "if let Some(group_query) = group_query {",
            "if let Some(group_query) = group_query {\n"
            "        let deadline = Instant::now() + Duration::from_millis(950);",
        )
        self.assert_detected(
            "FLOW returns must keep all three report reads behind live authorization and its deadline"
        )

    def test_admin_mail_cannot_read_with_unverified_digest(self):
        self.mutate(
            "crates/web/src/auth/admin_mail.rs",
            ".users(&digest, q, query.before, 50)",
            ".users(&[0; 32], q, query.before, 50)",
            start="pub(super) async fn index(",
        )
        self.assert_detected("missing session-bound audited admin mail repository call")

    def test_admin_mail_cannot_bypass_cookie_session(self):
        self.mutate(
            "crates/web/src/auth/admin_mail.rs",
            "let digest = match actor(&state, &headers).await",
            "let digest = match unverified_actor(&state, &headers).await",
            start="pub(super) async fn conversation(",
        )
        self.assert_detected("missing verified PG session guard")

    def test_support_close_requires_current_administrator_session(self):
        self.mutate(
            "crates/web/src/auth/support_admin.rs",
            "administrator(&state, &headers).await",
            "unverified_support(&state, &headers).await",
            start="pub(super) async fn close(",
        )
        self.assert_detected("missing live support administrator role guard")

    def test_support_reopen_cannot_skip_csrf(self):
        self.mutate(
            "crates/web/src/auth/support_admin.rs",
            "state.cookies.valid_csrf(&headers, &form.csrf_token)",
            "state.cookies.bypass_csrf(&headers, &form.csrf_token)",
            start="pub(super) async fn reopen(",
        )
        self.assert_detected("missing Origin+CSRF rejection")

    def test_layer_browser_form_must_charge_authenticated_actor(self):
        self.mutate(
            "crates/web/src/auth/layer_storefront.rs",
            "layer_checkout_api::charge(\n        &state,\n        actor,",
            "layer_checkout_api::charge(\n        &state,\n        7,",
            start="pub(super) async fn buy_form(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_team_publication_requires_actor_bound_owner(self):
        self.mutate(
            "crates/web/src/auth/teams/publication.rs",
            ".set_team_public(actor, &digest, team_id, public)",
            ".set_team_public(7, &digest, team_id, public)",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_team_publication_requires_book_owner(self):
        self.mutate(
            "crates/books/src/repositories/translation_team_publication.rs",
            "WHERE b.id=$2 AND b.owner_user_id=$1",
            "WHERE b.id=$2",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_layer_feedback_rejects_unbound_actor(self):
        self.mutate(
            "crates/web/src/auth/layer_storefront.rs",
            ".save_rating(actor, &digest, layer.get(), score)",
            ".save_rating(7, &digest, layer.get(), score)",
            start="pub(super) async fn feedback_form(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_layer_feedback_rejects_unbound_digest(self):
        self.mutate(
            "crates/web/src/auth/layer_storefront.rs",
            ".add_comment(actor, &digest, layer.get(), body, key)",
            ".add_comment(actor, &[0; 32], layer.get(), body, key)",
            start="pub(super) async fn feedback_form(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_layer_feedback_rejects_unscoped_moderation(self):
        self.mutate(
            "crates/commerce/src/repositories/layer_feedback.rs",
            "AND (author_user_id=$3 OR $3=$4)",
            "AND TRUE",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_layer_json_api_must_charge_authenticated_actor(self):
        self.mutate(
            "crates/web/src/auth/layer_checkout_api.rs",
            "match charge(\n        &state,\n        actor,",
            "match charge(\n        &state,\n        7,",
            start="pub(super) async fn buy(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_layer_shared_checkout_must_bind_wallet_and_authoritative_transaction(self):
        self.mutate(
            "crates/web/src/auth/layer_checkout_api.rs",
            "WalletId::new(actor.get())",
            "WalletId::new(7)",
            start="pub(super) async fn charge(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_unknown_route_requires_explicit_security_review(self):
        self.mutate(
            "crates/web/src/lib.rs",
            '.route("/catalog", get(catalog_http::catalog))',
            '.route("/catalog", get(catalog_http::catalog)).route("/internal/export", get(health))',
        )
        self.assert_detected("route without reviewed security policy")

    def test_swapped_handler_is_not_authorized_by_old_policy(self):
        self.mutate(
            "crates/web/src/auth.rs",
            '.route("/me/books/{id}", get(author_book_page::page))',
            '.route("/me/books/{id}", get(new_author_book))',
        )
        self.assert_detected("route without reviewed security policy")

    def test_session_guard_removal_fails(self):
        self.mutate(
            "crates/web/src/auth/author_book_page.rs",
            "session_user(&state, &headers)",
            "unverified_user(&state, &headers)",
            start="pub(super) async fn page(",
        )
        self.assert_detected("missing verified PG session guard")

    def test_book_create_return_must_remain_a_fixed_local_route(self):
        self.mutate(
            "crates/web/src/auth/book_registration_http.rs",
            'Redirect::to("/login?next=/me/books/new")',
            'Redirect::to("/login?next=//evil.example")',
            start="pub(super) async fn new_page(",
        )
        self.assert_detected("session failure does not explicitly deny/redirect")

    def test_private_reader_return_must_remain_a_fixed_local_route(self):
        self.mutate(
            "crates/web/src/auth/private_reader.rs",
            'format!("/login?next=/read/{id}")',
            'format!("/redirect?next=/read/{id}")',
            start="pub(super) async fn page(",
        )
        self.assert_detected("session failure does not explicitly deny/redirect")

    def test_private_reader_return_cannot_skip_the_login_redirect(self):
        self.mutate(
            "crates/web/src/auth/private_reader.rs",
            "return private_response(Redirect::to(&destination), &[])",
            'return private_response(Redirect::to("/other"), &[])',
            start="pub(super) async fn page(",
        )
        self.assert_detected("session failure does not explicitly deny/redirect")

    def test_library_return_must_remain_a_fixed_local_route(self):
        self.mutate(
            "crates/web/src/auth/library_page.rs",
            'Redirect::to("/login?next=/me/library")',
            'Redirect::to("/login?next=/odmen")',
            start="pub(super) async fn my_library(",
        )
        self.assert_detected("session failure does not explicitly deny/redirect")

    def test_library_return_cannot_skip_the_missing_session_redirect(self):
        self.mutate(
            "crates/web/src/auth/library_page.rs",
            'return private_response(Redirect::to("/login?next=/me/library"), &[])',
            'return private_response(StatusCode::OK, &[])',
            start="pub(super) async fn my_library(",
        )
        self.assert_detected("session failure does not explicitly deny/redirect")

    def test_legacy_workspace_redirect_requires_live_owner(self):
        self.mutate(
            "crates/web/src/auth/author_book_page.rs",
            "owner_book_view(actor, id, &digest)",
            "book_global(id, &digest)",
            start="pub(super) async fn page(",
        )
        self.assert_detected("missing actor-bound owner repository call")

    def test_owner_guard_removal_fails(self):
        self.mutate(
            "crates/web/src/author_chapter_http.rs",
            "owned_book(actor, id)",
            "book_global(id)",
            start="async fn publish_book(",
        )
        self.assert_detected("missing actor-bound owner repository call")

    def test_seo_description_scoped_guard_removal_fails(self):
        self.mutate(
            "crates/web/src/auth/book_description.rs",
            "update_book_description(actor, book_id, &form.description)",
            "update_book_description(book_id, &form.description)",
            start="pub(super) async fn save(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_seo_description_csrf_bypass_fails(self):
        self.mutate(
            "crates/web/src/auth/book_description.rs",
            "state.cookies.same_origin(&headers)",
            "state.cookies.same_origin_skip(&headers)",
            start="pub(super) async fn save(",
        )
        self.assert_detected("missing Origin+CSRF rejection")

    def test_scope_bound_repository_guard_removal_fails(self):
        self.mutate(
            "crates/web/src/auth/sync_actions.rs",
            "purchased_state(actor, purchase_id, chapter_id, version_id)",
            "purchased_state_global(purchase_id, chapter_id, version_id)",
            start="pub(super) async fn get_purchased(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_reader_saved_state_remains_actor_scoped(self):
        self.mutate(
            "crates/web/src/auth/private_reader.rs",
            "saved_state(actor, chapter_id, version_id)",
            "saved_state(chapter_id, version_id)",
            start="pub(super) async fn page(",
        )
        # Both reading-state calls must be actor-scoped; weakening just one
        # must never be interpreted as a successful policy test.
        self.mutate(
            "crates/web/src/auth/private_reader.rs",
            "free_state(actor, chapter_id)",
            "free_state(chapter_id)",
            start="pub(super) async fn page(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_continuation_demand_cannot_ignore_actor_scope(self):
        self.mutate(
            "crates/web/src/auth/continuation_demand.rs",
            "record_verified_continuation_for_session(actor, book, chapter_id, Some(&digest))",
            "record_verified_continuation_for_session(book, chapter_id, Some(&digest))",
            start="pub(super) async fn submit(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_complete_chapter_never_loses_authenticated_actor(self):
        self.mutate(
            "crates/web/src/auth/complete_chapter.rs",
            ".save_free_for_session(\n            actor,",
            ".save_free_for_session(\n            0,",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_current_free_mutations_require_live_session(self):
        for path, handler, route in (
            ("crates/web/src/auth.rs", "async fn save_place(", "POST /read/{id}/place"),
            ("crates/web/src/auth/complete_chapter.rs", "pub(super) async fn complete(", "POST /read/{id}/complete"),
            ("crates/web/src/auth/sync_actions.rs", "pub(super) async fn put_free(", "PUT /api/v1/me/progress/free"),
        ):
            target = self.root / path
            original = target.read_text(encoding="utf-8")
            with self.subTest(route=route):
                try:
                    # Replacing every occurrence after the handler start also
                    # removes the digest from the new mutation, not just its
                    # earlier display/metadata lookup.
                    begin = original.index(handler)
                    target.write_text(
                        original[:begin] + original[begin:].replace("Some(&digest)", "None"),
                        encoding="utf-8",
                    )
                    self.assert_detected(route)
                finally:
                    target.write_text(original, encoding="utf-8")

    def test_current_free_mutations_cannot_drop_session_row_lock(self):
        self.mutate(
            "crates/reading/src/repositories/free_session.rs",
            "expires_at>clock_timestamp() FOR SHARE",
            "expires_at>clock_timestamp()",
        )
        self.assert_detected("POST /read/{id}/complete")

    def test_csrf_rejection_removal_fails(self):
        self.mutate(
            "crates/web/src/auth.rs",
            "state.cookies.same_origin(&headers)",
            "state.cookies.same_origin_bypass(&headers)",
            start="async fn save_place(",
        )
        self.assert_detected("missing Origin+CSRF rejection")

    def test_shared_library_helper_csrf_removal_fails(self):
        self.mutate(
            "crates/web/src/auth/library_actions.rs",
            "state.cookies.same_origin(headers)",
            "state.cookies.same_origin_bypass(headers)",
            start="async fn write(",
        )
        self.assert_detected("missing Origin+CSRF rejection")

    def test_ranking_csrf_helper_removal_fails(self):
        self.mutate(
            "crates/web/src/auth/rankings.rs",
            "state.cookies.same_origin(headers)",
            "state.cookies.bypass_origin(headers)",
            start="fn csrf_valid(",
        )
        self.assert_detected("missing Origin+CSRF rejection")

    def test_ranking_actor_guard_removal_fails(self):
        self.mutate(
            "crates/web/src/auth/rankings.rs",
            "actor(&state, &headers).await",
            "unverified_actor(&state, &headers).await",
            start="pub(super) async fn api_state(",
        )
        self.assert_detected("missing verified PG session guard")

    def test_distributed_rate_limiter_removal_fails(self):
        self.mutate(
            "crates/web/src/auth/login_limiter.rs",
            "permit_auth_attempt(",
            "unlimited_auth_attempt(",
        )
        self.assert_detected("missing distributed authentication rate limit")

    def test_distributed_identity_rate_limiter_removal_fails(self):
        self.mutate(
            "crates/web/src/auth/login_limiter.rs",
            ".permit_auth_attempt(&identity_key, 8, 600)",
            ".unlimited_auth_attempt(&identity_key, 8, 600)",
        )
        self.assert_detected("missing distributed authentication rate limit")

    def test_distributed_identity_delegation_removal_fails(self):
        self.mutate(
            "crates/web/src/auth/login_limiter.rs",
            "limit_identity(state, action, email).await",
            "unlimited_identity(state, action, email).await",
        )
        self.assert_detected("missing distributed authentication rate limit")

    def test_policy_cannot_downgrade_private_route_to_public(self):
        path = self.root / INVENTORY
        data = json.loads(path.read_text(encoding="utf-8"))
        item = next(x for x in data["routes"]
                    if x["template"] == "/me" and x["method"] == "GET")
        item["policy"] = "public"
        path.write_text(json.dumps(data), encoding="utf-8")
        self.assert_detected("protected route downgraded to public/entry")

    def test_e12_team_queue_must_remain_scoped_not_session_only(self):
        target = self.root / INVENTORY
        data = json.loads(target.read_text(encoding="utf-8"))
        issue_queue = next(
            item for item in data["routes"]
            if item["template"] == "/me/books/{id}/issues"
            and item["method"] == "GET"
        )
        issue_queue["policy"] = "session"
        target.write_text(json.dumps(data), encoding="utf-8")
        self.assert_detected("E-12 team triage must remain actor-scoped")

    def test_e12_status_mutation_requires_actor_scoped_membership(self):
        self.mutate(
            "crates/web/src/auth/text_issues.rs",
            "            actor,\n            book_id,\n            issue_id,",
            "            book_id,\n            issue_id,",
            start="pub(super) async fn change_status(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_e12_status_mutation_still_requires_origin_and_csrf(self):
        self.mutate(
            "crates/web/src/auth/text_issues.rs",
            "state.cookies.same_origin(&headers)",
            "state.cookies.skip_origin(&headers)",
            start="pub(super) async fn change_status(",
        )
        self.assert_detected("missing Origin+CSRF rejection")

    def test_e12_paid_corrections_cannot_downgrade_to_session(self):
        path = self.root / INVENTORY
        data = json.loads(path.read_text(encoding="utf-8"))
        endpoint = next(
            route for route in data["routes"]
            if route["template"] == "/api/v1/reader/chapters/{chapter_id}/text-issues"
        )
        endpoint["policy"] = "session"
        path.write_text(json.dumps(data), encoding="utf-8")
        self.assert_detected("E-12 paid correction must remain actor-scoped")

    def test_e12_paid_corrections_must_bind_actor(self):
        self.mutate(
            "crates/web/src/paid_grants_http/text_issues.rs",
            "        .create_paid(\n            actor,",
            "        .create_paid(\n            1,",
            start="pub(super) async fn submit(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_e12_paid_corrections_require_origin_and_csrf(self):
        self.mutate(
            "crates/web/src/paid_grants_http/text_issues.rs",
            "state.cookies.same_origin(&headers)",
            "state.cookies.same_origin_bypass(&headers)",
            start="pub(super) async fn submit(",
        )
        self.assert_detected("missing Origin+CSRF rejection")

    def test_duplicate_reviewed_binding_fails(self):
        path = self.root / INVENTORY
        data = json.loads(path.read_text(encoding="utf-8"))
        data["routes"].append(dict(data["routes"][0]))
        path.write_text(json.dumps(data), encoding="utf-8")
        self.assert_detected("duplicate route-policy binding")


    def test_follow_write_requires_actor_bound_repository_call(self):
        self.mutate(
            "crates/web/src/auth/book_follow_actions.rs",
            "state.book_follows.follow(actor, book_id)",
            "state.book_follows.follow(book_id)",
            start="async fn write(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_unfollow_write_requires_actor_bound_repository_call(self):
        self.mutate(
            "crates/web/src/auth/book_follow_actions.rs",
            "state.book_follows.unfollow(actor, book_id)",
            "state.book_follows.unfollow(book_id)",
            start="async fn write(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_follow_write_requires_origin_and_csrf(self):
        self.mutate(
            "crates/web/src/auth/book_follow_actions.rs",
            "state.cookies.same_origin(headers)",
            "state.cookies.same_origin_bypass(headers)",
            start="async fn write(",
        )
        self.assert_detected("missing Origin+CSRF rejection")

    def test_release_read_state_requires_actor_bound_repository_call(self):
        self.mutate(
            "crates/web/src/auth/follow_read_state.rs",
            "state.follow_updates.set_read_state(actor, id, read)",
            "state.follow_updates.set_read_state(id, read)",
            start="pub(super) async fn submit(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_release_read_state_requires_origin_and_csrf(self):
        self.mutate(
            "crates/web/src/auth/follow_read_state.rs",
            "state.cookies.same_origin(&headers)",
            "state.cookies.unchecked_origin(&headers)",
            start="pub(super) async fn submit(",
        )
        self.assert_detected("missing Origin+CSRF rejection")


    def test_reset_request_cannot_lose_csrf_guard(self):
        self.mutate("crates/web/src/auth/password_reset.rs", ".valid_csrf(", ".ignored_csrf(", start="pub(super) async fn request(")
        self.assert_detected("missing Origin+CSRF rejection")

    def test_reset_confirmation_cannot_lose_rate_limit(self):
        self.mutate("crates/web/src/auth/password_reset.rs", "login_limiter::limit(", "removed_limiter(", start="pub(super) async fn confirm(")
        self.assert_detected("missing distributed recovery rate limit")

    def test_recovery_exception_is_restricted_to_two_reviewed_routes(self):
        target = self.root / INVENTORY
        data = json.loads(target.read_text())
        row = next(r for r in data["routes"] if r["template"] == "/api/v1/me" and r["method"] == "PATCH")
        row["policy"] = "recovery"
        target.write_text(json.dumps(data))
        self.assert_detected("recovery exception is not allowed here")
    def test_delivery_preferences_save_is_actor_scoped(self):
        self.mutate(
            "crates/web/src/auth/notification_settings.rs",
            ".set_delivery_preference(actor, mode)",
            ".set_delivery_preference(mode)",
            start="pub(super) async fn save(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_delivery_preferences_save_requires_origin_and_csrf(self):
        self.mutate(
            "crates/web/src/auth/notification_settings.rs",
            "state.cookies.same_origin(&headers)",
            "state.cookies.unchecked_origin(&headers)",
            start="pub(super) async fn save(",
        )
        self.assert_detected("missing Origin+CSRF rejection")


    def test_mail_block_cannot_lose_the_authenticated_actor(self):
        self.mutate(
            "crates/web/src/auth/mail.rs",
            ".set_block(actor, page.peer_id, form.blocked)",
            ".set_block(page.peer_id, form.blocked)",
            start="pub(super) async fn block(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_mail_csrf_guard_removal_is_detected(self):
        self.mutate(
            "crates/web/src/auth/mail.rs",
            "state.cookies.valid_csrf(headers, t)",
            "state.cookies.valid_csrf_skip(headers, t)",
            start="fn csrf(",
        )
        self.assert_detected("missing Origin+CSRF rejection")

    def test_notification_feed_requires_verified_actor_scope(self):
        self.mutate(
            "crates/web/src/auth/notifications.rs",
            "store.list_section(actor, query.before, 50, tab)",
            "store.list_section(1, query.before, 50, tab)",
            start="pub(super) async fn page(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_notification_tabs_require_section_filtered_repository(self):
        self.mutate(
            "crates/web/src/auth/notifications.rs",
            "store.list_section(actor, query.before, 50, tab)",
            "store.list(actor, query.before, 50)",
            start="pub(super) async fn page(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_s049_shared_session_gate_cannot_be_bypassed(self):
        path = "crates/web/src/auth/book_shares.rs"
        target = self.root / path
        original = target.read_text(encoding="utf-8")
        for before, after in (
            (".active_session_user(&digest)", ".unchecked_session_user(&digest)"),
            (".ok_or(StatusCode::UNAUTHORIZED)?;", ".unwrap_or_default();"),
            (".map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?", ".unwrap_or(None)"),
        ):
            with self.subTest(before=before):
                try:
                    self.mutate(path, before, after, start="async fn session_user(")
                    self.assert_detected("S049 must reject failed shared session gate")
                finally:
                    target.write_text(original, encoding="utf-8")

    def test_s049_shared_session_requires_live_import_and_denial(self):
        path = "crates/web/src/auth/book_free_comment_appeals.rs"
        target = self.root / path
        original = target.read_text(encoding="utf-8")
        for before, after in (
            ("page, session_user, status", "page, unchecked_session_user, status"),
            ("Err(error) => return deny(error),", "Err(_) => [0; 32],"),
            ("!s.cookies.same_origin(&headers)", "false"),
        ):
            with self.subTest(before=before):
                try:
                    self.mutate(path, before, after)
                    self.assert_detected("S049 must reject failed shared session gate")
                finally:
                    target.write_text(original, encoding="utf-8")

    def test_s049_admin_queue_presentation_import_is_independent_of_session(self):
        for name in ("free", "paid"):
            path = f"crates/web/src/auth/book_{name}_comment_reviews.rs"
            target = self.root / path
            original = target.read_text(encoding="utf-8")
            self.assertIn("use super::{deny, session_user, status, ShareState};", original)
            # Old and new presentation imports retain the same live helper.
            try:
                self.mutate(path, "deny, session_user, status",
                            "deny, page, session_user, status")
                self.assertEqual([], check(self.root))
            finally:
                target.write_text(original, encoding="utf-8")
            for before, after in (
                ("deny, session_user, status", "deny, unchecked_session_user, status"),
                ("deny, session_user, status", "deny, session_user as unchecked, status"),
                ("!s.cookies.same_origin(&headers)", "false"),
            ):
                with self.subTest(name=name, before=before, after=after):
                    try:
                        self.mutate(path, before, after)
                        self.assert_detected("S049 must reject failed shared session gate")
                    finally:
                        target.write_text(original, encoding="utf-8")

    def test_notification_preferences_save_is_actor_scoped(self):
        self.mutate(
            "crates/web/src/auth/notifications.rs",
            ".set_preferences(actor, &enabled_kinds)",
            ".set_preferences(1, &enabled_kinds)",
            start="pub(super) async fn save_preferences(",
        )
        self.assert_detected("missing actor-bound scoped repository call")

    def test_notification_preferences_save_requires_csrf(self):
        self.mutate(
            "crates/web/src/auth/notifications.rs",
            "if let Err(status) = csrf(",
            "if let Err(status) = unchecked_csrf(",
            start="pub(super) async fn save_preferences(",
        )
        self.assert_detected("missing Origin+CSRF rejection")

    def test_notification_read_requires_origin_and_csrf(self):
        self.mutate(
            "crates/web/src/auth/notifications.rs",
            "state.cookies.same_origin(headers)",
            "state.cookies.unchecked_origin(headers)",
            start="fn csrf(",
        )
        self.assert_detected("missing Origin+CSRF rejection")

    def test_paid_grant_cannot_skip_shared_gate(self):
        for filename in ("chapter_grants.rs", "asset_grants.rs"):
            with self.subTest(filename=filename):
                path = "crates/web/src/paid_grants_http/" + filename
                target = self.root / path
                original = target.read_text(encoding="utf-8")
                try:
                    self.mutate(path, "super::request_auth::authenticate_grant",
                                "super::request_auth::unchecked_grant")
                    self.assert_detected("paid grant must reject failed shared session/Origin/CSRF gate")
                finally:
                    target.write_text(original, encoding="utf-8")

    def test_paid_grant_cannot_ignore_shared_denial(self):
        self.mutate(
            "crates/web/src/paid_grants_http/asset_grants.rs",
            "Err(status) => return deny(status),",
            "Err(_) => (String::new(), 1),",
        )
        self.assert_detected("paid grant must reject failed shared session/Origin/CSRF gate")

    def test_paid_grant_shared_gate_retains_all_auth_checks(self):
        path = "crates/web/src/paid_grants_http/request_auth.rs"
        target = self.root / path
        original = target.read_text(encoding="utf-8")
        for before, after in (
            (".active_session_user(", ".unchecked_session_user("),
            ("Ok(None) => return Err(StatusCode::UNAUTHORIZED)", "Ok(None) => 1"),
            ("Err(_) => return Err(StatusCode::SERVICE_UNAVAILABLE)", "Err(_) => 1"),
            ("!= Some(state.cookies.origin.as_str())", "== Some(state.cookies.origin.as_str())"),
            ("!state.cookies.same_origin(headers)", "false"),
            ("state.cookies.valid_csrf(headers, csrf)", "true"),
        ):
            with self.subTest(before=before):
                try:
                    self.mutate(path, before, after)
                    self.assert_detected("paid grant must reject failed shared session/Origin/CSRF gate")
                finally:
                    target.write_text(original, encoding="utf-8")

    def test_admin_traffic_requires_live_role(self):
        self.mutate("crates/web/src/auth/admin_traffic.rs",
                    "if !actor.administrator", "if false")
        self.assert_detected("operator-only read-only traffic aggregates lack live guard")

    def test_admin_traffic_requires_forbidden_return(self):
        self.mutate("crates/web/src/auth/admin_traffic.rs",
                    "return deny(StatusCode::FORBIDDEN);", "let _ = deny(StatusCode::FORBIDDEN);")
        self.assert_detected("operator-only read-only traffic aggregates lack live guard")

    def test_admin_traffic_cannot_downgrade_to_session(self):
        path = self.root / INVENTORY
        data = json.loads(path.read_text(encoding="utf-8"))
        row = next(row for row in data["routes"]
                   if row["template"] == "/odmen/security/traffic")
        row["policy"] = "session"
        path.write_text(json.dumps(data), encoding="utf-8")
        self.assert_detected("operator-only read-only traffic aggregates lack live guard")

    def test_admin_overview_requires_live_initial_role(self):
        self.mutate(
            "crates/web/src/auth/admin_entry.rs",
            "if !verified.administrator", "if false",
        )
        self.assert_detected("missing independent administrator role guard")

    def test_admin_overview_requires_live_role_after_queue_counts(self):
        self.mutate(
            "crates/web/src/auth/admin_entry.rs",
            "Ok(Some(actor)) if actor.administrator => {}",
            "Ok(Some(_)) => {}",
        )
        self.assert_detected("missing independent administrator role guard")

    def test_admin_security_overview_requires_bounded_read_before_revalidation(self):
        self.mutate(
            "crates/web/src/auth/admin_entry.rs",
            "tokio::time::timeout(budget, super::admin_traffic::overview())",
            "super::admin_traffic::overview()",
        )
        self.assert_detected("missing independent administrator role guard")

    def test_package_cover_queue_requires_live_moderator_role(self):
        self.mutate(
            "crates/web/src/auth/package_covers.rs",
            "if !(actor.moderator || actor.administrator)", "if false",
        )
        self.assert_detected("moderator route lacks live A role guard")

    def test_admin_sessions_require_live_role(self):
        self.mutate(
            "crates/web/src/auth/admin_entry/sessions.rs",
            "if !actor.administrator", "if false",
        )
        self.assert_detected("admin sessions lack live authority")

    def test_admin_sessions_require_csrf_on_write(self):
        self.mutate(
            "crates/web/src/auth/admin_entry/sessions.rs",
            "state.cookies.valid_csrf(&headers, &form.csrf_token)", "true",
        )
        self.assert_detected("admin sessions lack live authority")

    def test_admin_session_revoke_requires_password_proof(self):
        self.mutate(
            "crates/web/src/auth/admin_entry/sessions.rs",
            "verify_password_for_step_up(&password, &hash)", "unchecked_proof(&password, &hash)",
        )
        self.assert_detected("admin sessions lack live authority")

    def test_admin_session_lookup_revalidates_database_role(self):
        self.mutate(
            "crates/accounts/src/repositories/admin_sessions.rs",
            "role.role='administrator'", "role.role='author'",
        )
        self.assert_detected("admin sessions lack live authority")

    def test_admin_session_mutation_requires_atomic_audit(self):
        self.mutate(
            "crates/accounts/src/repositories/admin_sessions.rs",
            "INSERT INTO account_admin_session_revocation_events", "SELECT 1",
        )
        self.assert_detected("admin sessions lack live authority")

    def test_s3_connection_requires_password_before_network(self):
        self.mutate(
            "crates/web/src/auth/admin_s3.rs",
            "verify_password_for_step_up(&password, &hash)", "unchecked_proof(&password, &hash)",
        )
        self.assert_detected("S3 connection missing live role")

    def test_s3_connection_requires_one_use_consumption(self):
        self.mutate(
            "crates/storage/src/repositories/admin_s3_profiles/step_up.rs",
            "step_up_used_at IS NULL", "TRUE",
        )
        self.assert_detected("S3 connection missing live role")

    def test_s3_connection_must_call_reviewed_proof_consumer(self):
        self.mutate(
            "crates/storage/src/repositories/admin_s3_profiles.rs",
            "let actor = step_up::consume(", "let actor = unchecked_consume(",
        )
        self.assert_detected("S3 connection missing live role")

    def test_s3_connection_consumer_requires_live_role(self):
        self.mutate(
            "crates/storage/src/repositories/admin_s3_profiles/step_up.rs",
            "r.role='administrator' AND r.is_active", "TRUE",
        )
        self.assert_detected("S3 connection missing live role")

    def test_s3_connection_must_bind_exact_save_scope(self):
        self.mutate(
            "crates/storage/src/repositories/admin_s3_profiles.rs",
            "S3_CONNECTION_STEP_UP_SCOPE,\n            1,", "\"wrong.scope\",\n            1,",
            start="pub async fn save_verified(",
        )
        self.assert_detected("S3 connection missing live role")

if __name__ == "__main__":
    unittest.main()
