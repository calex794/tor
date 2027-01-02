# PACK-DIRECT-01 — signed Range feasibility / provider acceptance

Status: experiment only. No live TOR transport, schema, writer, planner, key,
bucket policy, migration, or deployment changes. Existing DIRECT-01–06b
(PR #2196) remains independent. Do not remove the same-origin PACK fallback.

## Hypothesis and gate

AWS SigV4 authenticates the exact HTTP Range header. The SDK locked by TOR
must actually sign that header; a presigned URL with only Host signed does not
restrict downloads to the intended frame. Pass the required header separately
to the browser. Do not use the Yandex URL query `range` as a security boundary:
Yandex documents that the HTTP Range header overrides the query parameter.

References:
- https://huggingface.co/docs/xet/download-protocol (Xet uses its own signed
  range protocol; multi-range support is not a property of ordinary S3).
- https://yandex.cloud/ru/docs/storage/concepts/pre-signed-urls
- https://yandex.cloud/ru/docs/storage/s3/api-ref/object/get
- https://docs.aws.amazon.com/AmazonS3/latest/userguide/using-presigned-url.html
  (in particular, unsigned If-Range with signed Range).
- https://docs.rs/aws-sdk-s3/1.161.0/aws_sdk_s3/presigning/struct.PresignedRequest.html

The consolidated #2208/#2209 test-only fixture uses three independently
encrypted synthetic chapters, the production encrypted PACK builder and
independent whole-object readback. It signs only the verified middle frame;
its ciphertext is checked against the exact bytes and SHA-256. It checks SDK method, exact
endpoint/path, AWS4-HMAC-SHA256, `X-Amz-SignedHeaders=host;range` after URL
decoding, and the required Range header. An independent credential-free HTTP
client must obtain 206, exact Content-Range, length, encoding and bytes.
No redirects, signed URLs in logs, or credential arguments to the client.

Negative controls: unsigned full/range, omitted Range, neighboring/expanded/
full/open-ended/suffix/multi-range, duplicate Range in both orders, query
range override, partNumber, mismatched If-Range ETag/date, wrong HTTP
method and expired signature. Conflicting duplicate Range headers must
be refused in both orders (the stricter #2208 gate). An unsigned If-Range
conditional is only acceptable if refused or **the identical authorized
frame** is returned; full or any other successful representation is failure.
Re-test a valid request after the negatives. Test expiry separately after
a valid short capability, then verify a fresh capability. These finite controls are not a formal proof for all requests.

## MinIO

The existing ignored loopback S3 provider suite invokes the added test
without changing CI infrastructure.

```sh
cargo test -p tor-storage --features s3 --test free_pack_range_s3 -- \
  --ignored --exact pack_direct_01_minio_signed_range_is_exact --nocapture
```

Use the existing disposable MinIO environment (TOR_TEST_S3_ENDPOINT,
TOR_TEST_S3_ACCESS_KEY, TOR_TEST_S3_SECRET_KEY). It creates only the named
test bucket on the isolated MinIO instance. `PACK_DIRECT_MINIO_RANGE_PASS`
is not Yandex acceptance.

## Real Yandex — manual only

Reuse the dedicated isolated [FND-02 provider prerequisites](../infra/fnd02-nonversioned-yandex-probe.md)
and existing explicit READ_WRITE opt-in. The new test refuses CI, non-probe
bucket names, enabled/suspended versioning and populated buckets. Supply
dedicated scoped read/write credentials through the external secret store,
not production credentials. Use the fixed HTTPS Yandex endpoint. No DELETE,
policy edits, bucket creation or versioning change by the test. Do not point
the test at `tore`. Synthetic objects remain for the already approved
disposable lifecycle cleanup after evidence capture.

```sh
cargo test -p tor-storage --features s3 --test drop_yandex_unversioned -- \
  --ignored --exact pack_direct_01_yandex_signed_range_is_exact --nocapture
```

Run on an approved isolated checkout, with python3 and timeout installed.
The test emits only fixed case names, statuses, and the final pass marker.
Save exact SHA, provider/region, timestamp, endpoint addressing style, policy
review and sanitized evidence. Any failed probe, including unsupported
conditional behavior or missing exact header signing, blocks direct PACK.
The manual test now signs both path-style and virtual-host-style HTTPS GETs
against the **same** independently verified synthetic object. It runs the
entire positive/negative/expiry matrix for each form. Require both
`PACK_DIRECT_PATH_RANGE_PASS` and `PACK_DIRECT_VIRTUAL_HOST_RANGE_PASS`
before the final Yandex marker. The second client only signs GET and
does not upload another PACK. Both expected destinations are derived from
the trusted fixture bucket and exact key; redirects, unexpected hosts,
ports, TLS downgrade, and non-probe buckets are rejected. The pure
destination scope self-test runs in CI without network or credentials.
See the documented URL forms at
https://yandex.cloud/en/docs/storage/s3/. Actual browser CORS and effective
production policy remain separate acceptance gates. Path-style proof
alone is not sufficient.
The GitHub test does not use external Yandex credentials. The disposable
probe policy must allow the isolated encrypted PACK prefix
`private/encrypted-packs/` with conditional PUT and independent GET; do not
widen a production policy or reuse a production bucket. No remote probe
has been performed by this consolidation.

## Next after provider proof

PACK-DIRECT-02: complete negative controls, actual browser CORS, both address
styles as applicable, retention and signed URL lifetime; no redirect or
arbitrary client-selected range. Check If-Range on each provider. Preserve
existing authorization and generation fence before/after signing.

PACK-DIRECT-03/04: use the existing independent encrypted PACK frames and
per-edition DEK; browser must verify exact Content-Range, ciphertext digest,
AEAD, bounded decompression and plaintext SHA. Unencrypted FREE Zstd packs
need a separate bounded decoder/browser decision. No keys for neighboring
frames. Restricted/marked/unsupported variants stay same-origin.

PACK-DIRECT-05–10: only combine explicitly authorized contiguous ranges;
no multi-range assumption for ordinary S3. Do not prefetch unread chapters
by default or cache entitlements. Measure actual GET/HEAD/OPTIONS, bytes,
VPS CPU/RSS and user latency before changing placement/import policy.
