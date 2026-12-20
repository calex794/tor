# ASSETS-01 / SEO-01 — reviewed public URL cutover

The exact mapping is in public-asset-url-cutover.json. Remove the newboo/tor
prefixes from eighteen public CSS/JS URL paths; use site-ui.css for the shared
UI stylesheet (site.css already exists). Rename the public fallback namespace
to /_fallback without changing the existing private on-disk fallback directory
or binary assets. No changes to application identity, CSS classes, compiled
asset source names, storage, encryption, or permission policy.

The preview workflow has read-only repository permissions and produces the
exact tracked source patch and blob IDs for review. It does not publish or
deploy any source. The preview is not the final cutover; actual edited routes,
references, generated EDGE include, signed fallback probes, and exact-head
acceptance are required. The temporary preview workflow is removed from the
final candidate. Do not count this preview as a completed task.

SEO-01 is separate from changing SEO runtime flags. Do not remove application
noindex from private, denied, error, disabled, or unverified pages. Preserve
fallback noindex and upstream robots headers. The live vhost's blanket header
and all inherited/include contexts must be audited before a guarded change.

## SEO-01 header review and proof

Run `python3 tools/audit_seo_edge.py --check-candidate` in CI; run the
same tool without flags from a complete pinned checkout on the actual VPS
before reviewing changes to the site. The latter reads nginx -T only, emits
fixed categories and no header values or config. Any non-reviewed robots
override or upstream header suppression anywhere in the dump requires scope
review, including unrelated vhosts and included fragments; do not interpret a
clean inventory as effective inheritance or live HTTPS proof. Preserve the
two exact internal fallback noindex documents. The disposable Nginx fixture
checks the exact raw upstream X-Robots-Tag list and HTML for indexable 200 and
private 401, rejecting duplicate inherited headers. The live blanket header
is outside the Git repository and remains an operator-reviewed VPS change.
