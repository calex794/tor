# DEPLOY-05b — переход одной кнопки на v2

The ordinary manual main-only **TOR — Обновить сайт** workflow has no
inputs: it pins the main commit at dispatch and waits for that exact SHA to
pass CI. **TOR — Обслуживание VPS** accepts an explicit reviewed main SHA and
one preparation mode. Both call the same release engine from the caller
commit, with the existing protected environment and exact-SHA CI gates.
Neither an invalid maintenance mode nor a different caller can activate a release.
Both manual callers explicitly forward only the two existing named release
secrets. The protected job retains `environment: tor-staging`; environment
secrets take precedence. No broad secret inheritance, new keys or VPS changes
are required. The job checks presence before CI waiting or SSH, reporting only
missing secret names. Offline export requires the signing key but not SSH known
hosts. A root-owned readable marker
/var/lib/tor-release/release-format with content 2 selects the signed
v2 protocol. Missing marker selects legacy v1 during migration only;
set environment/repository variable TOR_REQUIRE_RELEASE_V2=1 to fail
closed if the marker is absent. Invalid marker/SSH output refuses release.

The maintenance mode `prepare-v2` signs and transfers v2
to /opt/tor/incoming/v2/<sha>, but never invokes the sudo executor,
performs migrations or checks a newly installed release. It is for
one-time operator bootstrap. Both protocols use the exact reviewed production capability profile from
tools/build_tor_production_web.sh, accepted by main PR #1261. Compiled S3
capabilities do not authorize a provider, data migration or runtime flags.
The maintenance modes `stage` and `export-v2` prepare the installed protocol
or export the signed v2 bundle. Exactly one maintenance mode is required.
None of them invokes the activation executor.

Both protocols use the shared forward-only Git ancestry and exact-SHA CI gates.
V2 signs every file using the distinct namespace, verifies before
transfer and again in the root executor. The same sudo path accepts only
one full SHA. Its installed v2 wrapper refuses incomplete bootstrap or
legacy inbox; it never dispatches to v1. SSH recovery remains root-only.
The exact v2 signature/manifest are uploaded as evidence (no keys).

The wrapper and root marker are not installed automatically by Actions.
The operator bootstrap must install trusted helper modules, verify the
staged bundle and adopt Nginx before publishing the marker. The root-only bootstrap in this PR performs these operations. Bootstrap copies v2 into a separate root-private staging area. It never
replaces the existing Rust release directory. The first actual v2 update
must use a fresh SHA if the current app directory is still v1.
No VPS update is triggered by this PR.

## One-time operator procedure (after acceptance and merge)

1. Run **TOR — Обслуживание VPS** on main with the reviewed release SHA and
   mode `prepare-v2`. No activation.
2. Root inspects the real vhost and independently approves its SHA-256.
3. Root obtains the reviewed bootstrap script from an explicitly approved
   immutable helper commit in main history and runs it with APPROVED_HELPER_SHA,
   canonical VHOST and approved VHOST_SHA256. The optional fourth argument
   PREPARED_RELEASE_SHA selects an already staged signed release; otherwise
   the helper SHA is also the release SHA. The helper must be the same commit
   or a forward descendant of the bundle on main. The script fetches only
   fixed helper files from the approved helper commit, never from the inbox.
4. It holds the existing lock, verifies the signed staged bundle, validates
   the current Nginx configuration, installs private helpers, saves the old
   fixed executor, and replaces the sudo target with the fail-closed v2
   wrapper. It adopts Nginx without stopping Rust or touching PostgreSQL.
5. Only after verified HTTPS edge acceptance and rechecking forward ancestry
   is the public root-owned marker written. An unrelated advance of main
   does not invalidate a previously approved signed bundle. A retry before
   publication must use identical approved helper bytes and release SHA;
   unknown partial adoption is refused.
6. Set TOR_REQUIRE_RELEASE_V2=1; subsequent ordinary button runs use v2.

A crash before marker publication blocks normal sudo updates, not the
running website. Root may retry the approved bootstrap; no automatic v1
fallback. A fully installed helper upgrade is a separate operator procedure.
Existing sudoers and secrets are preserved. Real systemd/Rust/PG acceptance
is still required before rollout. The v2 workflow now runs the real TLS
edge lab from the selected checkout before signing and transfer; its success
is required and its log is retained. A pending wrapper without marker blocks
ordinary releases; a v2 marker without the matching wrapper also refuses.
A v2 invocation must report the expected exact-SHA v2 success marker.

For releases containing EDGE-01–05, the signed v2 Nginx http/proxy
includes contain the route perimeter followed by FALLBACK. Both use the
same managed release pointer and rollback. Do not add a second manual
perimeter include. The initial adoption preserves TLS and the existing
explicit site access log, and ensures exact loopback-only readiness and
health routes. Alternate public locations or unsafe diagnostics refuse
adoption. Rate limits remain in observation mode. The production v1-to-v2
bootstrap and approved vhost hash are still required once.

Ordinary updates in either protocol prove candidate ancestry on current main
and from the active release using the shared #1292 release_ancestry module.
V2 installs its own private root-owned copy of this module; the signed
activation shell rechecks ancestry before migrations and before cutover.
Manual clean activation and admission still require exact current main.
Legacy-to-v2 bootstrap uses the same forward ancestry proof as ordinary
updates: the selected bundle must be on main and not behind the healthy
active Rust release; an independently approved helper must also be on main
and not behind the bundle. This is checked under the release lock before
staging, before replacing the v1 wrapper, and before publishing the marker.
The signature, exact bundle SHA, vhost hash and live readiness checks remain
mandatory. An unavailable or invalid ancestry proof refuses bootstrap with
a fixed operator-facing reason. Offline historical recovery verification has
no live main dependency.

## Healthy baseline requirement (DEPLOY-08c)

Legacy helper replacement is not an outage recovery mechanism. Before
staging, immediately before replacing the v1 wrapper, and again before
publishing the v2 marker, require the already activated PostgreSQL policy,
inactive Trace Store, the same root-controlled current release, live Rust
inode, direct and local HTTPS readiness, and the expected systemd identity.
This reuses the executor's database-policy guard; it never requires a v2
signature on the already-running legacy app. If an initial preflight fails,
the old wrapper is untouched, and the existing v1 emergency recovery route
remains available. A failure after wrapper replacement remains a fail-closed
partial adoption; root must inspect and repair the baseline before retrying.
There is no automatic downgrade or new outage activation command here.
Actual production v2 emergency recovery is still pending.

## DEPLOY-08g — transport acceptance parity

All five actual workflow SSH/SCP connection groups use the same exclusive
host-key source as the accepted loopback fixture: -F /dev/null,
GlobalKnownHostsFile=/dev/null, the explicitly pinned UserKnownHostsFile,
StrictHostKeyChecking=yes, BatchMode=yes, IdentitiesOnly=yes and a bounded
connection timeout. No machine/user SSH configuration or global known-hosts
file may silently authorize a different server. The final workflow check
also requires local certificate-verified HTTPS readiness for v2, through
127.0.0.1 with the actual Pandaolate TLS name, in addition to the direct HTTP,
PG_ACTIVATED, systemd and exact app/edge SHA witnesses. Curl configuration
files and proxy environment cannot substitute for these local probes.
The disposable SSH lab repeats the unprivileged remote witness and checks
that a stale SHA is refused. No production deployment or helper upgrade.
