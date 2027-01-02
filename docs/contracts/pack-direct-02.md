# PACK-DIRECT-02/03 — real browser protocol witness

Predecessor: [#2209](https://github.com/calex794/tor/pull/2209), merged into
main at `3cf2b5852012d6ae2f6d490f0508eb1b00110375`. Its complete Integration CI
25/25 includes the actual MinIO signed Range test (job 164866080316):
exact/replayed request 206 with expected ciphertext; missing Range 400;
conflicting duplicate, neighbor/full/expanded, query override and expired
capability 403; altered If-Range returns only the exact authorized bytes.
That is MinIO evidence, not Yandex approval.

## Consolidated experiment (#2227 + #2228)

Both fixtures share one browser verifier in `tools/pack_direct_browser.cjs`.
The synthetic three-member PACK tests the middle frame and real neighbor
Range; the existing PG18/MinIO catalog fixture uses the registered SINGLE
DEK opener for a synthetic chapter and strips the SINGLE URL. Both require
actual browser 206, exposed headers, exact lengths/digests, canonical edition
AAD, bounded AES-GCM/gzip/UTF-8 decode and negative controls. The verifier
accepts explicit fixture kinds, normalizes the synthetic key only inside Node,
and never sends a KEK or wrapped key to Chromium. Both Node subprocesses
receive only an allowlist of browser lookup environment variables. The paid
E2E lane runs serially and requires `PACK_DIRECT_BROWSER_SYNTHETIC_OK` and
`PACK_DIRECT_BROWSER_CATALOG_OK`; the second fixture is embedded in the
existing catalog acceptance path. Local response mutation and CORS denial
are not substitutes for raw provider enforcement.

## Standalone synthetic fixture

The existing paid E2E lane has real Chromium, Node, and private loopback
MinIO with CORS allowed only for `http://127.0.0.1:3098`. Add one ignored
test to the existing paid suite, without changing CI infrastructure or
production reader code. It creates a separate **disposable MinIO** bucket,
uses the production AES-256-GCM/gzip sealer and PACK builder with three
synthetic editions, independent whole-PACK verification, and the locked
SDK signed Range for the middle frame. The Node witness unwraps only the
chosen edition DEK with a synthetic KEK. Chromium receives no KEK, storage
credentials, neighboring DEK or full PACK capability.

Chromium visits a minimal loopback document with a fixed CSP and sends
credential-free CORS GET directly to MinIO. The expected positive result:
exact 206, exposed Content-Range and Content-Length, bounded ciphertext,
SHA-256, AES-GCM authentication, bounded gzip/UTF-8 decode and plaintext
SHA-256; exactly one browser-observed GET and no HEAD on the positive path.
The test refuses a different origin, redirects and cookies. No URL or
secret is recorded. The negative cases check missing/neighbor Range,
incorrect response metadata, wrong cipher/plaintext digest, wrong DEK,
nonce, AAD and edition identity.
Browser denial by CORS is not provider authorization proof; #2209 raw
negative controls remain independently mandatory. This witness is not yet
the production JS decoder, live TOR shell, or C/D/G grant assembly.

Run in the existing isolated paid E2E environment:

```sh
cargo test -p tor-web --features s3-paid,s3-free --test paid_grants_s3_pg -- \
  --ignored --exact pack_direct_browser::pack_direct_02_chromium_range_and_webcrypto \
  --nocapture
```

A missing browser-visible Content-Range is a failed acceptance, not a
reason to remove metadata checks. A provider may expose headers differently
from MinIO. The test only observes the initial GET and HEAD; it does not
certify zero CORS OPTIONS, SDK retries or actual provider cost.

## Remaining provider gate

Run PACK-DIRECT-01 on a dedicated empty never-versioned Yandex probe bucket
with its own scoped credentials, under the existing FND-02 operator
procedure. Validate actual production virtual-host addressing and CORS:
GET and Range request header, exposed Content-Range/Content-Length,
no redirects; verify actual 206 bytes, provider negatives and expiry.
Do not modify `tore` or enable a production path to obtain test evidence.
The browser test here is MinIO only and does not replace that gate.

Next: if provider proof succeeds, design a distinct range grant schema
and reuse the existing production browser verified ciphertext/AEAD decoder,
live authorization and exact placement-generation fence. Maintain
same-origin delivery for restricted/unsupported variants and all unproven
providers. Keep #2196 independent. No automatic prefetch, range merging or
PACK cutover yet.
