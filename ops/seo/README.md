# SEO-AUTO-01 — separate opt-in operator import

No deploy hook or activation is added by merging. The timer only retrieves
GitHub Actions measurement artifacts; it never deploys, writes GitHub,
accesses PostgreSQL, or contacts a search engine. Existing manual imports
remain available as a fallback, not a second automated writer.

Install reviewed files of the same accepted SHA: tools/seo_capacity_import.py,
tools/seo_evidence.py and tools/release_ancestry.py into
/usr/local/libexec/tor-seo (root-owned 0755 directory, files root-owned 0644).
Create a dedicated unprivileged tor-seo-evidence system user/group, a
tor-seo-read group for the web process, and the operator-managed
/var/lib/tor-seo/public directory. The web process must have read/traverse
access only. Create /var/lib/tor-seo/public/capacity-auto owned by
tor-seo-evidence:tor-seo-read, mode 2750; the parent must not be writable
by the import service. Do not grant the service membership in adm, postgres,
tor-deploy or access to SSH keys. Check existing ownership/ACLs before making
any changes. Bound the writable directory by an operator-reviewed quota.

Use a separately issued read-only GitHub credential limited to calex794/tor
(Actions read, Contents read, Metadata read); store in root-owned
/etc/tor-seo/github.token mode 0600. No repository write or deployment token.
The service uses systemd LoadCredential. Never put the token in Git or a
command line. Install the two units from this directory, check
systemd-analyze verify and one service execution before enabling the timer.
Disable the timer to roll back. The default schedule is daily at 06:37 UTC
plus up to five minutes of jitter; this also works after a scheduled run
completes late. No connection is held by the web app.

Only successful named tier jobs on the reviewed workflow's main history
are eligible. A successful 200k job is retained even if the 1m job fails.
The importer checks exact producer run/attempt/SHA, current main ancestry,
artifact provenance, digest, bounded ZIP inventory, before/after headers,
and existing capacity markers. Retains the latest two observations per
tier, at most six, by completed job time. Rejected evidence never creates
a successful sample. Scans at most 20 recent completed runs, downloads at
most six new artifacts each day; older verified results are preserved.
The panel labels automatic and manual measurements separately and warns
if the poll is stale. No production capacity or real-provider delivery
is certified by these samples.
