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

## Crawler diagnostics (separate opt-in, no admission changes)

Google common Googlebot/GoogleOther: verified forward/reverse DNS under
googlebot.com; YandexBot: yandex.ru, yandex.net, yandex.com; Bingbot:
search.msn.com. Exact suffix boundary and matching original IP required.
Sources: Google common crawler documentation, Yandex check-yandex-robots,
Bing how-to-verify-bingbot. An unknown DNS response remains unknown.
A DNS match establishes provider origin, not indexing or privileged access.

Provision a separate tor-seo-crawler user/group (not adm, tor-security,
postgres or tor-deploy), root-owned /var/log/tor-crawler mode 0750 group
tor-seo-crawler, empty claims.log mode 0640 root:tor-seo-crawler.
Use a dedicated mounted volume of at most 40 MiB; hourly rotation of at most
seven plain 4 MiB rotations. Rotation is not a hard quota. Install the
crawler-logrotate rule with an hourly execution schedule. Reject symlinks,
extra ACLs, incorrect group membership or a non-direct-peer ingress.
Provision /var/lib/tor-seo/crawler-private mode 0700 owned by
tor-seo-crawler, on a separate mounted volume of at most 8 MiB, and
/var/lib/tor-seo/public/crawlers mode 2750 tor-seo-crawler:tor-seo-read.
Install crawler_verify.py and the two units from the reviewed SHA as
root-owned files. The web process has read access only to the summary.
Existing tor-security-report.service remains network-isolated.

Only after independent admission, install crawler-collect.conf as
/etc/nginx/tor-crawler-enabled/collect.conf (root-owned directory 0755,
file 0644). Validate nginx -t, reload, run one collector, verify privacy,
permissions, rotation and resolver behavior before enabling the timer.
Use the trusted local resolver, not a DNS-over-HTTP service or arbitrary
provider endpoint. No DNS on the HTTP path. At most 32 new DNS identities
per 15-minute run, 4s per child, 4096 cached provider/address pairs.
Positive cache 6h, mismatches 1h, unavailable 15m; expired entries pruned.
Only bounded aggregate counters for the previous hour are published; no
addresses, hostnames or URLs in the public report. Malformed/truncated or
over-budget inputs indicate partial coverage; absence of claims is not
evidence of complete collection. Claims outside the three supported agents
are not verified by this exporter. Disable timer/remove optional include
and reload for rollback; no change to EDGE/SECURITY schemas or bans.
