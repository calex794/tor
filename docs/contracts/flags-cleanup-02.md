# FLAGS-CLEANUP-02: paid author shorthand and retired FLOW inventory

Stacked on FLAGS-CLEANUP-01. No new runtime variable.

## Modern paid publication

Normal modern publishing profile can omit
TOR_PAID_AUTHOR_PUBLISH_ENABLED when explicitly setting:

    TOR_PAID_GRANTS_ENABLED=1
    TOR_PAID_AUTHOR_S3_ONLY_ENABLED=1

The read flag is still mandatory and independent. To stop modern
publishing, set S3_ONLY_ENABLED=0 (with the old author selector absent);
existing grants remain available. Explicit historical author values keep
their previous meanings. A contradictory explicit author=0 + s3_only=1
fails startup. Grants never imply author writes, and author writes never
imply grants, selected reader, tariff worker, purchases or PACK cutover.
Storage, encryption, authentication, PostgreSQL and S3 requirements are
unchanged. No migration or switch of existing content.

Canonical production names: 28 original, 26 after mail shorthand,
25 after modern author shorthand. All 28 accepted names remain for
compatibility; the old author flag is still meaningful for explicitly
selecting the historical author path. Do not remove settings from a live
server before exact-head acceptance and retain rollback configuration.

## FLOW/REC retired names

Seven legacy collection toggles (including RIL single-instance) are
documented as retired under the existing retirement contract. The
existing real process acceptance deliberately sets all seven to 1 and
proves retirement behavior; this is not a new successful run.
The VPS guard continues to reject all seven, even with value 0.
Do not confuse them with the current observation collector or the two
real FLOW shadow modes. The catalog also records seven reviewed active
out-of-guard names, without admitting them into production or deleting
operator capabilities. The audit reports unresolved candidates separately.

## Acceptance and boundaries

Rust 12 selection combinations, real production guard 27 three-state
paid combinations, explicit missing grants and contradiction, complete
DROP-U profile with legacy author selector omitted, old read-only
behavior, and retired names rejected. Existing tests remain required.
No production changes. FLOW shadow switches remain until its release
acceptance, SEO preparation stays separate from public HTTP admission,
and PACK migration toggles are not retired before historical coverage.
