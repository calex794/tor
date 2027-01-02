//! B-12: private author chapter pages resolve stable chapter identities to display-order keys.
//! The repository always scopes the query to the authenticated book owner.
use super::PgAuthoring;
use crate::services::{
    author_toc::{OwnerTocChapter, OwnerTocPage},
    authoring::{
        AuthorError, ChapterAccess, OwnedChapterCursor, OwnedChapterPage, OwnedChapterSummary,
    },
};
use sqlx::Row;

enum TocScope {
    PublicOwner,
    PrivateOwner,
    PrivateParticipant,
}

impl PgAuthoring {
    /// Display-only owner shortcut, never an entitlement or a write grant.
    /// The chapter editor independently rechecks all current owner rights.
    pub async fn can_open_published_chapter_editor(
        &self,
        actor: i64,
        book: i64,
        chapter: i64,
    ) -> Result<bool, AuthorError> {
        if actor <= 0 || book <= 0 || chapter <= 0 {
            return Ok(false);
        }
        sqlx::query_scalar(
            "SELECT EXISTS (
                SELECT 1 FROM books b
                JOIN users u ON u.id=b.owner_user_id AND u.account_state='active'
                JOIN chapters c ON c.book_id=b.id
                JOIN chapter_publications p ON p.chapter_id=c.id
                WHERE b.id=$1 AND c.id=$2 AND b.owner_user_id=$3
                  AND b.visibility='public' AND b.visibility_status='active'
                  AND c.visibility='public'
                  AND NOT b.admin_hold AND NOT b.is_deleted
                  AND NOT c.admin_hold AND NOT c.is_deleted
                  AND c.author_draft_archived_at IS NULL
                  AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
            )",
        )
        .bind(book)
        .bind(chapter)
        .bind(actor)
        .fetch_one(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)
    }

    /// Immediate neighbors in the owner's canonical display order. A neighbor
    /// that cannot be edited must not masquerade as the end of the book.
    /// No text or new edit/read permission is returned.
    pub async fn owned_editor_navigation(
        &self,
        actor: i64,
        book: i64,
        chapter: i64,
        session_digest: &[u8; 32],
        paid_editor: bool,
    ) -> Result<(String, Option<i64>, Option<i64>, bool), AuthorError> {
        sqlx::query_as(
            "SELECT b.title,
                    CASE WHEN prev.access_level='free' OR
                         ($5 AND prev.access_level='paid' AND (prev.visibility='public' OR prev.author_republication_pending))
                         THEN prev.id END,
                    CASE WHEN nxt.access_level='free' OR
                         ($5 AND nxt.access_level='paid' AND (nxt.visibility='public' OR nxt.author_republication_pending))
                         THEN nxt.id END,
                    nxt.id IS NOT NULL
             FROM books b
             JOIN users u ON u.id=b.owner_user_id AND u.account_state='active'
             JOIN sessions s ON s.user_id=u.id AND s.token_hash=$4
                 AND s.revoked_at IS NULL AND s.expires_at>now()
             JOIN chapters c ON c.book_id=b.id AND c.id=$3
             LEFT JOIN LATERAL (
                 SELECT n.id,n.access_level,n.visibility,n.author_republication_pending FROM chapters n
                 WHERE n.book_id=b.id AND NOT n.is_deleted AND NOT n.admin_hold
                   AND n.author_draft_archived_at IS NULL
                   AND n.visibility IN ('draft','public')
                   AND (COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296),n.id)
                     < (COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296),c.id)
                 ORDER BY COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296) DESC,n.id DESC
                 LIMIT 1
             ) prev ON true
             LEFT JOIN LATERAL (
                 SELECT n.id,n.access_level,n.visibility,n.author_republication_pending FROM chapters n
                 WHERE n.book_id=b.id AND NOT n.is_deleted AND NOT n.admin_hold
                   AND n.author_draft_archived_at IS NULL
                   AND n.visibility IN ('draft','public')
                   AND (COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296),n.id)
                     > (COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296),c.id)
                 ORDER BY COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296),n.id
                 LIMIT 1
             ) nxt ON true
             WHERE b.id=$1 AND b.owner_user_id=$2
               AND NOT b.is_deleted AND NOT b.admin_hold
               AND NOT c.is_deleted AND NOT c.admin_hold
               AND c.author_draft_archived_at IS NULL
               AND c.visibility IN ('draft','public')",
        )
        .bind(book)
        .bind(actor)
        .bind(chapter)
        .bind(session_digest.as_slice())
        .bind(paid_editor)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Missing)
    }

    /// Suggest the next chapter number to the authenticated book owner.
    /// NEwBOO auto-numbers chapters; TOR keeps an editable numeric field but
    /// must not force an author to manually correct the default "1".
    ///
    /// Include soft-deleted chapters: TOR has a permanent unique(book_id,
    /// chapter_no) constraint, unlike NEwBOO's reusable deleted numbers.
    /// This is a display suggestion, not a reserved number; concurrent
    /// submissions are still protected by the creation transaction's 409.
    pub async fn next_owned_chapter_number(
        &self,
        user_id: i64,
        book_id: i64,
    ) -> Result<i32, AuthorError> {
        if user_id <= 0 || book_id <= 0 {
            return Err(AuthorError::Missing);
        }
        let next: Option<i64> = sqlx::query_scalar(
            "SELECT COALESCE((
                 SELECT c.chapter_no::BIGINT FROM chapters c
                 WHERE c.book_id=b.id ORDER BY c.chapter_no DESC LIMIT 1
             ),0)+1
             FROM books b
             WHERE b.id=$1 AND b.owner_user_id=$2
               AND NOT b.is_deleted AND NOT b.admin_hold",
        )
        .bind(book_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        i32::try_from(next.ok_or(AuthorError::Missing)?).map_err(|_| AuthorError::Conflict)
    }

    /// Author UI requests one bounded page; no offset scan for long novels.
    pub async fn list_owned_chapters_page(
        &self,
        user_id: i64,
        book_id: i64,
        after: Option<OwnedChapterCursor>,
    ) -> Result<OwnedChapterPage, AuthorError> {
        self.list_owned_chapters_page_with_limit(user_id, book_id, after, 100)
            .await
    }

    /// The old internal list API retains its 200-row bound for compatibility.
    pub(super) async fn list_owned_chapters_page_with_limit(
        &self,
        user_id: i64,
        book_id: i64,
        after: Option<OwnedChapterCursor>,
        page_size: usize,
    ) -> Result<OwnedChapterPage, AuthorError> {
        if user_id <= 0 || book_id <= 0 {
            return Err(AuthorError::Missing);
        }
        if !(1..=200).contains(&page_size) {
            return Err(AuthorError::Invalid);
        }
        let (after_number, after_id) = match after {
            None => (0_i32, 0_i64),
            Some(cursor) if cursor.number > 0 && cursor.id > 0 => (cursor.number, cursor.id),
            Some(_) => return Err(AuthorError::Invalid),
        };
        let limit = i64::try_from(page_size + 1).map_err(|_| AuthorError::Invalid)?;
        let rows = sqlx::query(
            "SELECT c.id,c.chapter_no,c.title,c.access_level,c.visibility
             FROM chapters c JOIN books b ON b.id=c.book_id
             WHERE c.book_id=$1 AND b.owner_user_id=$2
               AND NOT c.is_deleted AND c.author_draft_archived_at IS NULL AND NOT b.is_deleted
               AND NOT c.admin_hold AND NOT b.admin_hold
               AND (COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296),c.id)>
                   (CASE WHEN b.chapter_display_order_revision=0 OR $4=0 THEN $3::BIGINT * 4294967296
                         ELSE (SELECT COALESCE(a.display_order_key,a.chapter_no::BIGINT * 4294967296)
                               FROM chapters a WHERE a.id=$4 AND a.book_id=$1 AND a.chapter_no=$3)
                    END,$4)
             ORDER BY COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296),c.id LIMIT $5",
        )
        .bind(book_id)
        .bind(user_id)
        .bind(after_number)
        .bind(after_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let has_more = rows.len() > page_size;
        let chapters: Vec<OwnedChapterSummary> = rows
            .into_iter()
            .take(page_size)
            .map(|row| {
                let access: String = row
                    .try_get("access_level")
                    .map_err(|_| AuthorError::Unavailable)?;
                let access = match access.as_str() {
                    "free" => ChapterAccess::Free,
                    "paid" => ChapterAccess::Paid,
                    _ => return Err(AuthorError::Unavailable),
                };
                let visibility: String = row
                    .try_get("visibility")
                    .map_err(|_| AuthorError::Unavailable)?;
                let published = match visibility.as_str() {
                    "public" => true,
                    "draft" => false,
                    _ => return Err(AuthorError::Unavailable),
                };
                Ok(OwnedChapterSummary {
                    id: row.try_get("id").map_err(|_| AuthorError::Unavailable)?,
                    number: row
                        .try_get("chapter_no")
                        .map_err(|_| AuthorError::Unavailable)?,
                    title: row.try_get("title").map_err(|_| AuthorError::Unavailable)?,
                    access,
                    published,
                })
            })
            .collect::<Result<_, AuthorError>>()?;
        let next = if has_more {
            chapters.last().map(|chapter| OwnedChapterCursor {
                number: chapter.number,
                id: chapter.id,
            })
        } else {
            None
        };
        Ok(OwnedChapterPage { chapters, next })
    }

    /// The public book's private owner view. Recheck the live session, current
    /// owner, public/age gate and all holds in the actual metadata query.
    /// A keyset page is bounded to 100 rows plus one lookahead; no text is read.
    pub async fn public_owner_toc_page(
        &self,
        actor: i64,
        book: i64,
        session_digest: &[u8; 32],
        after: Option<(OwnedChapterCursor, i64)>,
        page_size: u16,
    ) -> Result<OwnerTocPage, AuthorError> {
        self.owner_toc_page(
            actor,
            book,
            session_digest,
            after,
            page_size,
            TocScope::PublicOwner,
        )
        .await
    }

    /// The closed-book author view uses the same bounded order and schedule
    /// projection, but does not confer any public reading entitlement.
    pub async fn private_owner_toc_page(
        &self,
        actor: i64,
        book: i64,
        session_digest: &[u8; 32],
        after: Option<(OwnedChapterCursor, i64)>,
        page_size: u16,
    ) -> Result<OwnerTocPage, AuthorError> {
        self.owner_toc_page(
            actor,
            book,
            session_digest,
            after,
            page_size,
            TocScope::PrivateOwner,
        )
        .await
    }

    /// Same bounded TOC read model, but collaborator authority is verified
    /// separately. No chapter bodies or edit/read grants are returned.
    pub async fn private_participant_toc_page(
        &self,
        actor: i64,
        book: i64,
        session_digest: &[u8; 32],
        after: Option<(OwnedChapterCursor, i64)>,
        page_size: u16,
    ) -> Result<OwnerTocPage, AuthorError> {
        self.owner_toc_page(
            actor,
            book,
            session_digest,
            after,
            page_size,
            TocScope::PrivateParticipant,
        )
        .await
    }

    async fn owner_toc_page(
        &self,
        actor: i64,
        book: i64,
        session_digest: &[u8; 32],
        after: Option<(OwnedChapterCursor, i64)>,
        page_size: u16,
        scope: TocScope,
    ) -> Result<OwnerTocPage, AuthorError> {
        let private_preview = !matches!(scope, TocScope::PublicOwner);
        let participant = matches!(scope, TocScope::PrivateParticipant);
        if actor <= 0 || book <= 0 || !(1..=100).contains(&page_size) {
            return Err(AuthorError::Invalid);
        }
        let (number, id, revision) = match after {
            None => (0, 0, 0),
            Some((cursor, revision)) if cursor.number > 0 && cursor.id > 0 && revision >= 0 => {
                (cursor.number, cursor.id, revision)
            }
            Some(_) => return Err(AuthorError::Invalid),
        };
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let rows = sqlx::query(
            "SELECT c.id,c.chapter_no,c.title,c.access_level,c.visibility,
                    c.author_republication_pending,b.chapter_display_order_revision,
                    (NOT $8::boolean AND c.visibility='public' AND p.chapter_id IS NOT NULL AND
                     (c.reader_released_at IS NULL OR c.reader_released_at<=now())) AS reader_visible,
                    to_char(COALESCE(s.scheduled_at,
                       CASE WHEN c.reader_released_at>now() THEN c.reader_released_at END)
                       AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI') AS scheduled_utc,
                    COALESCE(s.status='claimed',false) AS schedule_claimed
             FROM books b JOIN users u ON u.id=$2
             JOIN sessions sess ON sess.user_id=u.id AND sess.token_hash=$3
               AND sess.revoked_at IS NULL AND sess.expires_at>now()
             JOIN chapters c ON c.book_id=b.id
             LEFT JOIN chapter_publications p ON p.chapter_id=c.id
             LEFT JOIN chapter_working_drafts d ON d.chapter_id=c.id
             LEFT JOIN chapter_scheduled_releases s ON s.chapter_id=c.id AND s.book_id=b.id
               AND s.owner_user_id=b.owner_user_id AND s.status IN ('pending','claimed')
               AND c.visibility='draft' AND s.expected_revision=c.edit_revision
               AND s.version_id=d.version_id
             WHERE b.id=$1 AND u.account_state='active'
               AND ((NOT $9::boolean AND b.owner_user_id=$2)
                 OR ($9::boolean AND $8::boolean AND b.owner_user_id IS DISTINCT FROM $2
                     AND (b.visibility<>'public' OR b.visibility_status<>'active')
                     AND EXISTS (SELECT 1 FROM book_members m
                       WHERE m.book_id=b.id AND m.user_id=$2 AND m.is_active
                         AND m.role IN ('translator','moderator'))))
               AND NOT b.is_deleted AND NOT b.admin_hold
               AND b.visibility_status<>'blocked'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND ($8::boolean OR (
                    b.visibility='public' AND b.visibility_status='active'
                    AND (b.access_level='basic' OR (b.access_level='adult' AND u.adult_enabled)
                         OR (b.access_level='pro_adult' AND EXISTS (
                             SELECT 1 FROM user_level_grants ag WHERE ag.user_id=u.id
                               AND ag.level='pro_adult' AND ag.is_active)))))
               AND NOT c.is_deleted AND NOT c.admin_hold AND c.author_draft_archived_at IS NULL
               AND c.visibility IN ('draft','public')
               AND ($5=0 OR b.chapter_display_order_revision=$7)
               AND (COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296),c.id)>
                   (CASE WHEN b.chapter_display_order_revision=0 OR $5=0 THEN $4::BIGINT * 4294967296
                         ELSE (SELECT COALESCE(a.display_order_key,a.chapter_no::BIGINT * 4294967296)
                               FROM chapters a WHERE a.id=$5 AND a.book_id=$1 AND a.chapter_no=$4)
                    END,$5)
             ORDER BY COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296),c.id LIMIT $6",
        )
        .bind(book)
        .bind(actor)
        .bind(session_digest.as_slice())
        .bind(number)
        .bind(id)
        .bind(i64::from(page_size) + 1)
        .bind(revision)
        .bind(private_preview)
        .bind(participant)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let page_revision = rows
            .first()
            .map(|row| row.try_get::<i64, _>("chapter_display_order_revision"))
            .transpose()
            .map_err(|_| AuthorError::Unavailable)?
            .unwrap_or(revision);
        let has_more = rows.len() > usize::from(page_size);
        let mut chapters = rows
            .into_iter()
            .take(usize::from(page_size))
            .map(|row| {
                let access: String = row
                    .try_get("access_level")
                    .map_err(|_| AuthorError::Unavailable)?;
                let access = match access.as_str() {
                    "free" => ChapterAccess::Free,
                    "paid" => ChapterAccess::Paid,
                    _ => return Err(AuthorError::Unavailable),
                };
                let visibility: String = row
                    .try_get("visibility")
                    .map_err(|_| AuthorError::Unavailable)?;
                Ok(OwnerTocChapter {
                    chapter: OwnedChapterSummary {
                        id: row.try_get("id").map_err(|_| AuthorError::Unavailable)?,
                        number: row
                            .try_get("chapter_no")
                            .map_err(|_| AuthorError::Unavailable)?,
                        title: row.try_get("title").map_err(|_| AuthorError::Unavailable)?,
                        access,
                        published: visibility == "public",
                    },
                    republishing: row
                        .try_get("author_republication_pending")
                        .map_err(|_| AuthorError::Unavailable)?,
                    reader_visible: row
                        .try_get("reader_visible")
                        .map_err(|_| AuthorError::Unavailable)?,
                    scheduled_utc: row
                        .try_get("scheduled_utc")
                        .map_err(|_| AuthorError::Unavailable)?,
                    schedule_claimed: row
                        .try_get("schedule_claimed")
                        .map_err(|_| AuthorError::Unavailable)?,
                    in_delayed_queue: false,
                    queue_date_moscow: None,
                })
            })
            .collect::<Result<Vec<_>, AuthorError>>()?;
        let numbers: Vec<_> = chapters
            .iter()
            .filter(|entry| !entry.chapter.published && entry.scheduled_utc.is_none())
            .map(|entry| entry.chapter.number)
            .collect();
        let dates =
            super::book_delayed_schedule::owner_queue_dates(&mut tx, book, &numbers).await?;
        for entry in &mut chapters {
            if let Some(date) = dates.get(&entry.chapter.number) {
                entry.in_delayed_queue = true;
                entry.queue_date_moscow.clone_from(date);
            }
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        let next = if has_more {
            chapters.last().map(|entry| OwnedChapterCursor {
                number: entry.chapter.number,
                id: entry.chapter.id,
            })
        } else {
            None
        };
        Ok(OwnerTocPage {
            chapters,
            next,
            display_order_revision: page_revision,
        })
    }
}
