# AUTH-UI-03b — email and claimed-handle login admission

Status: accepted in main via [#1371](https://github.com/calex794/tor/pull/1371), merge commit `8d6ea589b6ca67c178ad956f1563a1adeaed47ab`. Combines AUTH-UI-03a (#1345), private admission (#1378), HTTP/UI and browser coverage, on merged profile privacy (#1365). #1345 is merged; #1378 is closed as superseded and its exact head remains an ancestor of main. No new schema or deployment.

## Product contract

- Signup still accepts email and password; a handle is claimed separately in settings.
- Both login aliases enter the same existing POST /login route and password worker. Keep the existing form field name `email` for compatible clients; the login input becomes text with username autocomplete. Registration and password reset retain email input.
- Existing email-only accounts and legacy email normalization remain valid. Public name is never a login alias.

## Admission and privacy

1. Preserve same-origin, CSRF, honeypot and bounded credential validation. Charge the verified peer before database alias lookup. Never create a global loopback counter.
2. Keep the existing submitted-identity key and public 429 behavior independent of lookup results. Normalize both namespaces; an unknown valid handle receives the same treatment as an unknown email.
3. After resolving the alias, enforce an additional shared internal account attempt budget across both aliases. A private canonical key must not be returned or logged. Do not expose a distinct public 429 or Retry-After solely because that shared bucket is exhausted: doing so would create a cross-alias linkage oracle for a guessed private mailbox. Use generic credential rejection and bounded equivalent password work. Review migration/compatibility of existing attempt counters and fail closed on storage errors.
4. Unknown identities must still perform bounded dummy password work. Evaluate timing differences, disabled/locked accounts, lookup failure and worker saturation. This design does not claim cryptographic elimination of all timing side channels.
5. The existing spray source lock is independent of the submitted-identity limit. Count submitted identities, including dummy-check rejections, not a canonical mailbox, because the source-lock threshold is public. This can count a mailbox and handle twice in source diversity, but the private account budget caps their combined real password checks. Diagnostic observations remain keyed and may correlate resolved accounts internally.
6. Revalidate the requested alias and password hash under the account lock during session issuance. Reset successful-attempt counters only for the authenticated identity/account; examine ordering and transaction failure so stale proofs cannot clear another account's budget.
7. Existing diagnostic telemetry must remain opt-in, keyed and bounded; no raw mailbox, handle, password, cookie or hash in logs or response bodies.

## Accepted repository and HTTP behavior

- Reuses the existing atomic `auth_attempts` storage with an independent hashed user-ID namespace and separate unresolved-identity fallback. The public submitted key remains byte-for-byte unchanged.
- Both private and proven submitted counters reset within the transaction that revalidates the alias/password hash and issues a session. Stale proofs and insertion failure cannot reset either counter.
- Tests exercise key separation, concurrent attempts at the limit, a stale alias, rollback on duplicate session token and successful reset. HTTP now invokes this budget before password verification; denied or unknown identities use bounded dummy work and return the same generic 401. Public submitted counters and source limits retain 429 responses.
- The private budget starts with a new hashed namespace on upgrade; existing per-submitted-identity counters are preserved.
- The disposable PostgreSQL HTTP test is explicitly invoked by the runtime acceptance script. Existing browser coverage exercises the claimed handle in the modal.

## Acceptance contract

- Disposable PostgreSQL + HTTP: email and handle success, case normalization, old no-handle accounts, mismatched and stale alias, password rotation race.
- Mixed wrong-password attempts cannot obtain two independent account password budgets; multiple IPs do not bypass the account budget. Unknown identities receive the same public credential failure as known identities. Test shared-bucket linkage attempts without asserting impossibility of all timing attacks.
- Existing public peer/identity budgets, spray mode, no-store, CSRF, honeypot, bounded worker and audit semantics remain intact.
- Browser: same two-field login form on standalone/modal pages, username autocomplete, handle submission, email-only registration/recovery; passwords cleared as before.
- Exact-head Repository rules and full Integration CI, then post-merge acceptance. No production migration/deployment.

## Acceptance evidence — 2026-11-29

- Accepted branch head `fd189ee1900d7bb1e2485ef0f42d6b4df1cbd76e`: [Integration CI](https://github.com/calex794/tor/actions/runs/46198885671) 23/23, [Repository rules](https://github.com/calex794/tor/actions/runs/46198885686) SUCCESS. The first run failed one unrelated exposure-ingest HTTP assertion (503 instead of 204); the second attempt passed all 12 exposure tests without a code change. This does not establish that the intermittent failure has been eliminated.
- Merge commit `8d6ea589b6ca67c178ad956f1563a1adeaed47ab` has the identical Git tree. [Post-merge Integration CI](https://github.com/calex794/tor/actions/runs/46210648990) 23/23 on attempt 1; [Repository rules](https://github.com/calex794/tor/actions/runs/46210648966) SUCCESS.
- The post-merge foundation log records `auth_03_login_alias_is_rechecked_under_account_lock` and `login_budget::auth_03_shared_account_attempts_and_atomic_reset` as passed. The commerce and foundation logs record the real HTTP spray guard test as passed; Chromium records `TOR_AUTH_DIALOG_BROWSER_OK`.
- The public submitted key retains its 8-attempt / 600-second limit; the additional private account bucket shares 8 attempts / 600 seconds across resolved aliases. Verified-peer limits are unchanged. Successful login clears the authenticated submitted bucket and the account bucket, not every other submitted alias bucket.

This acceptance establishes repository and disposable PostgreSQL/browser behavior, not VPS rollout, external mail delivery, mailbox ownership verification or elimination of timing side channels. Mail activation, historical privacy repair and guest-prefix publication have independent acceptance gates. Do not reopen or independently merge superseded login branches.

