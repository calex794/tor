//! C-03/H: bounded, bidirectional public chapter metadata around a verified chapter.
//! Every query repeats the B/age/publication gate; no chapter body is selected.
use super::{map_db, positive_id, PgReader};
use crate::services::{
    toc::{TocCursor, TocWindowPage, TocWindowPosition, MAX_PAGE_SIZE},
    PublicChapterLink, ReadingError,
};
use sqlx::{postgres::PgRow, Postgres, Row, Transaction};

// Direct navigation may include a verified pending-removal Book with a
// live session or an eligible basic-tier guest. No discovery or text grant.
// $1 = book, $2 = chapter number/id, $3 = optional session digest.
const VISIBLE_CHAPTERS: &str = "\
    FROM chapters c \
    JOIN books b ON b.id = c.book_id \
    JOIN chapter_publications p ON p.chapter_id = c.id \
    JOIN chapter_versions v ON v.id = p.version_id AND v.chapter_id = c.id \
    WHERE c.book_id = $1 \
      AND ((b.visibility='public' AND b.lifecycle_status<>'ordinary_deleted' \
              AND NOT (b.lifecycle_status='pending_deletion' AND tor_book_direct_current_eligible(b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id))) \
             OR ((b.lifecycle_status='pending_deletion' AND tor_book_direct_current_eligible(b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id)) AND ($3::bytea IS NULL OR EXISTS ( \
          SELECT 1 FROM sessions pending_session JOIN users pending_user ON pending_user.id=pending_session.user_id \
          WHERE pending_session.token_hash=$3::bytea AND pending_session.revoked_at IS NULL \
            AND pending_session.expires_at>now() AND pending_user.account_state='active' \
      )))) \
      AND b.visibility_status = 'active' \
      AND NOT b.admin_hold AND NOT b.is_deleted \
      AND c.visibility = 'public' AND NOT c.admin_hold AND NOT c.is_deleted \
      AND (c.reader_released_at IS NULL OR c.reader_released_at <= now()) \
      AND (b.access_level = 'basic' OR EXISTS ( \
          SELECT 1 FROM sessions sess JOIN users acct ON acct.id = sess.user_id \
          WHERE sess.token_hash = $3::bytea AND sess.revoked_at IS NULL \
            AND sess.expires_at > now() AND acct.account_state = 'active' \
            AND ((b.access_level = 'adult' AND acct.adult_enabled) \
              OR (b.access_level = 'pro_adult' AND EXISTS ( \
                  SELECT 1 FROM user_level_grants ag \
                  WHERE ag.user_id = acct.id AND ag.level = 'pro_adult' \
                    AND ag.is_active))) \
      ))";

const CHAPTER_FIELDS: &str = "SELECT c.id, c.chapter_no, c.title, c.access_level, c.price_amount ";
const DISPLAY_KEY: &str = "COALESCE(c.display_order_key, c.chapter_no::BIGINT * 4294967296)";

fn chapter_from_row(row: PgRow) -> Result<PublicChapterLink, ReadingError> {
    Ok(PublicChapterLink {
        id: positive_id(row.try_get("id").map_err(map_db)?)?,
        number: row.try_get("chapter_no").map_err(map_db)?,
        title: row.try_get("title").map_err(map_db)?,
        is_paid: row.try_get::<String, _>("access_level").map_err(map_db)? == "paid",
        price_minor: row.try_get("price_amount").map_err(map_db)?,
    })
}

impl PgReader {
    async fn visible_toc_anchor(
        tx: &mut Transaction<'_, Postgres>,
        book_id: i64,
        chapter_id: i64,
        digest: Option<&[u8; 32]>,
    ) -> Result<Option<(PublicChapterLink, i64, i64)>, ReadingError> {
        let statement = format!(
            "{CHAPTER_FIELDS}, {DISPLAY_KEY} AS display_key, b.chapter_display_order_revision
             {VISIBLE_CHAPTERS} AND c.id = $2"
        );
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .bind(book_id)
            .bind(chapter_id)
            .bind(digest.map(|value| value.as_slice()))
            .fetch_optional(&mut **tx)
            .await
            .map_err(map_db)?
            .map(|row| {
                let key = row.try_get("display_key").map_err(map_db)?;
                let revision = row
                    .try_get("chapter_display_order_revision")
                    .map_err(map_db)?;
                Ok((chapter_from_row(row)?, key, revision))
            })
            .transpose()
    }

    // Keep an ascending order in the response even when fetching backward.
    async fn visible_toc_side(
        tx: &mut Transaction<'_, Postgres>,
        book_id: i64,
        anchor_key: i64,
        before: bool,
        limit: u16,
        digest: Option<&[u8; 32]>,
    ) -> Result<(Vec<PublicChapterLink>, bool), ReadingError> {
        let (comparison, direction) = if before { ("<", "DESC") } else { (">", "ASC") };
        let statement = format!(
            "{CHAPTER_FIELDS}{VISIBLE_CHAPTERS} \
             AND {DISPLAY_KEY} {comparison} $2 \
             ORDER BY {DISPLAY_KEY} {direction} LIMIT $4"
        );
        // Only the two fixed comparison/direction pairs are interpolated.
        let rows = sqlx::query(sqlx::AssertSqlSafe(statement))
            .bind(book_id)
            .bind(anchor_key)
            .bind(digest.map(|value| value.as_slice()))
            .bind(i64::from(limit) + 1)
            .fetch_all(&mut **tx)
            .await
            .map_err(map_db)?;
        let has_more = rows.len() > usize::from(limit);
        let mut chapters = rows
            .into_iter()
            .take(usize::from(limit))
            .map(chapter_from_row)
            .collect::<Result<Vec<_>, _>>()?;
        if before {
            chapters.reverse();
        }
        Ok((chapters, has_more))
    }

    /// A public TOC window, centered on an eligible chapter or extended from a
    /// cursor already issued to the browser. Cursors never grant read access.
    pub async fn public_toc_window_for_session(
        &self,
        book_id: u64,
        position: TocWindowPosition,
        limit: u16,
        digest: Option<&[u8; 32]>,
    ) -> Result<Option<TocWindowPage>, ReadingError> {
        self.public_toc_window_for_session_at_revision(book_id, position, limit, digest, 0)
            .await
    }

    pub async fn public_toc_window_for_session_at_revision(
        &self,
        book_id: u64,
        position: TocWindowPosition,
        limit: u16,
        digest: Option<&[u8; 32]>,
        expected_revision: i64,
    ) -> Result<Option<TocWindowPage>, ReadingError> {
        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(ReadingError::InvalidPage);
        }
        let book_id = i64::try_from(book_id).map_err(|_| ReadingError::InvalidPage)?;
        if book_id <= 0 {
            return Err(ReadingError::InvalidPage);
        }
        let anchor_id = match position {
            TocWindowPosition::Around(id) => {
                i64::try_from(id).map_err(|_| ReadingError::InvalidPage)?
            }
            TocWindowPosition::Before(cursor) | TocWindowPosition::After(cursor) => {
                cursor.chapter_id
            }
        };
        if anchor_id <= 0 {
            return Err(ReadingError::InvalidPage);
        }
        // Anchor, both sides and count must see one TOC revision.
        let mut tx = self.pool.begin().await.map_err(map_db)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(map_db)?;
        let Some((anchor_chapter, anchor_key, revision)) =
            Self::visible_toc_anchor(&mut tx, book_id, anchor_id, digest).await?
        else {
            return Ok(None);
        };
        let anchor = TocCursor {
            chapter_no: anchor_chapter.number,
            chapter_id: i64::try_from(anchor_chapter.id).map_err(|_| ReadingError::Unavailable)?,
        };
        if let TocWindowPosition::Before(cursor) | TocWindowPosition::After(cursor) = position
            && (cursor != anchor || expected_revision != revision)
        {
            return Err(ReadingError::InvalidPage);
        }

        let (chapters, has_before, has_after, total_chapters) = match position {
            TocWindowPosition::Around(_) => {
                let before_limit = (limit - 1) / 2;
                let after_limit = limit - 1 - before_limit;
                let (mut older, has_before) = Self::visible_toc_side(
                    &mut tx,
                    book_id,
                    anchor_key,
                    true,
                    before_limit,
                    digest,
                )
                .await?;
                let (newer, has_after) = Self::visible_toc_side(
                    &mut tx,
                    book_id,
                    anchor_key,
                    false,
                    after_limit,
                    digest,
                )
                .await?;
                older.push(anchor_chapter);
                older.extend(newer);
                // Counts only published, visible metadata for an eligible book.
                // The initial request needs the count; subsequent pages do not.
                let statement = format!("SELECT COUNT(*) {}", VISIBLE_CHAPTERS.replace("$3", "$2"));
                // Only a fixed placeholder in a static SQL fragment is replaced.
                let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(statement))
                    .bind(book_id)
                    .bind(digest.map(|value| value.as_slice()))
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(map_db)?;
                (older, has_before, has_after, Some(total))
            }
            TocWindowPosition::Before(_) => {
                let (older, has_more) =
                    Self::visible_toc_side(&mut tx, book_id, anchor_key, true, limit, digest)
                        .await?;
                (older, has_more, true, None)
            }
            TocWindowPosition::After(_) => {
                let (newer, has_more) =
                    Self::visible_toc_side(&mut tx, book_id, anchor_key, false, limit, digest)
                        .await?;
                (newer, true, has_more, None)
            }
        };
        let before_cursor = if has_before {
            chapters
                .first()
                .map(|chapter| TocCursor::encode_at_revision(chapter.number, chapter.id, revision))
        } else {
            None
        };
        let after_cursor = if has_after {
            chapters
                .last()
                .map(|chapter| TocCursor::encode_at_revision(chapter.number, chapter.id, revision))
        } else {
            None
        };
        tx.commit().await.map_err(map_db)?;
        Ok(Some(TocWindowPage {
            chapters,
            before_cursor,
            after_cursor,
            total_chapters,
        }))
    }
}
