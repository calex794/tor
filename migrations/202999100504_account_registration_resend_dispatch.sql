-- MAIL-AUTH-04b: common exact source for both original signup and explicit resend.
ALTER TABLE account_registration_mail_sources ADD COLUMN superseded_at TIMESTAMPTZ;

-- No address or raw IP exposed here. Every source is bound to the exact
-- account and non-reused event. The final send-start checks the issued proof.
CREATE VIEW account_registration_mail_ready WITH (security_invoker=true) AS
SELECT u.id AS user_id,u.id AS event_id,u.mail_ownership_revision AS mailbox_revision,
       s.recipient_key,s.registration_ip_key,s.key_binding,s.created_at,
       s.created_at+interval '24 hours' AS expires_at
FROM account_registration_mail_sources s JOIN users u ON u.id=s.user_id
WHERE u.account_state='active' AND s.superseded_at IS NULL
  AND s.created_at>clock_timestamp()-interval '24 hours'
  AND s.created_at<=clock_timestamp()
UNION ALL
SELECT r.user_id,r.id,r.mailbox_revision,r.recipient_key,r.registration_ip_key,
       r.key_binding,r.created_at,r.created_at+interval '10 minutes'
FROM account_registration_resend_requests r JOIN users u ON u.id=r.user_id
WHERE u.account_state='active' AND u.mail_ownership_revision=r.mailbox_revision
  AND r.address_sha256=sha256(convert_to(u.email_normalized,'UTF8'))
  AND r.created_at>clock_timestamp()-interval '10 minutes'
  AND r.created_at<=clock_timestamp();

-- MAIL 5a: account-owned proof issuance for an exact, already charged
-- registration attempt. The canonical mail repository must hold account,
-- quota and outbox locks and validate the active DispatchGrant. It inserts
-- correlation and calls this function in ONE transaction, rolling back
-- correlation if this function returns false. This is not a send permit.
CREATE OR REPLACE FUNCTION account_issue_registration_mail_proof(
    p_user BIGINT, p_event BIGINT, p_outbox BIGINT, p_generation INTEGER,
    p_revision BIGINT, p_marker TEXT, p_digest BYTEA
) RETURNS BOOLEAN LANGUAGE plpgsql AS $$
DECLARE
    written BIGINT;
BEGIN
    IF p_digest IS NULL OR octet_length(p_digest)<>32
       OR p_digest=decode(repeat('00',32),'hex') THEN
        RETURN false;
    END IF;
    -- The same account-first order used by account invalidation and reset.
    PERFORM id FROM users WHERE id=p_user AND account_state='active'
        AND mail_ownership_revision=p_revision FOR UPDATE;
    IF NOT FOUND THEN RETURN false; END IF;
    PERFORM singleton FROM mail_send_budget_guard WHERE singleton FOR UPDATE;
    IF NOT FOUND THEN RETURN false; END IF;
    PERFORM id FROM mail_outbox WHERE id=p_outbox AND generation=p_generation
        AND purpose='registration_confirmation' AND event_id=p_event
        AND recipient_user_id=p_user AND status='leased' FOR UPDATE;
    IF NOT FOUND THEN RETURN false; END IF;

    WITH stamp AS MATERIALIZED (SELECT clock_timestamp() AS at)
    INSERT INTO account_email_ownership
        (user_id,address_sha256,mailbox_revision,outbox_id,generation,
         challenge_sha256,issued_at,expires_at)
    SELECT u.id,sha256(convert_to(u.email_normalized,'UTF8')),u.mail_ownership_revision,
           m.id,m.generation,p_digest,stamp.at,stamp.at+interval '30 minutes'
    FROM users u
    JOIN account_registration_mail_ready s ON s.user_id=u.id AND s.event_id=p_event
    JOIN mail_outbox m ON m.id=p_outbox AND m.generation=p_generation
    JOIN mail_send_reservations r ON r.outbox_id=m.id AND r.generation=m.generation
    JOIN mail_feedback_attempts f ON f.outbox_id=m.id AND f.generation=m.generation
    CROSS JOIN mail_send_budget_guard g
    CROSS JOIN mail_cost_policy policy
    CROSS JOIN stamp
    WHERE u.id=p_user AND u.account_state='active'
      AND u.mail_ownership_revision=p_revision
      -- The durable outbox proves handoff even if its acknowledgement was lost.
      AND s.expires_at>stamp.at AND s.created_at<=stamp.at
      AND s.mailbox_revision=p_revision
      AND m.purpose='registration_confirmation' AND m.event_id=p_event
      AND m.recipient_user_id=u.id AND m.status='leased'
      AND m.lease_until>stamp.at+interval '25 seconds'
      AND r.purpose=m.purpose AND r.recipient_key=s.recipient_key
      AND r.registration_ip_key IS NOT DISTINCT FROM s.registration_ip_key
      AND r.reserved_at>stamp.at-interval '120 seconds' AND r.reserved_at<=stamp.at
      AND date_trunc('month',r.reserved_at AT TIME ZONE 'Europe/Moscow')
          =date_trunc('month',stamp.at AT TIME ZONE 'Europe/Moscow')
      AND f.marker=p_marker AND f.provider_message_id IS NULL
      AND f.key_binding=s.key_binding AND f.recipient_key=s.recipient_key
      AND f.reserved_at=r.reserved_at
      AND g.singleton AND g.key_binding=s.key_binding
      AND policy.singleton AND policy.enabled
      AND NOT EXISTS (SELECT 1 FROM mail_recipient_suppression x
          WHERE x.recipient_key=s.recipient_key
            AND (x.suppressed_until IS NULL OR x.suppressed_until>stamp.at))
    ON CONFLICT(user_id) DO UPDATE SET
        address_sha256=EXCLUDED.address_sha256,mailbox_revision=EXCLUDED.mailbox_revision,
        outbox_id=EXCLUDED.outbox_id,generation=EXCLUDED.generation,
        challenge_sha256=EXCLUDED.challenge_sha256,issued_at=EXCLUDED.issued_at,
        expires_at=EXCLUDED.expires_at,verified_at=NULL
    WHERE p_event<>p_user AND account_email_ownership.verified_at IS NULL
      AND account_email_ownership.expires_at<=clock_timestamp()
      AND (account_email_ownership.outbox_id,account_email_ownership.generation)
          IS DISTINCT FROM (EXCLUDED.outbox_id,EXCLUDED.generation);
    GET DIAGNOSTICS written = ROW_COUNT;
    RETURN written=1;
END;
$$;
