# FLAGS-CLEANUP-05: explicit SEO scopes

The existing TOR_SEO_MODE can now express one explicit operating scope:

| Mode | Book HTTP | Chapter HTTP | Chapter preparation |
| --- | --- | --- | --- |
| disabled / pilot | no | no | no by default |
| public | legacy book approval | legacy chapter approval | legacy selection |
| prepare-chapters | no | no | yes |
| public-books | yes | no | no unless DROP-U requires it |
| public-books-prepare | yes | no | yes |
| public-chapters | yes | yes | yes |

Named scopes refuse mixed legacy SEO flags, even explicit zero. This
prevents an apparently disabled old flag from being silently overridden.
The old public mode retains its independent approvals and prewarm
combinations. The DROP-U dependency remains mandatory when requested.
Do not enable a public scope until the separate operator/edge approval
and real proof requirements in seo-policy-v1 and AUTH-READ have passed.

New chapter scopes retain reviewed render generation, trusted origin,
authenticated PostgreSQL, FREE S3, schema checks and explicit PACK reader
for public-chapters. Chapter HTTP still requires a verified source,
authorized candidate, canonical URL, actual rendering and evidence.
No content becomes public solely because storage exists. Guest pilot
still requires its own eligible-book scope and explicit prefix selector.
The existing closed policies and reader authorization do not change.

Example future configuration after separate approval:
    TOR_SEO_MODE=public-chapters

Remove the three legacy SEO selectors from that config, retain generation
and all other required provider/reader parameters. To stop chapter HTTP,
select public-books (or prepare-chapters for prewarm without book HTTP).
Retain a tested rollback config using public + old selectors for older
binaries. Standalone legacy prewarm with book HTTP remains available.

Canonical inventory 25 -> 22 booleans; 28 accepted names still. This is
a configuration reduction, not a storage migration or authorization to
enable SEO on the VPS. Existing real PG/MinIO reader/sitemap witness
runs both legacy and modern book-only/full scopes. Rust policy tests
cover legacy combinations and conflicting inputs; the real shell guard
checks missing prerequisites and no rewriting. Full CI is mandatory.
