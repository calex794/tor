"""I-07: verify cleanup against recorded GitHub response shapes without network."""
from contextlib import redirect_stderr, redirect_stdout
import io
import json
import os
from pathlib import Path
import sys
import unittest
from unittest.mock import MagicMock, Mock, mock_open, patch
from urllib.error import HTTPError

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import ci_closed_pr as ci


def pull(**changes):
    return dict({
        "number": 1974, "state": "closed",
        "created_at": "2026-12-19T04:33:52Z", "closed_at": "2026-12-19T12:42:37Z",
        "head": {"repo": {"id": 123}, "ref": "i/home", "sha": "a" * 40},
    }, **changes)


def run(**changes):
    return dict({
        "event": "pull_request", "repository": {"full_name": ci.REPOSITORY},
        "id": 11, "path": ".github/workflows/tor-integration.yml",
        "status": "queued", "conclusion": None, "run_attempt": 1,
        "head_branch": "i/home", "head_sha": "b" * 40, "pull_requests": [],
        "head_repository": {"id": 123, "owner": {"login": "calex794"}},
        "created_at": "2026-12-19T12:21:10Z",
    }, **changes)


class ClosedPRTests(unittest.TestCase):
    def setUp(self):
        quiet = redirect_stdout(io.StringIO())
        quiet.__enter__()
        self.addCleanup(quiet.__exit__, None, None, None)
        self.api = Mock()
        self.api.runs.return_value = [run()]
        self.api.pulls.return_value = [pull()]
        self.objects = {"actions/runs/11": run(), "pulls/1974": pull()}
        self.api.request.side_effect = self.objects.__getitem__

    def test_default_is_read_only_even_for_an_old_sha_without_pr_links(self):
        self.assertEqual(ci.cleanup(self.api), [11])
        self.api.cancel.assert_not_called()

    def test_close_only_affects_its_own_pr_and_deduplicates_status_transitions(self):
        self.api.runs.return_value = [run(), run(status="in_progress"),
                                      run(id=12, head_branch="i/other")]
        self.assertEqual(ci.cleanup(self.api, target=1974, apply=True), [11])
        self.api.runs.assert_called_once_with("i/home")
        self.api.cancel.assert_called_once_with(11)

    def test_old_close_does_not_cancel_another_pr_on_a_reused_branch(self):
        self.api.pulls.return_value = [pull(number=1986)]
        self.assertEqual(ci.cleanup(self.api, target=1974, apply=True), [])
        self.api.cancel.assert_not_called()

    def test_every_active_state_and_merged_pr(self):
        for status in ci.ACTIVE:
            with self.subTest(status=status):
                self.assertTrue(ci.eligible(run(status=status)))
        self.assertEqual(ci.closed_owner(run(pull_requests=[{"number": 1974}]),
                                         [pull(merged_at=pull()["closed_at"])]), 1974)

    def test_main_release_deploy_manual_and_unknown_workflows_protected(self):
        for event in ("push", "workflow_dispatch", "workflow_call", "schedule",
                      "pull_request_target", "release", "deployment", "merge_group"):
            self.assertFalse(ci.eligible(run(event=event)), event)
        for name in ("tor-one-click-release", "tor-deploy-vm", "tor-vps-staging",
                     "tor-vps-ingress", "tor-fnd06-two-release", "ci-closed-pr", "unknown"):
            self.assertFalse(ci.eligible(run(path=f".github/workflows/{name}.yml")), name)
        for values in ({"head_branch": "main"}, {"head_branch": "release/next"},
                       {"head_repository": None}, {"head_sha": None}, {"run_attempt": 2},
                       {"status": "completed"}, {"repository": {"full_name": "other/repo"}}):
            self.assertFalse(ci.eligible(run(**values)), values)

    def test_no_guessing_from_the_branch_name(self):
        other_fork = pull(head={"ref": "i/home", "repo": {"id": 999}})
        for history in ([], [other_fork], [pull(head={"ref": "i/home", "repo": None})],
                        [pull(state="open", closed_at=None)], [pull(), pull(number=1986)],
                        [pull(), pull(number=1986, state="open", closed_at=None)],
                        [pull(created_at="2026-12-19T12:21:11Z")],
                        [pull(closed_at="2026-12-19T12:21:09Z")]):
            self.assertIsNone(ci.closed_owner(run(), history), history)
        for links in (None, [{"number": 1986}], [{"number": 1974}, {"number": 1986}]):
            self.assertIsNone(ci.closed_owner(run(pull_requests=links), [pull()]))

    def test_reopened_before_close_job_started(self):
        self.objects["pulls/1974"] = pull(state="open", closed_at=None)
        self.assertEqual(ci.cleanup(self.api, target=1974, apply=True), [])
        self.api.runs.assert_not_called()

    def test_reopened_between_selection_and_post(self):
        self.objects["pulls/1974"] = pull(state="open", closed_at=None)
        self.assertEqual(ci.cleanup(self.api, apply=True), [])
        self.api.cancel.assert_not_called()

    def test_recheck_run_identity_and_attempt(self):
        for values in ({"status": "completed"}, {"run_attempt": 2}, {"head_sha": "c" * 40},
                       {"head_branch": "other"}, {"path": ".github/workflows/rules.yml"},
                       {"pull_requests": [{"number": 1986}]}, {"id": 12}):
            self.objects["actions/runs/11"] = run(**values)
            self.assertEqual(ci.cleanup(self.api, apply=True), [], values)
        self.api.cancel.assert_not_called()

    def test_api_failure_does_not_authorize_cancel(self):
        self.api.request.side_effect = TimeoutError
        with self.assertRaises(TimeoutError):
            ci.cleanup(self.api, apply=True)
        self.api.cancel.assert_not_called()

    def test_removed_run_does_not_block_the_rest_of_the_queue(self):
        self.api.runs.return_value = [run(id=10), run()]
        self.api.request.side_effect = [
            HTTPError("", 404, "", {}, None), run(), pull(),
        ]
        self.assertEqual(ci.cleanup(self.api, apply=True), [11])
        self.api.cancel.assert_called_once_with(11)

    @patch.object(sys, "argv", ["ci_closed_pr.py", "--apply"])
    @patch.dict(os.environ, GITHUB_REPOSITORY=ci.REPOSITORY, GITHUB_TOKEN="offline",
                GITHUB_EVENT_NAME="pull_request", CLOSED_PR="1974", GITHUB_EVENT_PATH="event")
    @patch.object(ci, "cleanup")
    def test_only_a_matching_close_or_scheduled_sweep_can_apply(self, cleanup):
        cleanup.return_value = []

        def event(action="closed", number=1974, repo=ci.REPOSITORY):
            return json.dumps({"action": action, "number": number,
                               "pull_request": {"head": {"repo": {"full_name": repo}}}})

        for payload in (event(action="opened"), event(number=42), event(repo="fork/tor"),
                        '{"action":"closed","number":1974}'):
            with patch("builtins.open", mock_open(read_data=payload)), redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    ci.main()
        with patch.dict(os.environ, GITHUB_EVENT_NAME="pull_request_target"), redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit):
                ci.main()
        cleanup.assert_not_called()
        with patch("builtins.open", mock_open(read_data=event())):
            ci.main()
        self.assertEqual(cleanup.call_args.kwargs, {"target": 1974, "apply": True})
        with patch.dict(os.environ, GITHUB_EVENT_NAME="schedule", CLOSED_PR=""):
            ci.main()
        self.assertEqual(cleanup.call_args.kwargs, {"target": None, "apply": True})

    @patch.object(sys, "argv", ["ci_closed_pr.py", "--apply"])
    @patch.dict(os.environ, GITHUB_REPOSITORY=ci.REPOSITORY, GITHUB_TOKEN="offline",
                GITHUB_EVENT_NAME="pull_request", CLOSED_PR="1988", GITHUB_EVENT_PATH="event")
    @patch.object(ci, "verify_sweep")
    def test_full_scope_only_on_confirmed_same_repository_main_merge(self, verify):
        for merged, base, repo, ref, expected in (
            (True, "main", ci.REPOSITORY, "refs/heads/main", None),
            (False, "main", ci.REPOSITORY, "refs/heads/main", 1988),
            ("true", "main", ci.REPOSITORY, "refs/heads/main", 1988),
            (True, "work", ci.REPOSITORY, "refs/heads/main", 1988),
            (True, "main", "fork/tor", "refs/heads/main", 1988),
            (True, "main", ci.REPOSITORY, "refs/pull/1988/merge", 1988),
        ):
            payload = json.dumps({"action": "closed", "number": 1988, "pull_request": {
                "merged": merged, "base": {"ref": base, "repo": {"full_name": repo}},
                "head": {"repo": {"full_name": ci.REPOSITORY}},
            }})
            with self.subTest(payload=payload, ref=ref), patch.dict(os.environ, GITHUB_REF=ref), \
                    patch("builtins.open", mock_open(read_data=payload)), \
                    patch.object(ci, "cleanup", return_value=[11]) as cleanup:
                verify.reset_mock()
                ci.main()
                self.assertEqual(cleanup.call_args.kwargs, {"target": expected, "apply": True})
                self.assertEqual(verify.call_count, int(expected is None))

    def test_sweep_protects_live_pr_and_main_in_mixed_queue(self):
        self.api.runs.return_value = [run(), run(id=12, head_branch="i/active"),
                                      run(id=13, head_branch="main", event="push")]
        self.api.pulls.side_effect = [
            [pull()], [pull(number=1988, state="open", closed_at=None,
                            head={"ref": "i/active", "repo": {"id": 123}})],
        ]
        self.assertEqual(ci.cleanup(self.api, apply=True), [11])
        self.api.cancel.assert_called_once_with(11)

    @patch.object(ci.time, "sleep")
    def test_sweep_checks_real_outcome_without_repeating_cancellation(self, sleep):
        ci.verify_sweep(self.api, [])
        sleep.assert_not_called()
        self.api.request.side_effect = [
            run(status="completed", conclusion="cancelled"),
            run(id=12), run(id=13, run_attempt=2),
            HTTPError("", 404, "", {}, None),
            run(id=15, status="completed", conclusion="success"),
        ]
        output = io.StringIO()
        with redirect_stdout(output):
            ci.verify_sweep(self.api, [11, 12, 13, 14, 15])
        sleep.assert_called_once_with(20)
        self.api.cancel.assert_not_called()
        for message in ("11 final result: cancelled", "12 still queued, cancellation unconfirmed",
                        "13 changed attempt", "14 no longer accessible", "15 final result: success"):
            self.assertIn(message, output.getvalue())

    @patch.dict(os.environ, GITHUB_TOKEN="offline")
    def test_http_method_host_and_parameter_encoding(self):
        client = ci.GitHub()
        client.http = MagicMock()
        response = client.http.open.return_value.__enter__.return_value
        response.read.return_value = b"[]"
        client.pulls("user", "i/test&state=open")
        req = client.http.open.call_args.args[0]
        self.assertIn("state=all&head=user%3Ai%2Ftest%26state%3Dopen", req.full_url)
        response.status = 202
        self.assertTrue(client.cancel(11))
        req = client.http.open.call_args.args[0]
        self.assertEqual(req.full_url, "https://api.github.com/repos/calex794/tor/actions/runs/11/cancel")
        self.assertEqual(req.get_method(), "POST")

    @patch.dict(os.environ, GITHUB_TOKEN="offline")
    def test_multiple_pages_and_no_force_cancel_on_conflict(self):
        client = ci.GitHub()
        client.request = Mock(side_effect=[{"workflow_runs": [run()] * 100},
                                          {"workflow_runs": [run(id=12)]}])
        self.assertEqual(len(list(client.pages("actions/runs", "workflow_runs"))), 101)
        self.assertEqual(client.request.call_args.kwargs["page"], 2)
        for code in (409, 403):
            client.request = Mock(side_effect=HTTPError("", code, "", {}, None))
            if code == 409:
                self.assertFalse(client.cancel(11))
            else:
                with self.assertRaises(HTTPError):
                    client.cancel(11)
            client.request.assert_called_once_with("actions/runs/11/cancel", method="POST")

    def test_trusted_cleanup_workflow(self):
        workflow = (ROOT / ".github/workflows/ci-closed-pr.yml").read_text()
        for value in ("  pull_request:\n    types: [closed]", "7,22,37,52 * * * *",
                      "github.event.pull_request.head.repo.full_name == github.repository",
                      "github.actor != 'dependabot[bot]'", "github.event_name == 'schedule'",
                      "github.event.pull_request.merged && github.ref == 'refs/heads/main'",
                      "permissions: {}", "actions: write", "pull-requests: read",
                      "contents: read", "ref: refs/heads/main", "persist-credentials: false",
                      "sparse-checkout: /tools/ci_closed_pr.py", "github.event.number",
                      "python3 -I tools/ci_closed_pr.py --apply"):
            self.assertIn(value, workflow)
        self.assertRegex(workflow, r"actions/checkout@[a-f0-9]{40}\b")
        self.assertEqual(workflow.count("uses:"), 1)
        self.assertEqual(workflow.count("run:"), 1)
        for forbidden in ("pull_request_target:", "github.head_ref", "secrets.", "contents: write",
                          "pull-requests: write", "workflow_dispatch:", "  push:", "actions/cache"):
            self.assertNotIn(forbidden, workflow)


if __name__ == "__main__":
    unittest.main()
