"""Exercise the actual inline command handler without network or secrets."""
import contextlib
import io
import json
import os
from pathlib import Path
import tempfile
import textwrap
import unittest
from unittest.mock import patch, MagicMock

ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = (ROOT / ".github/workflows/tor-deploy-command.yml").read_text()
SCRIPT = textwrap.dedent(WORKFLOW.split("          python3 - <<'PY'\n", 1)[1].split("          PY\n", 1)[0])
SHA = "a" * 40


class DeployCommandTests(unittest.TestCase):
    def execute(self, body="/deploy " + SHA, user_id=334938048, issue_id=7317740205,
                action="created", attempt="1", ref="refs/heads/main", head=SHA,
                association="COLLABORATOR", pr=False, sender=None, kind="User",
                repo_id=1433467294):
        event = {
            "action": action,
            "repository": {"id": repo_id, "full_name": "calex794/tor"},
            "issue": {"id": issue_id, "number": 2082, "state": "open"},
            "comment": {"body": body, "user": {"id": user_id, "type": kind},
                        "author_association": association},
            "sender": {"id": user_id if sender is None else sender},
        }
        if pr:
            event["issue"]["pull_request"] = {}
        get = MagicMock()
        get.__enter__.return_value = io.BytesIO(json.dumps({"commit": {"sha": head}}).encode())
        post = MagicMock()
        post.__enter__.return_value.status = 204
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "event.json"
            path.write_text(json.dumps(event))
            env = {"GITHUB_EVENT_PATH": str(path), "GITHUB_EVENT_NAME": "issue_comment",
                   "GITHUB_REF": ref, "GITHUB_RUN_ATTEMPT": attempt, "GH_TOKEN": "fixture"}
            with patch.dict(os.environ, env, clear=True), patch("urllib.request.urlopen", side_effect=[get, post]) as api:
                with contextlib.redirect_stdout(io.StringIO()) as out:
                    try:
                        exec(compile(SCRIPT, "<deploy-command>", "exec"), {})
                        error = None
                    except SystemExit as exc:
                        error = str(exc)
                requests = [call.args[0] for call in api.call_args_list]
                return error, out.getvalue(), requests

    def test_exact_dispatch(self):
        for user, association in ((334938048, "COLLABORATOR"), (340668127, "OWNER")):
            error, out, requests = self.execute(user_id=user, association=association)
            self.assertIsNone(error)
            self.assertIn("TOR_DEPLOY_COMMAND_DISPATCHED", out)
            self.assertEqual(len(requests), 2)
            self.assertEqual(requests[1].get_method(), "POST")
            self.assertTrue(requests[1].full_url.endswith("/tor-update-site.yml/dispatches"))
            self.assertEqual(json.loads(requests[1].data), {"ref": "main", "inputs": {"expected_sha": SHA}})

    def test_check_is_read_only(self):
        error, out, requests = self.execute(body="/deploy-check " + SHA)
        self.assertIsNone(error)
        self.assertIn("TOR_DEPLOY_COMMAND_CHECK_OK", out)
        self.assertEqual(len(requests), 1)
        self.assertEqual(requests[0].get_method(), "GET")

    def test_unauthorized_or_malformed_no_network(self):
        for kw in (dict(user_id=99), dict(issue_id=1), dict(action="edited"),
                   dict(attempt="2"), dict(ref="refs/heads/other"), dict(pr=True),
                   dict(sender=2), dict(kind="Bot"), dict(repo_id=1),
                   dict(association="NONE"), dict(body="/deploy " + SHA + "\n"),
                   dict(body="/deploy " + SHA + "; id"), dict(body="/deploy main"),
                   dict(body="/deploy " + "A" * 40)):
            with self.subTest(kw=kw):
                error, _, requests = self.execute(**kw)
                self.assertIn("REFUSED", error)
                self.assertEqual(requests, [])

    def test_main_moved_no_dispatch(self):
        error, _, requests = self.execute(head="b" * 40)
        self.assertIn("main moved", error)
        self.assertEqual(len(requests), 1)

    def test_no_privileged_shortcuts(self):
        for forbidden in ("secrets.", "actions/checkout", "environment:", "contents: write",
                          "pull_request_target:", "  push:", "  schedule:", "ssh "):
            self.assertNotIn(forbidden, WORKFLOW)
        self.assertIn("actions: write", WORKFLOW)
        self.assertIn("types: [created]", WORKFLOW)
        self.assertIn("github.run_attempt == '1'", WORKFLOW)
