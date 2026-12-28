# S036: separately gated refund rejection

Candidate implementation for existing refund requests in the administrator support workflow. No buyer refund route, policy approval, wallet credit, purchase revocation, provider refund, or payout is introduced.

- POST /odmen/finance/refunds/reject is closed unless paid checkout, administrator support refunds, and TOR_REFUND_REJECTION_HTTP_ENABLED=1 are all explicitly enabled.
- Read a current administrator session before rendering private errors or doing password work. Same-origin and CSRF validation, shared refund password-attempt budget and fresh password verification precede a separate finance.refund.reject.v1 proof.
- PostgreSQL binds the proof to administrator, current session, original request, revision and normalized reason. The request lock and proof consumption are in the same transaction. An exact repeated decision can return its existing receipt only with a valid matching proof; a pending request cannot reuse a consumed proof.
- A rejection only changes the request's terminal audit state. Existing approval and buyer route removal remain unchanged.

Migration 202999100600 adds only the rejection scope to the current session proof constraint, preserving all prior scopes. It is a provisional branch-only version, checked against the observed main and open PR migration names; recheck exact owners/versions before merging. Never edit an applied SQL file or checksum. Full isolated upgrade and runtime CI plus independent finance/release approval are still required. No persistent database or VPS activation is authorized by this draft.
