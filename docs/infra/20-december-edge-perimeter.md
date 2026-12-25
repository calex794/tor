# 20 DECEMBER — EDGE-01–05: candidate, not VPS activation

Based on the accepted joint #2008 tree. The existing actual HTTPS vhost must
be reviewed separately; the home-ingress example describes a different
topology. Do not copy it over the current VPS config.

## Route perimeter (EDGE-01/02)

The checked-in http include is generated from the reviewed RIL registry and
binding inventory. Run `python3 tools/generate_edge_routes.py --check`;
`--write` is an explicit regeneration after a reviewed route change.
Actual Rust registrations and classifier must match. The existing RIL
governance tests remain mandatory. 494 registered method/path pairs,
490 admitted shapes, 4 explicit edge-only
denials. GET also admits HEAD. The app still validates every parameter,
resource, authorization, CSRF, live session, role, owner and signed grant.
The route gate does not determine whether a book or other resource exists.

Only the sole public proxy location may include nginx-proxy.conf. No alternate
public proxy locations or server-level proxy bypasses. Keep the existing
managed fallback exact locations and local ACME/TLS config separate. Deny
unknown shapes, methods, scanner signatures and health/ready/metrics before
the application. The honey trap is stopped at the edge; its telemetry moves
to the scanner-candidate class. Preserve the existing application denial
contract for the legacy chapter read endpoint, the protected operator/admin
routes and the exact authenticated Postbox relay. No public internal prefix
exception. No blanket prefix /assets or /api allow. A wrong method now gets
404 at the public edge rather than a possible application 405. Nginx matches
its normalized URI; URL encoding, redirects, callback and static asset
compatibility must be checked before activation.

## Rate limiting and traffic classes (EDGE-03/04)

The existing proposed 6 requests/s (burst 80) per direct peer and 1 request/s
(burst 8) for login/register POST are observation-only. No enforcement and
no exemptions based on a client-supplied User-Agent or forwarding header.
Confirm the actual real-IP trust chain before using these limits. NAT,
crawler and reader bursts must be reviewed before a later explicit switch.

Scanner signatures, unmatched requests, self-claimed crawlers and other
admitted traffic have separate bounded categories. A User-Agent claim
does not prove crawler identity and other admitted traffic is not proof of
a human reader. No IP reputation lists, external DNS requests, or bans.

## Logs (EDGE-04/05)

A separate JSON access log contains only bounded route/method/class,
admission, status, limiter result, response bytes and timings. No raw
paths, queries, peer IP, credentials, UA or referrer. Review access log
inheritance and existing error_log policy: Nginx error logs can still
contain request details. Limiter log level is info; review the production
error log threshold. Require restricted permissions and seven-day retention
without duplicating Ubuntu's existing logrotate rules.



On the host the operator can use the existing report command.

```sh
python3 tools/security_log_report.py --edge --minutes 15
```

The EDGE mode reads only tor-edge.log and refuses the IP option. It reports
counts, bytes, 5xx, actual and simulated rejections, request and upstream p95
per traffic class. Missing upstream samples stay null. Malformed records and
forwarded denials fail the command. No untrusted values enter dimensions.
Keep the source log restricted even though this format omits identity.
Verify the host rotation policy covers this file exactly once.

## EDGE-02 and acceptance

Run `python3 tools/edge_governance.py --candidate` on a complete checkout.
The test composes the dedicated loopback template in memory, retaining
its private diagnostics and staging noindex. No production config is written.
The ordered registry and classifier indexes, route costs, Axum bindings,
RIL guard evidence, Nginx map and expected placement of the route check
are verified together. A stale record still fails the TOR contract.
The signed FALLBACK includes remain separate from the perimeter.

For a proposed dedicated site file use `--vhost /restricted/site.conf`.
One http-level /etc/nginx/tor-perimeter/nginx-http.conf include precedes
the managed FALLBACK map. The sole public proxy must include
/etc/nginx/tor-perimeter/nginx-proxy.conf before the managed proxy snippet.
The local-only exact /readyz location remains mandatory for HTTPS release
verification. The parser rejects additional locations, dynamic changes
to forwarding, unexpected trust rules and alternate proxy destinations.
It checks the site topology against repository snippets. It does not read
arbitrary local includes or prove that the installed bytes match them.
Do not pass a concatenated nginx -T dump as a single site.

The repository rules cover ordered dispatch and mutation cases. The
disposable Nginx fixture exercises exact, longest prefix, ^~ and first regex
selection, explicit method denials, the signed callback shape, all admitted
method/path samples, local fallback, and separately dry-run and enforced
limits. The deployment VM also starts a second disposable Nginx on loopback,
preserves TLS verification and compares asset responses with the real
production-profile Rust process on PostgreSQL. The admin/owner, CSRF, relay,
write and rate policies remain checked in RIL-08 and the Rust tests.
Operator diagnostics keep their independent authentication boundary.
No new web endpoint exposes reports, raw logs or configuration.

## Managed release integration (I-11 / S061)

The v2 builder composes `ops/edge/nginx-http.conf` followed by
`ops/fallback/nginx-http.conf`, and the corresponding proxy files, into
the existing signed `nginx-http.conf` and `nginx-proxy.conf` entries.
The manifest layout and signing namespace are unchanged; old signed v2
bundles remain verifiable for rollback. New bundles require both fragments.
The same immutable managed edge pointer switches the perimeter and fallback
together. Do not separately install `/etc/nginx/tor-perimeter` over the
composed includes: it would duplicate maps, log formats and zones.
The isolated split topology above remains a standalone source-level audit.

First adoption inserts only the managed includes and any missing exact
loopback-only readiness/health locations, refusing alternate public
locations or unsafe pre-existing diagnostics. An explicit site-level
access log is preserved inside the proxy so the bounded EDGE log does not
replace it through Nginx inheritance. Review the real site's TLS includes,
real-IP trust, logging and permissions before adoption.
Rate limiting stays in dry-run. Legacy v1 deployments still require the
one-time approved v2 bootstrap; PR CI does not activate a live VPS.

## Production prerequisites, not performed by CI

1. Confirm the deployed SHA, Ubuntu update and reboot requirements, recovery
   access and usable backups. Record the current TLS site hash, actual include
   paths, proxy trust, logging permissions, free space and rollback files.
2. Run the existing release checks on the final main SHA. Verify the trusted
   edge helper supports both signed fallback namespaces before changing URLs.
   Keep the signed app, fallback and matching perimeter map together during
   switch and rollback. The previous map cannot serve renamed asset paths.
3. Review the real site and inherited settings. Compare installed includes
   byte-for-byte with the approved candidate. Retain the local readiness
   exception, TLS/HSTS, staging noindex and private responses. Verify with
   nginx -t, the existing RIL exposure audit and the scoped SEO audit.
4. Only with separate approval, apply changes following the existing managed
   rollout. Verify local and external readiness boundaries, public asset
   delivery, authenticated pages, sitemap and fallback. Roll back all affected
   pointers and the perimeter configuration together on a mismatch.
5. Review the observation window before enforcing any limits. Follow the
   [S060 activation gates](../contracts/seo-policy-v1.md) separately. A clean
   local audit never authorizes indexing or activation.
