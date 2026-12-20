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
