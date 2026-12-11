# FUZZ-09A — close measured PACK and delivery contract gaps

Source evidence: actual successful coverage run 48696208944, artifact
16480285223, source ae203c0367c36d4db3933c3bdefd919d0ebd4391.
The encrypted_pack passport measured 142/412 lines, comprising
provider 14/14, encrypted_pack 128/148, free_pack_proof 0/182,
free_placement 0/68. The last two are independent FREE PACK paths.
Keep the historical denominator and scope, and do not inflate coverage
by excluding files. Delivery contracts had 61/101 lines; three uncalled
functions construct grants or codec labels and two are default-deny
async trait methods. The latter remain a separate control gap.

This stacked package adds one actual libFuzzer target, not a second
engine, and strengthens two existing targets. FREE PACK calls real
verify_full_pack, placement_receipt, decode_exact_frame and
plan_after_acl on synthetic data. Positive controls build an independent
standard single-segment raw-block Zstd frame, a seek table and JSON
sidecar; structured negative controls change semantics with recomputed
synthetic digests so deeper validators can execute. No new Rust
dependency or lock changes, no actual S3, database, customer content,
keys, authorization or network. A read-plan is not an entitlement.
The raw Zstd frame construction was separately checked with local
libzstd for lengths 1, 5, 134, 255; exact Rust harness CI is still required.

Delivery grant constructors verify identities, labels, assets and Debug
redaction; encrypted PACK verifies target/member/size/namespace and
invalid length/bucket/digest. Nine targets, 60 generated starter files,
unchanged 10,000-run/30-second smoke and ASan. Existing source replay
and corpus minimization use the updated target registry automatically.
Compatibility identity intentionally changes for the new target set;
the first nine-target cache starts fresh. Earlier artifacts remain
available under their own retention. This does not claim successful
compilation, new coverage percentages, persistent cache restoration
or absence of defects until exact-head CI.

Remaining: broader valid compressed frames, boundary sizes, async
default-deny/authorization tests, private registered crypto openers,
domain invariants and all pending inventory entries.
