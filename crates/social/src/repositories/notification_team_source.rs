//! Shared exact Team notification source predicate for delivery and bell reads.
//! SQL aliases e=outbox event, t=team, sender/receiver=active users.
macro_rules! team_notice_source {
    () => {
        r#"e.aggregate_kind='translation_team'
      AND e.payload->>'actor_user_id'=sender.id::text
      AND e.payload->>'recipient_user_id'=receiver.id::text
      AND e.payload->>'object_id'=t.id::text
      AND sender.id<>receiver.id
      AND (
        (e.event_type IN ('team.invitation.created','team.invitation.accepted','team.invitation.declined')
         AND EXISTS (
           SELECT 1 FROM translation_team_invites i
           WHERE i.team_id=t.id AND i.inviter_user_id=t.owner_user_id
             AND encode(sha256(i.token_digest),'hex')=e.payload->>'source_ref'
             AND (
               (e.event_type='team.invitation.created' AND sender.id=t.owner_user_id
                AND receiver.id=i.invitee_user_id AND i.status='pending' AND i.expires_at>now())
               OR (sender.id=i.invitee_user_id AND receiver.id=t.owner_user_id
                   AND ((e.event_type='team.invitation.accepted' AND i.status='accepted')
                     OR (e.event_type='team.invitation.declined' AND i.status='declined')))
             )
         ))
        OR (e.event_type IN ('team.application.requested','team.application.accepted','team.application.declined')
            AND EXISTS (
           SELECT 1 FROM translation_team_applications a
           WHERE a.team_id=t.id AND a.id::text=e.payload->>'source_ref'
             AND (
               (e.event_type='team.application.requested' AND sender.id=a.applicant_user_id
                AND receiver.id=t.owner_user_id AND a.status='pending')
               OR (sender.id=t.owner_user_id AND receiver.id=a.applicant_user_id
                   AND ((e.event_type='team.application.accepted' AND a.status='accepted')
                     OR (e.event_type='team.application.declined' AND a.status='declined')))
             )
         ))
      )"#
    };
}
pub(super) use team_notice_source;
