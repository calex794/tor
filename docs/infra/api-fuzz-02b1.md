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
