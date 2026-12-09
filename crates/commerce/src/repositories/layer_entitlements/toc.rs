//! D-05: paged Layer CURRENT navigation, no purchase IDs, body or S3 grants.
//! Every paid chapter is independently authorized by the same Layer policy
//! that gates its encrypted delivery, rather than by book membership alone.
use super::*;
use crate::services::reader_views::{
    LayerTocAccess, LayerTocAnchor, LayerTocChapter, LayerTocWindow, MixedTocCursor, MixedTocSide,
};
use sqlx::Row;

impl PgLayerChapterEntitlements {
    /// Resolve the actual chapter number and names only after live D Layer
    /// entitlement for this concrete CURRENT edition has been verified.
    pub async fn toc_anchor(
        &self,
        actor: PositiveId,
        chapter_id: PositiveId,
    ) -> Result<LayerTocAnchor, DeliveryError> {
        self.toc_anchor_with_revision(actor, chapter_id)
            .await
            .map(|(anchor, _)| anchor)
    }

    pub async fn toc_anchor_with_revision(
        &self,
        actor: PositiveId,
        chapter_id: PositiveId,
    ) -> Result<(LayerTocAnchor, i64), DeliveryError> {
        match self
            .resolve_entitlement(Actor { user_id: actor }, chapter_id, None)
            .await?
        {
            EntitlementDecision::Allowed { pinned } if pinned.chapter_id == chapter_id => {}
            EntitlementDecision::Allowed { .. } => return Err(DeliveryError::Conflict),
            EntitlementDecision::Denied {
                reason: DenialReason::Hidden,
            } => return Err(DeliveryError::Hidden),
            EntitlementDecision::Denied { .. } => return Err(DeliveryError::Denied),
        }
        let row = sqlx::query(
            "SELECT c.book_id, c.chapter_no, c.title AS chapter_title,
                    b.title AS book_title, b.chapter_display_order_revision,
                    (b.lifecycle_status='ordinary_deleted'
                     AND b.ordinary_deleted_at IS NOT NULL) AS ordinary_deleted
             FROM chapters c JOIN books b ON b.id=c.book_id WHERE c.id=$1",
        )
        .bind(chapter_id.get())
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?
        .ok_or(DeliveryError::Unavailable)?;
        let revision = row
            .try_get("chapter_display_order_revision")
            .map_err(|_| DeliveryError::Unavailable)?;
        let anchor = LayerTocAnchor {
            book_id: row
                .try_get("book_id")
                .map_err(|_| DeliveryError::Unavailable)?,
            chapter_id: chapter_id.get(),
            chapter_no: row
                .try_get("chapter_no")
                .map_err(|_| DeliveryError::Unavailable)?,
            chapter_title: row
                .try_get("chapter_title")
                .map_err(|_| DeliveryError::Unavailable)?,
            book_title: row
                .try_get("book_title")
                .map_err(|_| DeliveryError::Unavailable)?,
            ordinary_deleted: row
                .try_get("ordinary_deleted")
                .map_err(|_| DeliveryError::Unavailable)?,
        };
        Ok((anchor, revision))
    }

    /// Keyset page around a D-authorized Layer chapter. An arbitrary cursor
    /// can move within its book but never grant access to another chapter.
    pub async fn layer_toc_window(
        &self,
        actor: PositiveId,
        chapter_id: PositiveId,
        cursor: MixedTocCursor,
        side: MixedTocSide,
        limit: u16,
    ) -> Result<LayerTocWindow, DeliveryError> {
        self.layer_toc_window_at_revision(actor, chapter_id, (cursor, None), side, limit)
            .await
    }

    pub async fn layer_toc_window_at_revision(
        &self,
        actor: PositiveId,
        chapter_id: PositiveId,
        request: (MixedTocCursor, Option<i64>),
        side: MixedTocSide,
        limit: u16,
    ) -> Result<LayerTocWindow, DeliveryError> {
        let (cursor, expected_revision) = request;
        if !(1..=60).contains(&limit) || cursor.chapter_no <= 0 || cursor.chapter_id <= 0 {
            return Err(DeliveryError::Invalid);
        }
        self.toc_anchor(actor, chapter_id).await?;
        // Keep the cursor lookup and row ordering on the same display revision.
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| DeliveryError::Unavailable)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(|_| DeliveryError::Unavailable)?;
        let revision: i64 = sqlx::query_scalar(
            "SELECT b.chapter_display_order_revision FROM chapters anchor
             JOIN books b ON b.id=anchor.book_id
             JOIN chapters c ON c.book_id=anchor.book_id
             WHERE anchor.id=$1 AND c.id=$2 AND c.chapter_no=$3",
        )
        .bind(chapter_id.get())
        .bind(cursor.chapter_id)
        .bind(cursor.chapter_no)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| DeliveryError::Unavailable)?
        .ok_or(DeliveryError::Invalid)?;
        if expected_revision.is_some_and(|expected| revision != expected) {
            return Err(DeliveryError::Conflict);
        }
        let (comparison, order) = match side {
            MixedTocSide::Before => ("<", "DESC"),
            MixedTocSide::After => (">", "ASC"),
        };
        // B publication/age/visibility guards; no preview or unpublished text.
        // All paid rows below receive a second independent D CURRENT check.
        let sql = format!(
            "SELECT c.id AS chapter_id, c.chapter_no, c.title, c.access_level,
                    (b.visibility<>'public' AND
                     b.lifecycle_status IN ('pending_deletion','ordinary_deleted')) AS archived_free
             FROM chapters anchor
             JOIN chapters c ON c.book_id=anchor.book_id
             JOIN chapters edge ON edge.book_id=anchor.book_id AND edge.id=$4 AND edge.chapter_no=$3
             JOIN books b ON b.id=c.book_id
             JOIN users viewer ON viewer.id=$1 AND viewer.account_state='active'
             WHERE anchor.id=$2
               AND (b.visibility='public' OR b.lifecycle_status='pending_deletion' OR
                    (b.lifecycle_status='ordinary_deleted'
                     AND b.ordinary_deleted_at IS NOT NULL))
               AND b.visibility_status='active'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND (b.access_level='basic'
                 OR (b.access_level='adult' AND viewer.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                    SELECT 1 FROM user_level_grants g
                    WHERE g.user_id=viewer.id AND g.level='pro_adult' AND g.is_active
                 )))
               AND c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
               AND (c.access_level='free' OR
                    (c.access_level='paid' AND c.price_amount>0))
               AND (
                   EXISTS (
                       SELECT 1 FROM chapter_publications publication
                       JOIN chapter_versions v ON v.id=publication.version_id
                           AND v.chapter_id=c.id
                       WHERE publication.chapter_id=c.id
                         AND (c.access_level='paid' OR b.visibility='public')
                   )
                   OR (
                       c.access_level='free' AND b.visibility<>'public'
                       AND b.lifecycle_status IN ('pending_deletion','ordinary_deleted')
                       AND EXISTS (
                           SELECT 1 FROM book_layer_free_archive_versions frozen
                           JOIN book_ordinary_deletion_requests request
                             ON request.book_id=frozen.book_id
                            AND request.request_revision=frozen.request_revision
                           WHERE frozen.book_id=b.id AND frozen.chapter_id=c.id
                             AND (
                                 (b.lifecycle_status='pending_deletion'
                                  AND b.lifecycle_revision=frozen.request_revision)
                                 OR
                                 (b.lifecycle_status='ordinary_deleted'
                                  AND b.ordinary_deleted_at IS NOT NULL
                                  AND b.lifecycle_revision=frozen.request_revision+1)
                             )
                       )
                   )
               )
               AND COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296) {comparison}
                   COALESCE(edge.display_order_key,edge.chapter_no::BIGINT * 4294967296)
             ORDER BY COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296) {order} LIMIT $5"
        );
        // Comparison and order are fixed enum-selected SQL fragments, not input text.
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(actor.get())
            .bind(chapter_id.get())
            .bind(cursor.chapter_no)
            .bind(cursor.chapter_id)
            .bind(i64::from(limit) + 1)
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| DeliveryError::Unavailable)?;
        tx.commit().await.map_err(|_| DeliveryError::Unavailable)?;
        let has_more = rows.len() > usize::from(limit);
        let mut chapters = Vec::with_capacity(usize::from(limit));
        for row in rows.into_iter().take(usize::from(limit)) {
            let id: i64 = row
                .try_get("chapter_id")
                .map_err(|_| DeliveryError::Unavailable)?;
            let number: i32 = row
                .try_get("chapter_no")
                .map_err(|_| DeliveryError::Unavailable)?;
            let title: String = row
                .try_get("title")
                .map_err(|_| DeliveryError::Unavailable)?;
            let kind: String = row
                .try_get("access_level")
                .map_err(|_| DeliveryError::Unavailable)?;
            let archived_free: bool = row
                .try_get("archived_free")
                .map_err(|_| DeliveryError::Unavailable)?;
            let access = if kind == "free" && archived_free {
                let chapter = PositiveId::new(id).map_err(|_| DeliveryError::Unavailable)?;
                // A stored publication snapshot alone does not grant access.
                // Reuse the exact historic term authority of the FREE signer.
                let archived = self.archived_free_version(actor, chapter).await?;
                match archived {
                    Some(_) => LayerTocAccess::ArchivedFree,
                    None => return Err(DeliveryError::Denied),
                }
            } else if kind == "free" {
                LayerTocAccess::PublicFree
            } else if kind == "paid" {
                let chapter = PositiveId::new(id).map_err(|_| DeliveryError::Unavailable)?;
                match self
                    .resolve_entitlement(Actor { user_id: actor }, chapter, None)
                    .await?
                {
                    EntitlementDecision::Allowed { pinned } if pinned.chapter_id == chapter => {}
                    _ => return Err(DeliveryError::Denied),
                }
                LayerTocAccess::Subscription
            } else {
                return Err(DeliveryError::Unavailable);
            };
            chapters.push(LayerTocChapter {
                chapter_id: id,
                chapter_no: number,
                title,
                access,
            });
        }
        if matches!(side, MixedTocSide::Before) {
            chapters.reverse();
        }
        let next_cursor = if has_more {
            let edge = if matches!(side, MixedTocSide::Before) {
                chapters.first()
            } else {
                chapters.last()
            };
            edge.map(|c| {
                MixedTocCursor {
                    chapter_no: c.chapter_no,
                    chapter_id: c.chapter_id,
                }
                .encode_at_revision(revision)
            })
        } else {
            None
        };
        Ok(LayerTocWindow {
            chapters,
            next_cursor,
        })
    }
}
