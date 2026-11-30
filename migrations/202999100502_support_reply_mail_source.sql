-- MAIL 5e: immutable reply eligibility captured with the original admin audit.
-- No mailbox address, text, guest capability, raw proof or backfill.
-- The message FK removes sources on account/chat deletion. The recipient
-- is derived under the existing conversation lock; no additional account
-- FK lock is acquired from the conversation-first support writer.
CREATE TABLE support_reply_mail_sources (
    event_id BIGINT PRIMARY KEY REFERENCES support_messages(id) ON DELETE CASCADE,
    recipient_user_id BIGINT NOT NULL CHECK(recipient_user_id>0),
    mailbox_revision BIGINT NOT NULL CHECK(mailbox_revision>0),
    created_at TIMESTAMPTZ NOT NULL,
    forwarded_at TIMESTAMPTZ,
    CHECK(forwarded_at IS NULL OR forwarded_at>=created_at)
);
CREATE INDEX support_reply_mail_pending
    ON support_reply_mail_sources(created_at,event_id)
    WHERE forwarded_at IS NULL;

-- Central read-only eligibility predicate for handoff, source resolution
-- and future exact final send-start. No old guest reply becomes eligible
-- just because its history later joins an authenticated conversation.
CREATE VIEW support_reply_mail_ready WITH (security_invoker=true) AS
SELECT s.event_id,s.recipient_user_id,s.mailbox_revision,s.created_at,s.forwarded_at
FROM support_reply_mail_sources s
JOIN support_messages m ON m.id=s.event_id
JOIN support_conversations c ON c.id=m.conversation_id
JOIN admin_action_audit a ON a.resource_id=m.id AND a.actor_id=m.sender_user_id
 AND a.action='support.reply' AND a.resource_type='support_message' AND a.outcome='success'
JOIN users u ON u.id=s.recipient_user_id
JOIN account_email_ownership p ON p.user_id=u.id
WHERE c.requester_user_id=s.recipient_user_id
 AND c.guest_identity_hash IS NULL AND c.expires_at IS NULL
 AND m.sender_kind='admin' AND m.created_at=s.created_at
 AND u.account_state='active' AND u.mail_ownership_revision=s.mailbox_revision
 AND p.verified_at IS NOT NULL AND p.verified_at<=s.created_at
 AND p.mailbox_revision=s.mailbox_revision
 AND p.address_sha256=sha256(convert_to(u.email_normalized,'UTF8'))
 AND s.created_at>clock_timestamp()-interval '24 hours'
 AND s.created_at<=clock_timestamp();
