# CORE-002/008 — private Panda intake

Depends on TOR #2184 and Lalalalendia/panda-bot#6. Scope: claim/commit only.
No public routes, no Telegram sender, no user/account binding or moderation.
Reuses existing fenced poll SQL, SHA-256 digest pattern from
`crates/accounts/src/services/security.rs`, AES-GCM encrypt/decrypt
primitives copied from `crates/storage/src/services/crypto.rs`, and the
existing bounded shared PostgreSQL pool.

The API matches Panda's proposed v1 contract. A key's digest selects the
provisioned bot principal; scope comes from TOR, not from caller authority.
Every state change rechecks the credential under a principal row lock.
Rotation replaces the digest, revocation disables the principal, and a
separate disabled stream cannot claim/commit. No raw service key in PG.

Events are limited to 50, ordered IDs, and a bounded HTTP body. Unknown
or foreign event families become encrypted diagnostic markers, not actions.
Promo admits both `poll` (aggregate updates, including anonymous results)
and `poll_answer` (individual answer updates); the other profiles redact
both to diagnostic markers. This only preserves the inbox event, not
permission to consume, persist individual voters, or launch a poll.
Known event payloads are encrypted with an independent AES-256-GCM key,
fresh 96-bit nonce and AAD containing version, bot, profile, stage and ID.
Envelope PDI1 = 4 byte version + 12 byte nonce + ciphertext/tag.
The SQL 8 MiB cap applies to sealed bytes, including encryption overhead;
a marginally oversized batch is rejected without advancing the cursor.
A smaller poll batch must be used for recovery. No business effect occurs.

Runtime defaults off. Explicit TOR_PANDA_INBOX_ENABLED=1 also requires
authenticated PG, TOR_PANDA_INBOX_KEY_V1 (separate random 32-byte unpadded
base64url key) and TOR_PANDA_INBOX_SOCKET (absolute private socket path
ending panda-inbox.sock). Operator provisions the directory with no world
permissions or group write; group inheritance must be configured for Panda.
Never unlink a pre-existing socket automatically. No TCP fallback.
Listener startup errors disable only the integration. No production config
or principal is created in this PR. No production enablement until key
backup/rotation, retention, consumer authorization, quotas, deployment
ACLs and live acceptance are complete. Do not lose the encryption key.

The PG CI test uses the real private Unix socket, restricted TOR role,
wrong key/scope, stale receipt, encrypted persistence and live revocation.
