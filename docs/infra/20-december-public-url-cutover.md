# 20 DECEMBER — ASSETS-01 and SEO-01 candidate

## Public resource URL cutover

The exact old/new mapping is in docs/contracts/public-asset-url-cutover.json.
All eighteen public CSS/JS paths now use unbranded URLs; site-ui.css is the
shared UI stylesheet. Current FALLBACK routes use /_fallback. Internal
filenames remain stable except for paid-comments.mjs. This dependency
uses a relative ES module import, so the file and public basename match
in the browser and in Node. Storage, permissions, signed filenames and
the private /var/lib/tor-fallback directory are unchanged.

The read-only preview scanned 3,299 tracked text files, identified 251
substitutions in 83 files, and produced blob SHA-1 fingerprints. The
intermediate cutover commit 76999f3151bfdb98e9a6030efd03bebd3cd9d783
matched all 83 expected after-blob fingerprints. The temporary preview
workflow and script are removed after the exact substitutions. The final
candidate regenerates the 80 grouped Nginx expressions from the updated
RIL registry, adds explicit denial checks for the old public paths and
preserves the original 494 route pairs / 497 bindings. Runtime URLs and
actual browser rendering still require exact-head acceptance.

## Signed FALLBACK rollback

New releases expose only /_fallback. The fixed trusted helper recognizes
exactly one complete old or new signed namespace, preserving the original
signed release bytes and selecting the asset probe path from the verified
immutable release. Both namespaces remain reserved from application
forwarding. First adoption refuses either already managed namespace,
and checks the target namespace's previous HTTPS response. Tests cover
mixed namespace refusal, HSTS, and a real isolated old-to-new switch and
rollback. Install the matching reviewed trusted helper before activating a
new namespace; older installed helpers are not automatically compatible.

## SEO-01: robots scope and upstream proof

Do not change SEO runtime flags or remove application noindex from private,
denied, error, disabled or unverified pages. Preserve the two internal
fallback noindex responses. The clean-install loopback/staging template
ops/install/pandaolate.conf deliberately retains blanket noindex until
public SEO activation is explicitly accepted; its installation acceptance
contract remains unchanged.

Run python3 tools/audit_seo_edge.py --check-candidate in CI. The same tool
without flags reads nginx -T on the actual VPS and emits fixed categories,
never configuration or header values. Unreviewed robots overrides, header
suppression, and header filters in included or unrelated vhosts require
scope review; a clean inventory alone is not live HTTPS proof. The actual
public vhost is not available in Git. Its blanket noindex removal remains
an explicitly reviewed VPS step, after checking public and protected Rust
responses and preserving HSTS and rollback. The disposable Nginx fixture
checks the raw X-Robots-Tag header list and HTML for indexable 200 and
private 401, rejecting duplicate inherited headers. No production config,
SEO flag, main branch, or installed helper is changed by this PR.
