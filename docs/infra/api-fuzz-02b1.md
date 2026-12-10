# FUZZ-02B1 — public runtime contract and PostgreSQL loopback

Base 62f15aac33dee978f5ab4484ea17ea0858914adf. FUZZ-01/02A #1732 awaits
repeat CI after an exact formatter correction. No assumption of acceptance.

Derive a separate bounded public generation contract from actual handlers
and repository validation: [api-fuzz-public-runtime-v1.json](../contracts/api-fuzz-public-runtime-v1.json).
It covers two implemented GET operations, ten query parameter definitions,
numeric catalog IDs and string search IDs. This is not the planning OpenAPI
and not a complete schema of every normalized input or cross-field rule.

Attach a child module to existing catalog_pagination_http_pg.rs, already
run with --ignored --test-threads=1 in commerce PG shard by
tools/ci_pg_runtime_acceptance.sh. No new workflow or dependency.
Require exact disposable tor_ci loopback URL and existing migrated fixtures
1 public, 2 draft, 3 held. Read expected visible IDs with read-only psql.
Instantiate actual PG-backed Axum router on ephemeral 127.0.0.1 TCP port.
Existing reqwest client has redirects and proxy disabled, five-second
timeout and bounded response size. No arbitrary target URL, production
credentials, fixture writes, external services or real users.

512 generated requests (256 per operation) from two fixed seeds and
121 controls (100 valid catalog limits, seven invalid limits, four
positive search sorts, nine invalid queries, one decoded NUL cursor).
Mutate all nine search fields, duplicate parameters, Unicode, numeric
bounds, control characters, invalid cursors and optional total.
Positive controls prove actual DB access; both success and rejection
must occur among generated requests for each operation. Check successful
DTO fields, public ID allowlists, catalog order, no duplicate search
IDs, bounded pagination and absence of private markers. Any healthy
5xx fails. Compare public ID sets before and after the read-only run.
The explicit lexical cursor NUL control is a candidate for a clean 400;
its actual result requires CI evidence. It runs after the main campaign.

Catalog and search have different existing lifecycle predicates; the
oracle follows those actual predicates and is not a new business-policy
decision. This is not exhaustive authorization coverage or proof of
all query semantics. No application source changes.

Focused disposable run:
    cargo test -p tor-web --test catalog_pagination_http_pg api_fuzz_public_pg_loopback -- --ignored --nocapture

No local compiler or rustfmt verification. Actual counts and findings
remain pending execution. This is native seeded HTTP testing and a
source-derived OpenAPI subset, not Schemathesis execution or coverage-guided
fuzzing. After runtime evidence, connect a separately pinned schema engine
to the same loopback fixture; expand to authenticated, PG/S3 and stateful
oracles. No deployment.

## FUZZ-02B2 — pinned schema engine

Native demo #1732 passed Integration 25/25 and Repository rules on
7dab6dd3. CI confirms api_fuzz_smoke completed (1391 requests by the
fixed loops and controls). It has been synchronized to current main.
Native PG #1736 initially stopped at rustfmt; all three exact changes
applied in cee0076c. Its functional result is not yet known.

Add Schemathesis 4.35.2 in a dedicated venv in the existing commerce
PostgreSQL shard of both integration and standalone PG workflows.
Only the direct Python package is version pinned; transitive dependencies
are not locked yet. Nothing is installed in the application or deployed.
The new ignored test runs in the existing mandatory test invocation;
missing tool, timeout or failing CLI status fails the test, not a skip.
Preserve separate native and schema tests so native failures are visible.

The runner requires an exact local IPv4 origin and the exact two GET
operations, rejects alternate servers, references, callbacks, webhooks
and links, launches in a clean temporary directory without inherited
proxy/credentials/config and forbids redirects. The real server is
bound to an ephemeral loopback port by the test. The test requires the
existing disposable PG URL, positive fixture controls and identical
public ID sets before and after the schema campaign. No production host,
authentication, writes or real customer data.

Use fuzzing phase only, positive and negative generation, one worker,
128 max examples per operation (256 nominal generation cap; actual
requests can differ due to shrinking and adaptive generation),
fixed seed 1414484550, five-second request timeout, no retries,
180-second process timeout, and explicit server-error/status/content
type/response-schema checks. Do not claim positive-data acceptance
or negative-data rejection for all generated inputs: the current
contract deliberately describes a bounded subset and has cross-field
and normalization rules. Native controls still assert actual acceptance,
rejection, visibility and ordering. CI logs include schema runner output
and native counts via --show-output. Offline guards check loopback,
schema scope, command limits and both existing workflow wiring.

Reference: https://schemathesis.readthedocs.io/en/stable/reference/cli/
Release: https://pypi.org/project/schemathesis/4.35.2/

Focused local run (disposable migrated fixtures only):
    python3 -m venv /tmp/tor-api-fuzz-venv
    /tmp/tor-api-fuzz-venv/bin/python -m pip install -r tools/api_fuzz_requirements.txt
    TOR_API_FUZZ_PYTHON=/tmp/tor-api-fuzz-venv/bin/python cargo test -p tor-web --test catalog_pagination_http_pg api_fuzz_public_pg_schema -- --ignored --nocapture

Actual engine execution and count await CI. No local Rust compiler
or rustfmt verification, no deployment.
