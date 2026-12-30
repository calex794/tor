"""BR-060: require the real PostgreSQL/Chromium archive regression in CI."""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]


class Br060ArchiveBrowserTests(unittest.TestCase):
    def test_real_browser_journey_is_a_required_reader_browser_step(self):
        workflow = (ROOT / ".github/workflows/tor-integration.yml").read_text()
        script = "tools/br060_archive_browser_pg.cjs"
        self.assertIn("node --check " + script, workflow)
        self.assertIn(
            'TOR_READER_SHOTS="$RUNNER_TEMP/reader-shots" ci_timed_browser ' + script,
            workflow,
        )
        self.assertEqual(workflow.count("ci_timed_browser " + script + "\n"), 1)
        self.assertIn('if node "$scenario" "$@"; then', workflow)
        self.assertIn('return "$result"', workflow)

    def test_disposable_sql_and_real_http_cannot_be_replaced_by_mocks(self):
        code = (ROOT / "tools/br060_archive_browser_pg.cjs").read_text()
        for requirement in (
            "process.env.GITHUB_ACTIONS !== 'true'",
            "dbUrl.pathname !== '/tor_ci'",
            "dbUrl.username !== 'tor_app'",
            "execFileSync('psql'",
            "await approveRegistration(owner, reviewer, book)",
            "owner.goto(base + '/moderation/books/registrations')).status(), 403",
            "reviewer.goto(base + '/moderation/books/registrations')).status(), 200",
            "form.locator('input[name=confirmed][type=hidden]').inputValue(), 'yes'",
            "r.url() === reviewPath && r.request().method() === 'POST'",
            "name: 'Одобрить регистрацию', exact: true",
            "viewing the queue must not approve or publish",
            "assert.equal(decision.status(), 303",
            "require('./browser_auth_fixture.cjs')",
            "await registerFixture(page, base, email, password)",
            "await loginFixture(page, base, email, password)",
            "owner.locator('[name=action]').inputValue(), 'start'",
            "moderation/books/deletions",
            "input[type=checkbox][name=confirmed][value=yes]",
            "confirmation.isChecked(), false",
            "confirmation.getAttribute('required')",
            "unchecked confirmation cannot finalize deletion",
            "await confirmation.check()",
            "response.url() === decisionUrl && response.request().method() === 'POST'",
            "name: 'Подтвердить удаление', exact: true",
            "decision='approve'",
            "owner request and moderator finalization must both be audited",
            "request_revision",
            "INSERT INTO account_roles",
            "book_ordinary_deletion_decisions",
            "independent moderation approval refused",
            "reader.waitForResponse(response =>",
            "response.request().method() === 'PUT'",
            "freeProgressRestored === '1'",
            "reader_chapter_completions",
            "await register(outsider,",
        ):
            with self.subTest(requirement=requirement):
                self.assertIn(requirement, code)
        auth = (ROOT / "tools/browser_auth_fixture.cjs").read_text()
        self.assertIn("page.waitForURL(base + '/me')", auth)
        self.assertIn("await page.goto(base + path)", auth)
        self.assertIn("form.getByRole('button', { name, exact: true }).click()", auth)
        self.assertNotIn(".route(", auth)
        self.assertNotIn("approvePendingBookForIsolatedCi", code)
        self.assertNotIn("INSERT INTO book_registration_decisions", code)
        self.assertNotIn(".route(", code, "network mocks are not an acceptance test")
        self.assertNotIn("route.fulfill(", code)
        self.assertNotIn("TEST_DATABASE_URL ||", code)
        self.assertNotIn("['complete', 'Окончательно удалить книгу']", code)
        self.assertNotIn("INSERT INTO book_ordinary_deletion_decisions", code)
        self.assertNotIn("UPDATE books SET lifecycle_status='ordinary_deleted'", code)


if __name__ == "__main__":
    unittest.main()
