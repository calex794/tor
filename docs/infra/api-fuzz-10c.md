# FUZZ-10C — session and password-reset state sequences

Base: 387f731e12c65e08ea1115e0ab32c064cf93a7a5. This independent package extends the existing
`credentials_pg` ignored-test binary, already invoked in both mandatory
isolated PostgreSQL workflows. No new workflow or fuzz engine.

The independent state model tracks synthetic owner/foreign accounts,
credential generation, live sessions and live reset proof. Each of two
sequences has 24 deterministic controls plus 24 seeded commands, with a
repository-level readback after every transition. Production methods
exercise credential CAS, renewal, owner-only revocation (including
self/others), proof supersession, expiry, replay and reset invalidation.
The test refuses any URL other than the existing exact loopback fixture
before connecting. The only direct writes are scoped synthetic clock
fixtures for expiry; no actual passwords, mail, external traffic or
production data. Password hashes are synthetic repository-level values;
this is not Argon2 or HTTP authorization evidence.

Run evidence must show FUZZ-10C_OK and passing exact-head integration CI.
This is model-based PostgreSQL integration, not a coverage-guided target.
The existing isolated libFuzzer work continues separately. No production
code, dependencies or deployment changes.
