# S3-ADMIN-03a1 / G-09: coherent FREE startup client

This independent prerequisite does not consume any stopped admin profile.
It preserves the existing environment opt-ins and provider/credential chain.

## Startup inventory at main a1898022

- FREE SINGLE author, reader and AUTH-READ guest-prefix: auth_startup,
  guest_prefix_bootstrap. PACK HTTP reader, PACK import, candidate writer,
  planner and cutover: auth_startup and drop_pack_bootstrap. Six separate
  calls to aws_config::load_defaults previously constructed these adapters.
  All now derive from one validated FREE bucket and one SDK client config.
- PAID publisher and signer already share a store and content keyring in
  main; G-09 inventory/operator/scheduler independently builds a PAID client
  in g09_bootstrap. Remains a separate next slice.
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
