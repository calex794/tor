# S3-ADMIN-03a1 / G-09: coherent FREE startup client

This independent prerequisite does not consume any stopped admin profile.
It preserves the existing environment opt-ins and provider/credential chain.

## Startup inventory at main a1898022

- FREE SINGLE author, reader and AUTH-READ guest-prefix: auth_startup,
  guest_prefix_bootstrap. PACK HTTP reader, PACK import, candidate writer,
  planner and cutover: auth_startup and drop_pack_bootstrap. Six separate
  calls to aws_config::load_defaults previously constructed these adapters.
  All now derive from one validated FREE bucket and one SDK client config.
- PAID publisher, signer and G-09 inventory/operator/scheduler now share
  one PAID startup snapshot. Previously two SDK configurations were loaded
  when both grants and the operator were enabled. G-09 alone does not load
  the content keyring or enable delivery; neither feature alone implies
  author publication or scheduling.
- Private covers and optional separate public CDN bucket share a cover
  store in main; cover worker and HTTP consume its Arc. Preserve isolated
  CDN origin and capability, not a bucket rename.
- S023 chapter import staging has its own private bucket and SDK client;
  PACK-direct import uses the FREE writer separately. Both must eventually
  be included in the same request/job-scoped generation bundle.

Client cloning shares SDK configuration and credential provider. It does
not freeze refreshable AWS credentials, prove provider policy, switch
credentials at runtime, or bind all capability families to one admin row.
No HTTP or database activation, new dependency or migration. The existing
default-off flags, schema probes and separate buckets remain unchanged.
Run complete feature-matrix and real PG18/MinIO regression before merge.

## S3-ADMIN-03a2 — PAID startup composition

The shared PAID snapshot remains distinct from FREE, covers/CDN and staging.
No SDK load when both PAID grants and G-09 are off. Keep the existing
grant, author, S3-only, G-09 operator and scheduler checks independent.
Main delegates grant/author construction to the PAID startup module;
G-09 clones only the store, not the content keyring. No provider changes,
new feature flags, production migration, runtime activation or credential
pinning. Existing SDK refresh behavior remains in place.

## S3-ADMIN-03a3 — auxiliary capability construction

Move the already shared private cover/public-CDN adapter and private S023
staging adapter into dedicated startup constructors. Main retains the exact
feature/environment/worker checks and shares each adapter via its existing
Arc. Each enabled capability constructs its own SDK client as before; no
cross-capability cache, no merged buckets or permissions. CDN still uses
its separately validated bucket/origin and lifecycle opt-in. The import
staging adapter still stores only private staging; publication uses FREE.
All four S3 capability families now have explicit composition boundaries;
main does not load an SDK configuration directly. This extraction changes
neither the number of cover/staging SDK loads nor the live activation state.
