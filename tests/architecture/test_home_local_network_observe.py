"""Offline fixture tests; never inspect the CI runner or a real host."""
from contextlib import redirect_stderr, redirect_stdout
import io
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
import home_local_network_observe as observe


def snapshot(address="192.0.2.17", prefix=24):
    return [{"addr_info": [{"family": "inet", "local": address, "prefixlen": prefix}]}]


def ss(protocol, host, port):
    state = "LISTEN" if protocol == "tcp" else "UNCONN"
    return f"{protocol} {state} 0 128 {host}:{port} *:*"


def flags(result):
    return {row["id"]: row["flagged"] for row in result["findings"]}


class LocalObservationTests(unittest.TestCase):
    def test_no_conflict_never_means_deployment_clearance(self):
        result = observe.classify(
            "home", snapshot(), [{"dst": "default", "gateway": "192.0.2.1"}],
            "\n".join([ss("tcp", "127.0.0.1", 3000), ss("tcp", "[::1]", 5432)]),
        )
        self.assertEqual(result["decision"], "MANUAL_REVIEW_REQUIRED")
        self.assertFalse(any(flags(result).values()))
        self.assertNotIn("192.0.2.", json.dumps(result))
        self.assertNotIn("127.0.0.1", json.dumps(result))
        self.assertIn("not a deployment approval", result["scope"])

    def test_interface_and_route_conflicts_are_independently_blocking(self):
        for addresses, routes in [
            (snapshot("10.88.0.1", 24), []),
            (snapshot(), [{"dst": "10.0.0.0/8"}]),
            (snapshot(), [{"dst": "10.88.0.2"}]),
        ]:
            with self.subTest(addresses=addresses, routes=routes):
                result = observe.classify("home", addresses, routes, "")
                self.assertEqual(result["decision"], "BLOCKED_REVIEW")
                self.assertTrue(flags(result)["candidate_tunnel_network_overlap"])

    def test_wg_port_and_public_core_listeners(self):
        result = observe.classify(
            "edge", snapshot(), [],
            "\n".join([ss("udp", "*", 51820), ss("tcp", "0.0.0.0", 5432)]),
        )
        self.assertEqual(result["decision"], "BLOCKED_REVIEW")
        self.assertTrue(flags(result)["candidate_wireguard_udp_port_in_use"])
        self.assertTrue(flags(result)["unsafe_app_or_pg_listen_address"])
        self.assertTrue(flags(result)["legacy_core_services_present_on_edge"])

    def test_edge_loopback_legacy_is_not_permission_to_remove(self):
        result = observe.classify("edge", snapshot(), [], ss("tcp", "127.0.0.1", 3000))
        self.assertEqual(result["decision"], "BLOCKED_REVIEW")
        self.assertTrue(flags(result)["legacy_core_services_present_on_edge"])
        self.assertFalse(flags(result)["unsafe_app_or_pg_listen_address"])

    def test_home_nginx_only_candidate_peer_bind_and_mapped_loopback(self):
        listeners = "\n".join([ss("tcp", "[::ffff:127.0.0.1]", 3000),
                                ss("tcp", "10.88.0.2", 18081)])
        result = observe.classify("home", snapshot(), [], listeners)
        self.assertFalse(flags(result)["unsafe_app_or_pg_listen_address"])
        for host in ("*", "0.0.0.0", "[::]", "192.0.2.17", "127.0.0.1"):
            with self.subTest(host=host):
                result = observe.classify("home", snapshot(), [], ss("tcp", host, 18081))
                self.assertTrue(flags(result)["unsafe_app_or_pg_listen_address"])

    def test_invalid_fixtures_fail_closed_without_raw_values(self):
        invalid = [
            (None, [], ""),
            ([{"addr_info": [{"local": "PRIVATE_VALUE"}]}], [], ""),
            (snapshot(), [{"gateway": "PRIVATE_VALUE"}], ""),
            (snapshot(), [{"dst": "PRIVATE_VALUE"}], ""),
            (snapshot(), [], "PRIVATE_VALUE"),
            (snapshot(), [], ss("tcp", "PRIVATE_VALUE", 3000)),
            (snapshot(), [], ss("tcp", "*", "²")),
            (snapshot(), [], ss("tcp", "*", 65536)),
            (snapshot(), [], ss("tcp", "*", 0)),
        ]
        for addresses, routes, raw in invalid:
            with self.subTest(fixture=str((addresses, routes, raw))[:100]):
                with self.assertRaises(observe.ObservationError) as error:
                    observe.classify("home", addresses, routes, raw)
                self.assertNotIn("PRIVATE_VALUE", str(error.exception))

    def test_collector_runs_only_three_fixed_readonly_commands(self):
        replies = [subprocess.CompletedProcess([], 0, json.dumps(snapshot()), ""),
                   subprocess.CompletedProcess([], 0, "[]", ""),
                   subprocess.CompletedProcess([], 0, ss("tcp", "127.0.0.1", 3000), "")]
        with patch.object(observe.subprocess, "run", side_effect=replies) as run:
            addresses, routes, listeners = observe.run_readonly_commands()
        self.assertEqual(addresses, snapshot())
        self.assertEqual(routes, [])
        self.assertEqual(listeners, replies[-1].stdout)
        self.assertEqual([call.args[0] for call in run.call_args_list], [
            ["ip", "-j", "-4", "address", "show"],
            ["ip", "-j", "-4", "route", "show", "table", "all"],
            ["ss", "-H", "-n", "-l", "-t", "-u"],
        ])
        for call in run.call_args_list:
            self.assertTrue(call.kwargs["check"])
            self.assertEqual(call.kwargs["timeout"], 8)
            self.assertEqual(call.kwargs["env"], {"PATH": observe.LOCAL_PATH, "LC_ALL": "C"})
            self.assertNotIn("shell", call.kwargs)

    def test_collector_errors_and_partial_output_are_sanitized(self):
        for result in [
            subprocess.CalledProcessError(1, ["ip"], output="PRIVATE_VALUE"),
            subprocess.TimeoutExpired(["ip"], 8, output="PRIVATE_VALUE"),
            subprocess.CompletedProcess([], 0, "[]", "PRIVATE_VALUE"),
            subprocess.CompletedProcess([], 0, "PRIVATE_VALUE", ""),
            subprocess.CompletedProcess([], 0, "x" * (observe.MAX_OUTPUT_CHARS + 1), ""),
        ]:
            with self.subTest(kind=type(result).__name__):
                kwargs = {"side_effect": result} if isinstance(result, Exception) else {"return_value": result}
                with patch.object(observe.subprocess, "run", **kwargs):
                    with self.assertRaises(observe.ObservationError) as error:
                        observe.run_readonly_commands()
                self.assertNotIn("PRIVATE_VALUE", str(error.exception))

    def test_private_new_file_cannot_overwrite_or_follow_symlink(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "report.json"
            observe.save_private_new(path, "sanitized\n")
            self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
            with self.assertRaises(FileExistsError):
                observe.save_private_new(path, "replacement")
            link = Path(directory) / "link.json"
            link.symlink_to(path)
            with self.assertRaises(OSError):
                observe.save_private_new(link, "replacement")
            self.assertEqual(path.read_text(encoding="utf-8"), "sanitized\n")

    def test_cli_returns_no_clearance_and_sanitizes_failure(self):
        with patch.object(sys, "argv", ["observe", "--role", "home"]), \
             patch.object(observe, "run_readonly_commands", return_value=(snapshot(), [], "")), \
             redirect_stdout(io.StringIO()) as output:
            self.assertEqual(observe.main(), 1)
        self.assertEqual(json.loads(output.getvalue())["decision"], "MANUAL_REVIEW_REQUIRED")
        with patch.object(sys, "argv", ["observe", "--role", "edge"]), \
             patch.object(observe, "run_readonly_commands", side_effect=observe.ObservationError("PRIVATE_VALUE")), \
             redirect_stderr(io.StringIO()) as errors:
            self.assertEqual(observe.main(), 2)
        self.assertNotIn("PRIVATE_VALUE", errors.getvalue())


if __name__ == "__main__":
    unittest.main()
