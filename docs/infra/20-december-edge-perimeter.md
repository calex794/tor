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

## Logs (EDGE-05)

A separate JSON access log contains only bounded route/method/class,
admission, status, limiter result, response bytes and timings. No raw
paths, queries, peer IP, credentials, UA or referrer. Review access log
inheritance and existing error_log policy: Nginx error logs can still
contain request details. Limiter log level is info; review the production
error log threshold. Require restricted permissions and seven-day retention
without duplicating Ubuntu's existing logrotate rules.

## Acceptance and adoption

Generated-file and architecture checks plus a real disposable Nginx fixture
with a counted upstream are required. The fixture is not the actual Rust
application, real TLS, a load benchmark, or the live VPS audit. Existing
fallback/managed-edge tests and all application authorization checks remain.
The separately agreed 52 NEVBU scenario transfer is still pending; do not
count new local cases as that transfer. No release script installs these
includes. First adoption requires reviewed vhost hash, retained headers,
`nginx -t`, reload/rollback and public HTTPS checks. No production changes,
no main merge, no claim of enforced live limits. ASSETS/SEO/VPS tasks remain
separate.
