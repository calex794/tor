# ADMIN-TG-001 / F60: narrow test screen

One real, default-off screen in the existing administrator shell:
`/odmen/telegram/admin-test` (GET and CSRF-protected POST). This is
not the complete four-tab Telegram management panel. Navigation integration
is deferred to the agreed admin shell revision rather than introducing a
new sidebar entry. No runtime start/stop controls or production operations.

Only explicit server configuration enables it: TOR_PANDA_ADMIN_TEST_WEB_ENABLED=1,
TOR_PANDA_ADMIN_TEST_WEB_BOT_ID and TOR_PANDA_ADMIN_TEST_WEB_CHAT_ID.
Both IDs must be positive safe integers. No real values in the repository.
The current web session and live administrator role are required, and the
repository locks and checks the exact active test binding/contact and both
revisions. The posted form cannot select the user, bot, destination, text or
production stage. No approved binding: no forms. No credentials or raw
Telegram destination in HTML. Private no-store response; no fake status.
Actions: enable, pause, revoke and enqueue one fixed synthetic message.
The message preview uses the same constant as the delivery grant.
Queue admission is not a Telegram receipt; actual execution is separate.

A late 429 after pause/revoke and re-enable may be recorded exactly but
cannot recreate old work. A durable retry-cancel barrier fences such
handoffs without erasing their receipt. Blocking a contact permits a
pause without creating a new opt-in. Existing test SQL fixture exercises
the race. Digest, quiet hours, audit, verified bot events, privileged
revoke, full panel and production activation remain separate.

Visual inventory is registered as not reviewed; do not mark accepted
without browser evidence. Only disposable PG fixtures may exercise it.

The existing foundation PG HTTP suite runs the test with fixture-only IDs
and explicit enablement, checking role, CSRF, exact session/recipient,
revisions, default-off, duplicate submission, pause and actual queue state.
It does not call Telegram or activate any runtime.

## F56 · isolated web enrollment

With the Admin test consumer flag and web target enabled, an administrator
without a matching contact may request a ten-minute challenge via POST.
Only the issue response shows the two private Telegram commands. No token
in GET, URLs or subsequent forms. The server stores its digest. The test
operator must run Panda intake with a working private listener.

Review and confirmation each check the issuing session, live administrator,
exact configured bot and candidate, expiry and two ordered inbox evidence IDs.
Final confirmation uses the existing bounded password worker, an account
attempt limit (8 per 600 seconds), scoped proof and atomic binding function.
No automatic opt-in or replacement. The disposable HTTP test now establishes
the binding through the form, encrypted inbox and password verification.
