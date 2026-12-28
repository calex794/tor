# GLOBAL-07B: ignored test identity audit

Use the full existing Cargo/libtest logs, not the sum of ignored counters or
a search for bare function names. The same test can appear in both ordinary
profiles or in different crates/targets. GitHub interleaves Cargo stderr
and libtest stdout; ordered harness announcements and complete summaries
must match before associating names. Unattributable nested runs and
incomplete blocks remain unresolved.

## Historical checked baseline

Merged checkout 15638608a2338f81f5e411fd6cda188b7b91e528.
Ordinary coverage run 48778350446 (jobs 149960122228 and 149960122623);
successful integration run 48778350528.

| Profile | Harnesses | Passed | Ignored |
|---|---:|---:|---:|
| Default | 301 | 1306 | 923 |
| S3 | 301 | 1388 | 1032 |

All 923 default ignored identities also occur in S3, leaving 1032 unique
identities rather than 1955. Conservative matching to successful runtime
jobs identified 888 named successes, leaving 144 execution-attribution gaps.
The latter are not automatically unexecuted tests.

| Reason hint | Total | Named success | Attribution gap |
|---|---:|---:|---:|
| PostgreSQL | 896 | 841 | 55 |
| PostgreSQL and storage | 46 | 4 | 42 |
| Fixture/child review | 48 | 27 | 21 |
| Storage | 23 | 7 | 16 |
| Restore lifecycle | 8 | 5 | 3 |
| Operator/manual review | 3 | 0 | 3 |
| Load/benchmark | 4 | 2 | 2 |
| Browser/API | 3 | 1 | 2 |
| Other review | 1 | 1 | 0 |

Runtime logs used for the conservative count:
149960960080, 149960960118, 149960960195, 149960959953, 149960960225,
149960960183, 149960960208, 149960960191, 149960959871, 149960959903,
149960960014, 149960960054, 149960960135, 149960959770, 149960959821,
149960959875. Additional reader-browser and paid/import logs showed
ambiguous nested output; no attributed success was added from them.

## Repeat the audit

Download full logs only from verified successful jobs on the same checkout.
Create a local manifest with source_sha and a jobs array. Each entry contains
job_id, run_id, role (default, s3, runtime), source_sha, conclusion (success),
log (relative UTF-8 log filename) and log_sha256 (digest of the downloaded
bytes). Run:

    python3 tools/ignored_test_audit.py --manifest evidence/jobs.json --output evidence/ignored-audit.json

The tool records identities, ignore reasons, category hints, successful job
references and attribution gaps; it retains no raw job logs. CI metadata is
trusted input and must be checked externally. Review child tests by parent
fixture and real evidence before assigning their final disposition. A
reported pass can still be a guarded no-op; named success is not a proof of
meaningful assertions. Do not indiscriminately run ignored tests. In
particular, Yandex/manual and physical restore cases require dedicated
authorized disposable fixtures. No new test jobs, dependencies, engines,
production access or deployment.
