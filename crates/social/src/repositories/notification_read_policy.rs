//! S015: re-check release visibility when reading or acknowledging the bell.
//! Notification ownership is necessary, but a stored delivery is not an access grant.
//! The outer query uses alias `n`; all SQL here is static, never user input.
// Keep chapter-only consumers independent of unrelated source tables. In the
// historical REC lane those later Team tables do not exist; PostgreSQL still
// resolves every relation at parse time even when an OR arm is never true.
macro_rules! chapter_visible {
    () => {
        r#"
(n.kind NOT IN ('chapter_created','chapter_updated') OR EXISTS (
    SELECT 1 FROM outbox_events e
    JOIN chapters c ON c.id=e.aggregate_id
    JOIN books b ON b.id=c.book_id
    JOIN users recipient ON recipient.id=n.recipient_user_id
      AND recipient.account_state='active'
    JOIN chapter_publications publication ON publication.chapter_id=c.id
    WHERE e.id=n.source_event_id
      AND (
          (n.kind='chapter_created' AND e.event_type='reader.chapter.released')
          OR (n.kind='chapter_updated' AND e.event_type='reader.chapter.updated'
              AND c.access_level='free' AND c.price_amount=0
              AND e.payload->>'version_id'=publication.version_id::text
              AND EXISTS (
                  SELECT 1 FROM outbox_events root
                  WHERE root.id::text=e.payload->>'source_event_id'
                    AND root.event_type='ChapterPublished'
                    AND root.aggregate_id=c.id
                    AND root.payload->>'first_release'='false'
                    AND root.payload->>'version_id'=publication.version_id::text
              ))
      )
      AND e.payload->>'recipient_user_id'=n.recipient_user_id::text
      AND e.payload->>'actor_user_id'=n.actor_user_id::text
      AND e.payload->>'object_id'=c.id::text
      AND e.payload->>'book_id'=b.id::text
      AND b.visibility='public' AND b.visibility_status='active'
      AND b.lifecycle_status<>'pending_deletion'
      AND NOT b.admin_hold AND NOT b.is_deleted
      AND (
          b.access_level='basic'
          OR (b.access_level='adult' AND recipient.adult_enabled)
          OR (b.access_level='pro_adult' AND EXISTS (
              SELECT 1 FROM user_level_grants age_grant
              WHERE age_grant.user_id=recipient.id
                AND age_grant.level='pro_adult' AND age_grant.is_active
          ))
      )
      AND NOT EXISTS (
          SELECT 1 FROM social_user_blocks block
          WHERE (block.blocker_id=n.actor_user_id
                 AND block.blocked_id=n.recipient_user_id)
             OR (block.blocker_id=n.recipient_user_id
                 AND block.blocked_id=n.actor_user_id)
      )
      AND (
          n.kind='chapter_created'
          OR EXISTS (
              SELECT 1 FROM outbox_events root
              WHERE root.id::text=e.payload->>'source_event_id'
                AND (
                    EXISTS (SELECT 1 FROM reader_book_follows f
                            WHERE f.user_id=n.recipient_user_id AND f.book_id=b.id
                              AND f.created_at<=root.created_at)
                    OR EXISTS (SELECT 1 FROM reader_library_items l
                               WHERE l.user_id=n.recipient_user_id AND l.book_id=b.id
                                 AND l.created_at<=root.created_at)
                )
                AND (
                    EXISTS (SELECT 1 FROM reader_book_follows f
                            WHERE f.user_id=n.recipient_user_id AND f.book_id=b.id)
                    OR EXISTS (SELECT 1 FROM reader_library_items l
                               WHERE l.user_id=n.recipient_user_id AND l.book_id=b.id)
                )
          )
      )
      AND c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
      AND (c.reader_released_at IS NULL
           OR c.reader_released_at<=clock_timestamp())
      AND (
          (c.access_level='free' AND c.price_amount=0)
          OR (c.access_level='paid' AND c.price_amount>0 AND EXISTS (
              SELECT 1 FROM chapter_encrypted_release_events encrypted
              JOIN chapter_versions version ON version.id=encrypted.version_id
                AND version.chapter_id=c.id
              JOIN storage_objects object ON object.id=encrypted.storage_object_id
                AND object.id=version.storage_object_id
              WHERE encrypted.chapter_id=c.id
                AND encrypted.version_id=publication.version_id
                AND object.state='attached' AND object.object_kind='chapter'
                AND object.verified_at IS NOT NULL
          ))
      )
))"#
    };
}
pub(super) const VISIBLE_CHAPTER: &str = chapter_visible!();

pub(super) const VISIBLE: &str = concat!(
    chapter_visible!(),
    r#" AND
-- RET-R03 owner demand notices never reveal book demand after ownership
-- transfer, completed publication, moderation hold or account suspension.
(n.kind <> 'continuation_demand' OR EXISTS (
    SELECT 1 FROM outbox_events e
    JOIN books book ON book.id=e.aggregate_id
    JOIN users owner ON owner.id=book.owner_user_id
       AND owner.account_state='active'
    WHERE e.id=n.source_event_id
      AND e.event_type='reader.continuation.requested'
      AND e.aggregate_kind='book'
      AND e.payload->>'actor_user_id'='0'
      AND e.payload->>'recipient_user_id'=n.recipient_user_id::text
      AND e.payload->>'object_id'=book.id::text
      AND book.owner_user_id=n.recipient_user_id
      AND n.actor_user_id IS NULL
      AND book.visibility='public'
      AND book.visibility_status='active'
      AND book.lifecycle_status<>'completed'
      AND NOT book.admin_hold AND NOT book.is_deleted
      AND e.payload->>'frontier_chapter_id'=(
          SELECT chapter.id::text
          FROM chapters chapter
          JOIN chapter_publications publication
            ON publication.chapter_id=chapter.id
          WHERE chapter.book_id=book.id AND chapter.visibility='public'
            AND NOT chapter.admin_hold AND NOT chapter.is_deleted
            AND (chapter.reader_released_at IS NULL
                 OR chapter.reader_released_at<=clock_timestamp())
          ORDER BY chapter.chapter_no DESC,chapter.id DESC LIMIT 1
      )
)) AND
-- A stored moderation bell never grants operational access. Revoked admin
-- roles and no-longer-pending source requests hide the notice before LIMIT,
-- including read/unread update routes, even without a new worker scan.
(n.kind <> 'moderation_overdue' OR EXISTS (
    SELECT 1 FROM outbox_events e
    JOIN moderation_overdue_signals s ON s.id=e.aggregate_id
    JOIN users recipient ON recipient.id=n.recipient_user_id
      AND recipient.account_state='active'
    JOIN account_roles role ON role.user_id=recipient.id
      AND role.role='administrator' AND role.is_active
    WHERE e.id=n.source_event_id
      AND e.event_type='moderation.overdue'
      AND e.aggregate_kind='moderation_overdue_signal'
      AND e.payload->>'recipient_user_id'=n.recipient_user_id::text
      AND s.signal_state='open'
      AND (
        (s.request_kind='registration' AND s.source_revision=0
         AND EXISTS (
           SELECT 1 FROM books b WHERE b.id=s.source_id
             AND b.registration_requires_review
             AND b.visibility_status='pending_moderation'
             AND b.registration_approval_decision_id IS NULL
             AND NOT b.is_deleted
             AND b.created_at<=now()-make_interval(hours=>s.threshold_hours::integer)
             AND NOT EXISTS (
               SELECT 1 FROM book_registration_decisions d WHERE d.book_id=b.id
             )
         ))
        OR (s.request_kind='cover' AND s.source_revision=0
         AND EXISTS (
           SELECT 1 FROM book_cover_review_requests c
           JOIN books b ON b.id=c.book_id
           WHERE c.id=s.source_id AND c.state='pending'
             AND NOT b.is_deleted
             AND c.submitted_at<=now()-make_interval(hours=>s.threshold_hours::integer)
         ))
        OR (s.request_kind='deletion'
         AND EXISTS (
           SELECT 1 FROM book_ordinary_deletion_requests request
           JOIN books b ON b.id=request.book_id
           WHERE request.book_id=s.source_id
             AND request.request_revision=s.source_revision
             AND request.owner_user_id<>recipient.id
             AND b.lifecycle_status='pending_deletion'
             AND b.lifecycle_revision=request.request_revision
             AND NOT b.is_deleted
             AND request.requested_at<=now()-make_interval(hours=>s.threshold_hours::integer)
             AND NOT EXISTS (
               SELECT 1 FROM book_ordinary_deletion_decisions d
               WHERE d.book_id=request.book_id
                 AND d.request_revision=request.request_revision
             )
         ))
      )
)) AND
-- Invitations and applications are private source facts, not access grants.
(n.kind <> 'team_invite' OR EXISTS (
    SELECT 1 FROM outbox_events e
    JOIN translation_teams t ON t.id=e.aggregate_id
    JOIN users sender ON sender.id=n.actor_user_id AND sender.account_state='active'
    JOIN users receiver ON receiver.id=n.recipient_user_id AND receiver.account_state='active'
    WHERE e.id=n.source_event_id AND "#,
    super::team_source::team_notice_source!(),
    "))"
);

#[cfg(test)]
mod tests {
    use super::{VISIBLE, VISIBLE_CHAPTER};

    #[test]
    fn chapter_consumers_do_not_resolve_unrelated_team_tables() {
        assert!(VISIBLE.starts_with(VISIBLE_CHAPTER));
        assert!(VISIBLE_CHAPTER.contains("reader.chapter.updated"));
        assert!(VISIBLE_CHAPTER.contains("reader.chapter.released"));
        assert!(!VISIBLE_CHAPTER.contains("translation_team"));
        assert!(VISIBLE.contains("translation_team_applications"));
        assert!(VISIBLE.contains("translation_team_invites"));
    }
}
