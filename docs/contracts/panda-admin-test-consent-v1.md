# F60 / CORE-003 / CORE-006 — Admin test consent and event creation

Dependent slice on TOR #2215; no change to already applied migrations.
Trusted internal SQL ports only. A future CSRF/Origin-protected TOR web
service must derive the session digest from the active session. Never
accept a posted session credential, actor ID, arbitrary category, body,
recipient or production scope. This is not a public HTTP contract.

- Snapshot locks the live administrator/session, exact test bot,
  active shared binding and confirmed private contact, then both settings.
  No row means paused/off and revision 0, not implicit consent.
- An explicit update supplies the exact binding and both revisions;
  each accepted change advances both revisions. Only off/immediate.
  Opt-out is permitted even if the contact is blocked or bot disabled;
  enabling is refused while the contact is not ready. Other channels,
  on-site/email settings and production are unchanged.
- Pause/off cancels pending, deferred and leased test intents atomically.
  Handoff and unknown/terminal evidence are retained. Re-enable does not
  recreate or retarget old work.
- Explicit enqueue rechecks live scope and consent/revisions. One
  request UUID per actor/bot identifies the existing intent through
  source retention, for the ledger retention lifetime. Reuse after
  relink is denied, never retargeted. A new request is provisionally
  limited to one per actor/bot/minute and one current test intent.
- Local source is PandaAdminTestNotification with empty payload.
  Source, ledger and local staging receipt commit together. The
  shared outbox's delivered_at denotes completed local staging,
  not Telegram delivery; Telegram evidence remains the ledger's job.
  Ten-minute intent expiry; existing handoff budget still applies.
  No simulated business events or real analytics/financial changes.

The rolled-back SQL fixture is registered in fresh, upgrade and
foundation runtime acceptance and exercises default-off, foreign scope,
revision conflicts, no duplicate, cancel-before-handoff, no resurrection
after source deletion, blocked/disabled opt-out, receipt after opt-out,
contact recovery and role revoke.

Remaining: real web service and CSRF adapter, verified Telegram preference
callbacks, consent audit/retention, digest/timezone/quiet hours, complete
binding/revocation flow, real Worker and user-visible test acceptance.
No production routes, automatic delivery or deployment.
