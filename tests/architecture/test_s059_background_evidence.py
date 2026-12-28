"""Keep S059 evidence isolated, complete, and free of private fixtures."""
import copy
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'tools'))
import operator_trace_background_acceptance as acceptance


class S059BackgroundEvidenceTests(unittest.TestCase):
    def evidence(self):
        return {
            'scenario': 'S059_background_import',
            'source_sha': '1' * 40,
            'source_store': 'fault_controlled_private_fixture_not_s3',
            **dict.fromkeys(acceptance.CHECKS, True),
            **dict.fromkeys(acceptance.LIMITATIONS, False),
            'cases': [
                {'trace': f'{index:032x}', 'outcomes': list(expected)}
                for index, expected in enumerate(acceptance.EXPECTED_OUTCOMES, 1)
            ],
        }

    def test_requires_exact_source_and_limits(self):
        valid = self.evidence()
        self.assertEqual(acceptance.validate_report(valid, '1' * 40), valid)
        for key, value in [
            ('source_sha', '2' * 40), ('production_slo_proven', True),
            ('writer_outage_did_not_fail_import', 1), ('release_approved', True),
            ('private_source', 'fixture'),
        ]:
            with self.subTest(key=key):
                with self.assertRaises(RuntimeError):
                    acceptance.validate_report({**valid, key: value}, '1' * 40)

    def test_refuses_missing_cases_duplicate_ids_and_fabricated_receipts(self):
        for fault in ('missing', 'duplicate', 'false_receipt', 'private_field'):
            report = copy.deepcopy(self.evidence())
            cases = report['cases']
            if fault == 'missing':
                cases.pop()
            elif fault == 'duplicate':
                cases[1]['trace'] = cases[0]['trace']
            elif fault == 'false_receipt':
                cases[1]['outcomes'] = ['completed']
            else:
                cases[0]['source_path'] = 'fixture'
            with self.subTest(fault=fault), self.assertRaises(RuntimeError):
                acceptance.validate_report(report, '1' * 40)

    def test_rejects_non_ci_and_dangling_report_before_spawning(self):
        with tempfile.TemporaryDirectory() as root:
            output = Path(root) / 's059-pg'
            output.mkdir()
            evidence = output / 'background-report.json'
            evidence.symlink_to(output / 'absent')
            values = {'GITHUB_ACTIONS': 'true', 'RUNNER_TEMP': root, 'GITHUB_SHA': '1' * 40}
            with patch.dict(acceptance.os.environ, values, clear=True), \
                    patch.object(acceptance.subprocess, 'run') as command:
                with self.assertRaisesRegex(RuntimeError, 'disposable'):
                    acceptance.run(output, 'postgresql://not-ci.invalid/test', 'unused')
                with self.assertRaisesRegex(RuntimeError, 'stale'):
                    acceptance.run(output, acceptance.DATABASE, 'unused')
                command.assert_not_called()

    def test_existing_job_uploads_only_sanitized_evidence(self):
        workflow = (ROOT / '.github/workflows/tor-integration.yml').read_text(encoding='utf-8')
        smoke = (ROOT / 'tools/operator_trace_pg_smoke.py').read_text(encoding='utf-8')
        self.assertIn('run: python3 tools/operator_trace_pg_smoke.py', workflow)
        self.assertIn('background = accept_background(output, database, password)', smoke)
        self.assertIn('report["background_import"] = background', smoke)
        files = workflow.split('name: s059-real-pg-diagnostics', 1)[1]
        files = files.split('if-no-files-found:', 1)[0].split('path: |', 1)[1]
        self.assertEqual(
            [line.strip() for line in files.splitlines() if line.strip()],
            ['${{ runner.temp }}/s059-pg/report.json', '${{ runner.temp }}/s059-pg/*.png'],
        )


if __name__ == '__main__':
    unittest.main()
