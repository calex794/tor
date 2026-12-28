# DROP-U1p: opt-in verified selected chapter source

Refs #1613. A separate PgSelectedChapterSource implements only the trusted
VerifiedChapterSourcePort. It reuses the canonical SINGLE registry, release,
manifest and AES-GCM opener, not a new decryptor or a bearer grant. Existing
PgPrivateDelivery construction and all normal startup call sites are unchanged.

The selected source uses one bounded deadline for registry, selection,
SINGLE or exact PACK Range, existing authenticated decryption and selection
recheck. A changed generation (even PACK -> SINGLE -> same PACK), incorrect
range/digest, absent key or unavailable selected PACK returns an error.
No automatic fallback: explicit rollback advances the generation and selects
SINGLE. C/D must still check exact reader authority before and after the
source returns. It cannot provide a URL, key, entitlement or whole PACK.

Real disposable PG18/MinIO proof goes through the actual C current FREE
authority and G source. It checks canonical text from SINGLE and PACK,
selected PACK failure despite retained SINGLE, real Range with injected
two-generation ABA race, and successful explicit rollback. This is not
a live HTTP/Layer, paid-grant, source-worker or retirement cutover.

Independent activation reproof, narrow rollout fence, all consumers,
production recovery, retention and old signed URL expiry remain required.
