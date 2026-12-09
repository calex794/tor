"""Extend the existing S059 job; no workflow, deployment or live-host access."""
import json
import os
from pathlib import Path
import re
import subprocess

CHECKS = (
    'real_http', 'real_postgresql', 'real_writer_process', 'separate_worker_processes',
    'client_trace_rejected', 'replay_origin_preserved', 'http_duration_not_extended',
    'retry_then_completed', 'writer_restart_preserved_attempt',
    'writer_outage_did_not_fail_import', 'private_operator_browser',
    'forced_exit_did_not_fabricate_receipt', 'lease_recovered_same_parent',
    'cancelled_claim_was_stale_without_chapters',
    'cooperative_interruption_then_recover', 'corrupt_source_failed_without_chapters',
)
LIMITATIONS = ('other_background_workers_tested', 'production_slo_proven',
               'independent_staging_tested', 'release_approved')
DATABASE = 'postgresql://tor_app:tor-reader-ci-app@127.0.0.1:5432/tor_ci'

EXPECTED_OUTCOMES = (
    ('retried', 'completed'), (), ('completed',), ('stale',),
    ('interrupted', 'completed'), ('failed',),
)


def validate_report(report: object, sha: str) -> dict:
    allowed = {'scenario', 'source_sha', 'source_store', 'cases', *CHECKS, *LIMITATIONS}
    if (not isinstance(report, dict) or set(report) != allowed
            or report.get('scenario') != 'S059_background_import'
            or report.get('source_sha') != sha
            or report.get('source_store') != 'fault_controlled_private_fixture_not_s3'
            or any(report.get(key) is not True for key in CHECKS)
            or any(report.get(key) is not False for key in LIMITATIONS)):
        raise RuntimeError('incomplete background evidence or unsupported operational claim')
    cases = report.get('cases')
    if not isinstance(cases, list) or len(cases) != len(EXPECTED_OUTCOMES):
        raise RuntimeError('missing or duplicated background cases')
    traces = set()
    for case, outcomes in zip(cases, EXPECTED_OUTCOMES):
        if not isinstance(case, dict) or set(case) != {'trace', 'outcomes'}:
            raise RuntimeError('invalid background case')
        trace = case['trace']
        if (not isinstance(trace, str) or not re.fullmatch('[0-9a-f]{32}', trace)
                or trace == '0' * 32 or trace in traces or case['outcomes'] != list(outcomes)):
            raise RuntimeError('invalid background trace or outcome')
        traces.add(trace)
    return report


def run(output: Path, database: str, password: str) -> dict:
    if os.environ.get('GITHUB_ACTIONS') != 'true' or database != DATABASE:
        raise RuntimeError('requires disposable S059 reader-browser PostgreSQL')
    runner = Path(os.environ['RUNNER_TEMP'])
    if not runner.is_absolute() or output != runner / 's059-pg' or output.is_symlink():
        raise RuntimeError('invalid S059 evidence directory')
    report_path = output / 'background-report.json'
    if report_path.is_symlink() or report_path.exists():
        raise RuntimeError('refusing stale background evidence')
    sha = os.environ.get('GITHUB_SHA', '')
    if not re.fullmatch('[0-9a-f]{40}', sha):
        raise RuntimeError('exact source SHA required')
    env = dict(os.environ, TEST_DATABASE_URL=database,
               TOR_S059_BG_OUTPUT=str(output),
               TOR_TRACE_STORE_SOCKET=str(output / 'private' / 'background.sock'),
               TOR_OBS_OPERATOR_PASSWORD=password)
    subprocess.run([
        'cargo', 'test', '-p', 'tor-web', '--test', 's059_background_pg', '--',
        '--ignored', '--exact', 's059_http_import_retry_and_restart_evidence',
        '--nocapture', '--test-threads=1',
    ], env=env, check=True, timeout=600)
    if report_path.is_symlink() or not report_path.is_file() or report_path.stat().st_size > 32768:
        raise RuntimeError('missing or invalid background evidence')
    report = json.loads(report_path.read_text(encoding='utf-8'))
    return validate_report(report, sha)
