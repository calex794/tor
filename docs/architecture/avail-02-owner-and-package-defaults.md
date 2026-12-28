# AVAIL-02: owner settings and package browsing

The owner requested available product functionality without separate mandatory
environment opt-ins. This slice changes two accepted product surfaces only.

- `TOR_LAYER_PAGES_ENABLED`: absent/1 enables published package storefronts
  and the authenticated reader's own terms and library link. Explicit 0 or an
  invalid value disables them. The book detail purchase alternative uses the
  same policy. Checkout still requires explicit paid and Layer checkout
  approval. Reading still requires configured private delivery and the
  existing reader gate, live entitlement and age checks. A financial stop
  must not erase already purchased terms from the user's library.
- `TOR_S020_ACCESS_EDITOR_ENABLED`: absent/1 enables the existing owner
  settings. Explicit 0 or an invalid value disables GET and POST. Session,
  ownership, CSRF, Origin, monotonic CAS, pro-adult grant, lifecycle and
  cross-surface reading/finance policies remain unchanged.

This is a candidate for default-on product availability, not release
acceptance. The full current PostgreSQL, Chromium and private S3 regression
matrix is required. No financial or external service activation, database
migration, VPS changes or historical data changes are authorized by this
slice. Existing explicit 0 settings remain effective; migration of actual VPS
configuration requires separate inspection of the deployed environment.
