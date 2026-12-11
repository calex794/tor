# FUZZ-02C2 — protected grant mutation campaign

Base 6214fea581f44cf5338544ef85c0b62115f9a5ce. Accepted FUZZ-02B #1736 verified 642/642
native HTTP requests and 174/174 Schemathesis examples, including
the confirmed decoded-NUL cursor defect and repair. FUZZ-02C1
#1737 is undergoing separate acceptance after formatting corrections.

Reuse the already authenticated and genuinely paying isolated S020
buyer within the S034 paid-private PostgreSQL + MinIO fixture.
The paid E2E lane executes this function through the existing
s034_paid_minio_actual_signed_get_from_postgres_purchase test.
Require exact disposable tor_ci URL and configured loopback MinIO.
No new service, network target, wallet provider, dependency, gate,
configuration or production source. Existing uploaded encrypted
text and exact PNG are used; no fictitious storage grant.

Two deterministic seeds, two grant endpoints (text and image),
six families, eight rounds: 192 generated denials. Mutate synthetic
session cookies, Origin, CSRF, invalid path identifiers, purchase
IDs and unexpected JSON fields. Expected 401/403/404/422 exactly,
no redirects/new cookies, no protected material; handler denial
must remain empty and no-store. All these branches must reject
before spending the buyer's limited signing budget. No loosening
the 12/minute limiter and no acceptance of 429 as a valid denial.

Eight controls: separate unentitled test account requests the real
reader shell and both grant endpoints, then the same three requests
after session revocation; authorized buyer receives a valid shell
and a real exact-version encrypted image grant. The existing text
grant immediately before the campaign also proves the full pipeline
works. The additional image grant consumes one buyer quota slot.
Do not claim revocation invalidates previously signed S3 URLs;
this test checks refusal of new grants.

Compare PostgreSQL buyer/outsider wallet, purchase facts, ledger,
purchased rights and first-exposure counts before and after each
group, including the valid image grant for the already exposed
purchase. Existing legal/age/refund and browser decryption tests
continue unmodified after the campaign. No real data or deployment.
Local compiler/rustfmt not checked. Actual results require existing
paid MinIO E2E lane, not just ordinary integration CI.
