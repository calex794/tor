//! Current FREE position CAS and completion, with live session authorization.
use super::{parse_receipt, started, PgReadingSync};
use crate::{
    repositories::free_session::lock_actor_session,
    services::{
        progress::ReadingPlace,
        sync::{checked_place, SyncError, SyncReceipt},
    },
};
use sqlx::Row;

impl PgReadingSync {
    /// CAS: new=revision 0; existing=matching revision. No overwrite on a
    /// delayed request, backwards cursor, unpublished version or extra device.
    pub async fn save_free(
        &self,
        actor: i64,
        chapter_id: i64,
        version_id: i64,
        place: ReadingPlace,
        expected_revision: i64,
    ) -> Result<SyncReceipt, SyncError> {
        self.save_free_for_session(
            actor,
            chapter_id,
            version_id,
            place,
            expected_revision,
            None,
        )
        .await
    }

    /// The HTTP boundary passes the actual session. Trusted actor-only
    /// callers retain their old open-policy contract but cannot save a
    /// login-preview chapter without a live, actor-bound session.
    pub async fn save_free_for_session(
        &self,
        actor: i64,
        chapter_id: i64,
        version_id: i64,
        place: ReadingPlace,
        expected_revision: i64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<SyncReceipt, SyncError> {
        if actor <= 0 || chapter_id <= 0 || version_id <= 0 {
            return Err(SyncError::Invalid);
        }
        checked_place(place, expected_revision)?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SyncError::Unavailable)?;
        if !lock_actor_session(&mut tx, actor, session_digest)
            .await
            .map_err(|_| SyncError::Unavailable)?
        {
            return Err(SyncError::NotFound);
        }
        crate::repositories::flow_capture::prepare_read(&mut tx, self.flow_collection)
            .await
            .map_err(|_| SyncError::Unavailable)?;
        // Lock exactly the published free version and its access gate until
        // both progress and completion/outbox have committed.
        let edition = sqlx::query(
            "SELECT chapter.book_id, edition.body_markdown
             FROM chapters AS chapter
             JOIN books AS book ON book.id=chapter.book_id
             JOIN users AS viewer ON viewer.id=$3 AND viewer.account_state='active'
             JOIN chapter_publications AS publication ON publication.chapter_id=chapter.id
             JOIN chapter_versions AS edition
               ON edition.id=publication.version_id AND edition.chapter_id=chapter.id
             WHERE chapter.id=$1 AND publication.version_id=$2
               AND ((book.visibility='public' AND book.lifecycle_status<>'ordinary_deleted'
                    AND NOT (book.lifecycle_status='pending_deletion' AND tor_book_direct_current_eligible(book.id,book.visibility,book.lifecycle_status,book.lifecycle_revision,book.owner_user_id)))
                 OR ((book.lifecycle_status='pending_deletion' AND tor_book_direct_current_eligible(book.id,book.visibility,book.lifecycle_status,book.lifecycle_revision,book.owner_user_id)) AND $4::bytea IS NOT NULL
                    AND tor_book_current_free_decision(
                    book.id,book.visibility,book.lifecycle_status,book.lifecycle_revision,book.owner_user_id,$4::bytea,
                    auth_read_free_decision(book.guest_read_mode,book.guest_open_through_chapter_no,
                        book.guest_preview_percent,book.guest_policy_revision,
                        chapter.chapter_no,book.access_level,$4::bytea)
                 )='full_restricted'))
               AND book.visibility_status='active' AND NOT book.admin_hold AND NOT book.is_deleted
               AND (book.access_level='basic'
                    OR (book.access_level='adult' AND viewer.adult_enabled)
                    OR (book.access_level='pro_adult' AND EXISTS (
                        SELECT 1 FROM user_level_grants AS age_grant
                        WHERE age_grant.user_id=viewer.id AND age_grant.level='pro_adult' AND age_grant.is_active)))
               AND chapter.visibility='public' AND chapter.access_level='free'
               AND chapter.price_amount=0
               AND (auth_read_guest_extent(book.guest_read_mode,
                    book.guest_open_through_chapter_no,book.guest_preview_percent,
                    book.guest_policy_revision,chapter.chapter_no)='full'
                 OR ($4::bytea IS NOT NULL AND auth_read_free_decision(
                    book.guest_read_mode,book.guest_open_through_chapter_no,
                    book.guest_preview_percent,book.guest_policy_revision,
                    chapter.chapter_no,book.access_level,$4::bytea)='full_restricted'))
               AND NOT chapter.admin_hold AND NOT chapter.is_deleted
               AND (chapter.reader_released_at IS NULL OR chapter.reader_released_at <= now())
             FOR SHARE OF chapter,book,publication,edition,viewer",
        )
        .bind(chapter_id)
        .bind(version_id)
        .bind(actor)
        .bind(session_digest.map(|digest| digest.as_slice()))
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| SyncError::Unavailable)?
        .ok_or(SyncError::Conflict)?;
        let book_id: i64 = edition
            .try_get("book_id")
            .map_err(|_| SyncError::Unavailable)?;
        let body: Option<String> = edition
            .try_get("body_markdown")
            .map_err(|_| SyncError::Unavailable)?;
        if body
            .as_deref()
            .is_some_and(|s| !crate::domain::renderer::valid_reader_length(s))
        {
            return Err(SyncError::Invalid);
        }
        let shape = crate::repositories::content_shape::load(
            &mut tx,
            chapter_id,
            version_id,
            body.as_deref(),
        )
        .await
        .map_err(|_| SyncError::Unavailable)?;
        if !shape.valid_place(place.block_index, place.char_offset) {
            return Err(SyncError::Invalid);
        }
        let finished = shape.is_completed_place(place.block_index, place.char_offset);
        let row = sqlx::query(
            "INSERT INTO reader_book_positions AS saved \
               (user_id, book_id, chapter_id, chapter_no, chapter_revision, \
                version_id, block_index, char_offset, revision) \
             SELECT $1, chapter.book_id, chapter.id, chapter.chapter_no, \
                    chapter.edit_revision, $3, $4, $5, 1 \
             FROM chapters AS chapter \
             JOIN books AS book ON book.id = chapter.book_id \
             JOIN users AS viewer ON viewer.id=$1 AND viewer.account_state='active' \
             JOIN chapter_publications AS published ON published.chapter_id = chapter.id \
             JOIN chapter_versions AS edition ON edition.id = published.version_id \
                 AND edition.chapter_id = chapter.id \
             WHERE chapter.id = $2 AND published.version_id = $3 \
               AND ((book.visibility='public' AND book.lifecycle_status<>'ordinary_deleted' \
                    AND NOT (book.lifecycle_status='pending_deletion' AND tor_book_direct_current_eligible(book.id,book.visibility,book.lifecycle_status,book.lifecycle_revision,book.owner_user_id))) \
                 OR ((book.lifecycle_status='pending_deletion' AND tor_book_direct_current_eligible(book.id,book.visibility,book.lifecycle_status,book.lifecycle_revision,book.owner_user_id)) AND $7::bytea IS NOT NULL \
                    AND tor_book_current_free_decision( \
                    book.id,book.visibility,book.lifecycle_status,book.lifecycle_revision,book.owner_user_id,$7::bytea, \
                    auth_read_free_decision(book.guest_read_mode,book.guest_open_through_chapter_no, \
                        book.guest_preview_percent,book.guest_policy_revision, \
                        chapter.chapter_no,book.access_level,$7::bytea) \
                 )='full_restricted')) \
               AND book.visibility_status = 'active' AND NOT book.admin_hold AND NOT book.is_deleted \
               AND (book.access_level='basic' \
               OR (book.access_level='adult' AND viewer.adult_enabled) \
               OR (book.access_level='pro_adult' AND EXISTS ( \
                   SELECT 1 FROM user_level_grants AS age_grant \
                   WHERE age_grant.user_id=viewer.id AND age_grant.level='pro_adult' AND age_grant.is_active))) \
               AND chapter.visibility = 'public' AND chapter.access_level = 'free' \
               AND chapter.price_amount=0 \
               AND (auth_read_guest_extent(book.guest_read_mode, \
                    book.guest_open_through_chapter_no,book.guest_preview_percent, \
                    book.guest_policy_revision,chapter.chapter_no)='full' \
                 OR ($7::bytea IS NOT NULL AND auth_read_free_decision( \
                    book.guest_read_mode,book.guest_open_through_chapter_no, \
                    book.guest_preview_percent,book.guest_policy_revision, \
                    chapter.chapter_no,book.access_level,$7::bytea)='full_restricted')) \
               AND NOT chapter.admin_hold AND NOT chapter.is_deleted \
               AND (chapter.reader_released_at IS NULL OR chapter.reader_released_at <= now()) \
               AND ($6 = 0 OR EXISTS ( \
                  SELECT 1 FROM reader_book_positions AS old \
                  WHERE old.user_id = $1 AND old.book_id = chapter.book_id \
                    AND old.revision = $6 \
               )) \
             ON CONFLICT (user_id, book_id) DO UPDATE SET \
               chapter_id = EXCLUDED.chapter_id, \
               chapter_no = EXCLUDED.chapter_no, \
               chapter_revision = EXCLUDED.chapter_revision, \
               version_id = EXCLUDED.version_id, \
               block_index = EXCLUDED.block_index, \
               char_offset = EXCLUDED.char_offset, \
               revision = saved.revision + 1, updated_at = now() \
             WHERE saved.revision = $6 AND ( \
               saved.chapter_no < EXCLUDED.chapter_no \
               OR (saved.chapter_no = EXCLUDED.chapter_no AND ( \
                   saved.chapter_revision < EXCLUDED.chapter_revision \
                   OR (saved.chapter_revision = EXCLUDED.chapter_revision AND ( \
                       saved.version_id <> EXCLUDED.version_id \
                       OR saved.block_index < EXCLUDED.block_index \
                       OR (saved.block_index = EXCLUDED.block_index \
                           AND saved.char_offset < EXCLUDED.char_offset) \
                   )) \
               )) \
             ) \
             RETURNING revision, \
                to_char(updated_at AT TIME ZONE 'UTC', \
                    'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS updated_at",
        )
        .bind(actor)
        .bind(chapter_id)
        .bind(version_id)
        .bind(place.block_index)
        .bind(place.char_offset)
        .bind(expected_revision)
        .bind(session_digest.map(|digest| digest.as_slice()))
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| SyncError::Unavailable)?;
        let receipt = row
            .map(parse_receipt)
            .transpose()?
            .ok_or(SyncError::Conflict)?;
        started::record(&mut tx, actor, book_id, chapter_id, version_id, None).await?;
        if finished {
            // One successful CAS + one unique C completion + one durable
            // outbox event. A V2 replay or a second device cannot duplicate it.
            sqlx::query(
                "WITH committed AS (
                    INSERT INTO reader_chapter_completions
                        (user_id,book_id,chapter_id,first_version_id,source_event_id)
                    VALUES($1,$2,$3,$4,gen_random_uuid())
                    ON CONFLICT(user_id,book_id,chapter_id) DO NOTHING
                    RETURNING source_event_id
                )
                INSERT INTO outbox_events(
                    id,event_type,schema_version,aggregate_kind,aggregate_id,
                    dedupe_key,payload,required_consumers
                )
                SELECT source_event_id,'ChapterCompletedV1',1,'chapter',$3,
                    concat('chapter-completed:', $1, ':', $3),
                    jsonb_build_object('user_id',$1,'book_id',$2,
                        'chapter_id',$3,'version_id',$4,
                        'authority','C-verified-free-position'),
                    ARRAY['ranking-eligibility-v1','achievements-v1']
                FROM committed",
            )
            .bind(actor)
            .bind(book_id)
            .bind(chapter_id)
            .bind(version_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| SyncError::Unavailable)?;
        }
        crate::repositories::returns::record(
            &mut tx,
            actor,
            book_id,
            place,
            self.activity_collection,
            self.book_return_collection,
            self.flow_collection,
        )
        .await?;
        let capture_failed = crate::repositories::flow_capture::read_failed(&mut tx)
            .await
            .map_err(|_| SyncError::Unavailable)?;
        tx.commit().await.map_err(|_| SyncError::Unavailable)?;
        crate::repositories::flow_capture::read_committed(capture_failed);
        Ok(receipt)
    }
}
