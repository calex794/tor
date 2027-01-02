# F56 — Admin/test verified inbox evidence

A narrow server-only consumer of the existing encrypted Panda inbox.
No new socket, HTTP route, polling job, role, binding or login grant.
Only an operator-selected Target (Admin/test bot and one positive private
chat) is accepted. A message must originate in the matching private chat
from the same non-bot Telegram actor; forwarded and via-bot messages,
group context, malformed text, foreign actors and arbitrary callbacks
are not consumed.

Provisional test grammar: /start panda_link_<opaque 43-character token>
attaches the candidate; /confirm_link <same token> is a separate explicit
private message. Both use a challenge already issued by TOR. The digest,
not the cleartext, reaches the SQL adapter. The token must not be echoed,
logged or embedded in public URLs; final bot/web UX must show the exact
pair and confirmation instructions without exposing the token to others.
This grammar is not enabled in the ordinary command registry.

The atomic finish locks the live service principal, shared account
authority and exact test stream, then the exact persisted ciphertext.
The existing F56 operations recheck the original live administrator and
browser session, challenge lifetime and candidate. The new evidence
fields require a later update ID for the explicit second action; no
duplicate or reordered event can stand in for it. Recognized stale
commands are terminally ignored. Accepted/ignored event removal commits
together with any challenge change; unrelated messages remain pending.
The consumer never creates a binding, grants consent, or verifies a password.

Next: bounded test polling/consumer runner and private command UX,
web challenge issuance/review and final POST wired to the existing
password proof (including a check of these evidence fields), privileged
revoke/change, retention/audit, production and both-direction acceptance.
