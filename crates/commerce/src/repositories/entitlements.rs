//! D-03: PostgreSQL authority for a directly purchased, pinned chapter version.
//! This implementation never reads progress, book visibility or a client version.
mod toc_window;
mod upgrades;
use crate::services::entitlements::{decide_direct_purchase, DirectPurchaseRecord};
use async_trait::async_trait;
use sqlx::{PgPool, Row};
use tor_contracts::paid_delivery::{
    Actor, DeliveryError, DenialReason, EntitlementDecision, EntitlementPort, PositiveId,
};

pub use crate::services::reader_views::{
    MixedBookToc, MixedTocAccess, MixedTocChapter, ReadableBookToc, ReadablePurchase,
    ReadablePurchaseLink, ReadablePurchasesPage,
};

#[derive(Clone)]
pub struct PgDirectEntitlements {
    pool: PgPool,
}

impl PgDirectEntitlements {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Resolve only display metadata for a confirmed, still-readable
    /// purchase. No historical or public visibility bypass, body, or S3 key.
    /// The caller must also check D entitlement before rendering the page.
    pub async fn readable_purchase_detail(
        &self,
        actor: PositiveId,
        chapter_id: PositiveId,
        purchase_id: PositiveId,
    ) -> Result<Option<ReadablePurchase>, DeliveryError> {
        let row = sqlx::query(
            "SELECT c.book_id, p.id AS purchase_id, p.chapter_id, p.version_id,
                    v.version_no, c.chapter_no,
                    b.title AS book_title, c.title AS chapter_title
             FROM library_purchased_chapters l
             JOIN tor_reader_purchases p
               ON p.id=l.purchase_id AND p.user_id=l.user_id
              AND p.chapter_id=l.chapter_id AND p.original_version_id=l.active_version_id
             JOIN chapters c ON c.id=p.chapter_id
             JOIN books b ON b.id=c.book_id
             JOIN chapter_versions v ON v.chapter_id=p.chapter_id AND v.id=p.version_id
             WHERE l.user_id=$1 AND p.chapter_id=$2 AND p.id=$3
               AND tor_purchase_version_readable($1,p.id,p.chapter_id,p.version_id)",
        )
        .bind(actor.get())
        .bind(chapter_id.get())
        .bind(purchase_id.get())
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?;
        row.map(|row| {
            Ok(ReadablePurchase {
                book_id: row
                    .try_get("book_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                purchase_id: row
                    .try_get("purchase_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                chapter_id: row
                    .try_get("chapter_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                version_id: row
                    .try_get("version_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                version_no: row
                    .try_get("version_no")
                    .map_err(|_| DeliveryError::Unavailable)?,
                chapter_no: row
                    .try_get("chapter_no")
                    .map_err(|_| DeliveryError::Unavailable)?,
                book_title: row
                    .try_get("book_title")
                    .map_err(|_| DeliveryError::Unavailable)?,
                chapter_title: row
                    .try_get("chapter_title")
                    .map_err(|_| DeliveryError::Unavailable)?,
            })
        })
        .transpose()
    }

    /// Only chapters of the anchor purchase's book that still have D rights.
    /// Nearest 100 purchased chapters keep the current edition in the list
    /// even when the book contains hundreds of chapters. No progress grants.
    pub async fn readable_book_toc(
        &self,
        actor: PositiveId,
        chapter_id: PositiveId,
        purchase_id: PositiveId,
    ) -> Result<ReadableBookToc, DeliveryError> {
        let mut rows = sqlx::query(
            "WITH anchor AS (
                SELECT c.book_id,
                       COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296) AS display_key
                FROM library_purchased_chapters l
                JOIN tor_reader_purchases p
                  ON p.id=l.purchase_id AND p.user_id=l.user_id
                 AND p.chapter_id=l.chapter_id AND p.original_version_id=l.active_version_id
                JOIN chapters c ON c.id=p.chapter_id
                WHERE l.user_id=$1 AND p.chapter_id=$2 AND p.id=$3
                  AND tor_purchase_version_readable($1,p.id,p.chapter_id,p.version_id)
            )
            SELECT c.book_id, p.id AS purchase_id, p.chapter_id, p.version_id,
                   v.version_no, c.chapter_no,
                   COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296) AS display_key,
                   b.title AS book_title, c.title AS chapter_title
            FROM anchor a
            JOIN chapters c ON c.book_id=a.book_id
            JOIN books b ON b.id=c.book_id
            JOIN tor_reader_purchases p ON p.chapter_id=c.id
            JOIN library_purchased_chapters l
              ON l.purchase_id=p.id AND l.user_id=p.user_id
             AND l.chapter_id=p.chapter_id AND l.active_version_id=p.original_version_id
            JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=p.chapter_id
            WHERE l.user_id=$1
              AND tor_purchase_version_readable($1,p.id,p.chapter_id,p.version_id)
            ORDER BY ABS(COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296)-a.display_key),
                     display_key, p.id
            LIMIT 101",
        )
        .bind(actor.get())
        .bind(chapter_id.get())
        .bind(purchase_id.get())
        .fetch_all(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?;
        let truncated = rows.len() > 100;
        rows.truncate(100);
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            let key: i64 = row
                .try_get("display_key")
                .map_err(|_| DeliveryError::Unavailable)?;
            let detail = ReadablePurchase {
                book_id: row
                    .try_get("book_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                purchase_id: row
                    .try_get("purchase_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                chapter_id: row
                    .try_get("chapter_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                version_id: row
                    .try_get("version_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                version_no: row
                    .try_get("version_no")
                    .map_err(|_| DeliveryError::Unavailable)?,
                chapter_no: row
                    .try_get("chapter_no")
                    .map_err(|_| DeliveryError::Unavailable)?,
                book_title: row
                    .try_get("book_title")
                    .map_err(|_| DeliveryError::Unavailable)?,
                chapter_title: row
                    .try_get("chapter_title")
                    .map_err(|_| DeliveryError::Unavailable)?,
            };
            items.push((key, detail));
        }
        items.sort_by_key(|(key, item)| (*key, item.purchase_id));
        let items = items.into_iter().map(|(_, item)| item).collect();
        Ok(ReadableBookToc { items, truncated })
    }

    /// NEwBOO's combined table of contents. Public rows follow B's actual
    /// chapter visibility, release and publication predicates. Private rows
    /// require an independent canonical D check for every pinned edition.
    /// Unpublished rows without an owned purchase must never be enumerated.
    pub async fn mixed_book_toc(
        &self,
        actor: PositiveId,
        chapter_id: PositiveId,
        purchase_id: PositiveId,
    ) -> Result<MixedBookToc, DeliveryError> {
        self.mixed_book_toc_with_revision(actor, chapter_id, purchase_id)
            .await
            .map(|(toc, _)| toc)
    }

    pub async fn mixed_book_toc_with_revision(
        &self,
        actor: PositiveId,
        chapter_id: PositiveId,
        purchase_id: PositiveId,
    ) -> Result<(MixedBookToc, i64), DeliveryError> {
        let rows = sqlx::query(
            "WITH anchor AS (
                SELECT c.book_id,
                       COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296) AS display_key
                FROM library_purchased_chapters l
                JOIN tor_reader_purchases p
                  ON p.id=l.purchase_id AND p.user_id=l.user_id
                 AND p.chapter_id=l.chapter_id AND p.original_version_id=l.active_version_id
                JOIN chapters c ON c.id=p.chapter_id
                WHERE l.user_id=$1 AND p.chapter_id=$2 AND p.id=$3
                  AND tor_purchase_version_readable($1,p.id,p.chapter_id,p.version_id)
            )
            SELECT c.id AS chapter_id, c.chapter_no, c.title AS chapter_title,
                   c.access_level, c.price_amount,
                   COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296) AS display_key,
                   b.chapter_display_order_revision,
                   owned.purchase_id, owned.version_id, owned.version_no
            FROM anchor a
            JOIN chapters c ON c.book_id=a.book_id
            JOIN books b ON b.id=c.book_id
            LEFT JOIN LATERAL (
                SELECT p.id AS purchase_id, p.version_id, v.version_no
                FROM library_purchased_chapters l
                JOIN tor_reader_purchases p
                  ON p.id=l.purchase_id AND p.user_id=l.user_id
                 AND p.chapter_id=l.chapter_id AND p.original_version_id=l.active_version_id
                JOIN chapter_versions v
                  ON v.chapter_id=p.chapter_id AND v.id=p.version_id
                WHERE l.user_id=$1 AND l.chapter_id=c.id
                  AND tor_purchase_version_readable($1,p.id,p.chapter_id,p.version_id)
                LIMIT 1
            ) owned ON TRUE
            WHERE owned.purchase_id IS NOT NULL
               OR (b.visibility='public' AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
                   AND c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
                   AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
                   AND EXISTS (
                     SELECT 1 FROM chapter_publications cp
                     JOIN chapter_versions pv
                       ON pv.chapter_id=cp.chapter_id AND pv.id=cp.version_id
                     WHERE cp.chapter_id=c.id
                   ))
            ORDER BY ABS(COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296)-a.display_key),
                     display_key, c.id
            LIMIT 101",
        )
        .bind(actor.get())
        .bind(chapter_id.get())
        .bind(purchase_id.get())
        .fetch_all(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?;
        let truncated = rows.len() > 100;
        let display_revision = rows
            .first()
            .map(|row| row.try_get("chapter_display_order_revision"))
            .transpose()
            .map_err(|_| DeliveryError::Unavailable)?
            .unwrap_or(0);
        let mut chapters = Vec::with_capacity(rows.len().min(100));
        for row in rows.into_iter().take(100) {
            let owned_id: Option<i64> = row
                .try_get("purchase_id")
                .map_err(|_| DeliveryError::Unavailable)?;
            let access = if let Some(purchase_id) = owned_id {
                MixedTocAccess::Purchased {
                    purchase_id,
                    version_id: row
                        .try_get("version_id")
                        .map_err(|_| DeliveryError::Unavailable)?,
                    version_no: row
                        .try_get("version_no")
                        .map_err(|_| DeliveryError::Unavailable)?,
                }
            } else {
                let kind: String = row
                    .try_get("access_level")
                    .map_err(|_| DeliveryError::Unavailable)?;
                if kind == "free" {
                    MixedTocAccess::PublicFree
                } else {
                    MixedTocAccess::Locked {
                        price_minor: row
                            .try_get("price_amount")
                            .map_err(|_| DeliveryError::Unavailable)?,
                    }
                }
            };
            let key: i64 = row
                .try_get("display_key")
                .map_err(|_| DeliveryError::Unavailable)?;
            let chapter = MixedTocChapter {
                chapter_id: row
                    .try_get("chapter_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                chapter_no: row
                    .try_get("chapter_no")
                    .map_err(|_| DeliveryError::Unavailable)?,
                title: row
                    .try_get("chapter_title")
                    .map_err(|_| DeliveryError::Unavailable)?,
                access,
            };
            chapters.push((key, chapter));
        }
        chapters.sort_by_key(|(key, chapter)| (*key, chapter.chapter_id));
        let chapters = chapters.into_iter().map(|(_, chapter)| chapter).collect();
        Ok((
            MixedBookToc {
                chapters,
                truncated,
            },
            display_revision,
        ))
    }

    /// A bounded, actor-scoped batch lookup for the follow feed. Only D's
    /// canonical non-revoked exact-version policy may label a chapter owned.
    /// A link is navigation metadata; grant issuance rechecks D separately.
    pub async fn readable_purchase_links(
        &self,
        actor: PositiveId,
        chapter_ids: &[i64],
    ) -> Result<Vec<ReadablePurchaseLink>, DeliveryError> {
        if chapter_ids.len() > 30 {
            return Err(DeliveryError::Denied);
        }
        self.readable_purchase_links_for_book_page(actor, chapter_ids)
            .await
    }

    /// The public SSR TOC is already bounded to 100 published chapter IDs.
    /// Use the same exact-version authority in one round trip, never N+1.
    pub async fn readable_purchase_links_for_book_page(
        &self,
        actor: PositiveId,
        chapter_ids: &[i64],
    ) -> Result<Vec<ReadablePurchaseLink>, DeliveryError> {
        if chapter_ids.len() > 100 || chapter_ids.iter().any(|id| *id <= 0) {
            return Err(DeliveryError::Denied);
        }
        if chapter_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            "SELECT l.chapter_id, p.id AS purchase_id
             FROM library_purchased_chapters l
             JOIN tor_reader_purchases p
               ON p.id=l.purchase_id AND p.user_id=l.user_id
              AND p.chapter_id=l.chapter_id AND p.original_version_id=l.active_version_id
             WHERE l.user_id=$1 AND l.chapter_id=ANY($2::bigint[])
               AND tor_purchase_version_readable($1,p.id,p.chapter_id,p.version_id)
             ORDER BY l.chapter_id",
        )
        .bind(actor.get())
        .bind(chapter_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?;
        rows.into_iter()
            .map(|row| {
                Ok(ReadablePurchaseLink {
                    chapter_id: row
                        .try_get("chapter_id")
                        .map_err(|_| DeliveryError::Unavailable)?,
                    purchase_id: row
                        .try_get("purchase_id")
                        .map_err(|_| DeliveryError::Unavailable)?,
                })
            })
            .collect()
    }

    /// D-owned list for the authenticated reader. A purchase ID is only a
    /// navigation cursor, never an entitlement, and is never client-scoped.
    /// The same canonical SQL policy guards both this list and paid grants.
    pub async fn readable_purchases(
        &self,
        actor: PositiveId,
        before: Option<PositiveId>,
    ) -> Result<ReadablePurchasesPage, DeliveryError> {
        let mut rows = sqlx::query(
            "SELECT c.book_id, p.id AS purchase_id, p.chapter_id, p.version_id,
                    v.version_no, c.chapter_no,
                    b.title AS book_title, c.title AS chapter_title
             FROM library_purchased_chapters l
             JOIN tor_reader_purchases p
               ON p.id=l.purchase_id AND p.user_id=l.user_id
              AND p.chapter_id=l.chapter_id AND p.original_version_id=l.active_version_id
             JOIN chapters c ON c.id=p.chapter_id
             JOIN books b ON b.id=c.book_id
             JOIN chapter_versions v ON v.chapter_id=p.chapter_id AND v.id=p.version_id
             WHERE l.user_id=$1
               AND ($2::BIGINT IS NULL OR p.id<$2)
               AND tor_purchase_version_readable($1,p.id,p.chapter_id,p.version_id)
             ORDER BY p.id DESC
             LIMIT 31",
        )
        .bind(actor.get())
        .bind(before.map(PositiveId::get))
        .fetch_all(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?;
        let more = rows.len() > 30;
        rows.truncate(30);
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            items.push(ReadablePurchase {
                book_id: row
                    .try_get("book_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                purchase_id: row
                    .try_get("purchase_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                chapter_id: row
                    .try_get("chapter_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                version_id: row
                    .try_get("version_id")
                    .map_err(|_| DeliveryError::Unavailable)?,
                version_no: row
                    .try_get("version_no")
                    .map_err(|_| DeliveryError::Unavailable)?,
                chapter_no: row
                    .try_get("chapter_no")
                    .map_err(|_| DeliveryError::Unavailable)?,
                book_title: row
                    .try_get("book_title")
                    .map_err(|_| DeliveryError::Unavailable)?,
                chapter_title: row
                    .try_get("chapter_title")
                    .map_err(|_| DeliveryError::Unavailable)?,
            });
        }
        let next_after = if more {
            items.last().map(|row| row.purchase_id)
        } else {
            None
        };
        Ok(ReadablePurchasesPage { items, next_after })
    }
}

#[async_trait]
impl EntitlementPort for PgDirectEntitlements {
    async fn resolve_entitlement(
        &self,
        actor: Actor,
        chapter_id: PositiveId,
        purchase_id: Option<PositiveId>,
    ) -> Result<EntitlementDecision, DeliveryError> {
        // Optional purchase identity is only a filter: it never substitutes
        // for matching authenticated actor + confirmed non-revoked purchase.
        let row = sqlx::query(
            "SELECT p.version_id AS version_id,
                    (r.purchase_id IS NOT NULL) AS revoked,
                    (b.admin_hold OR c.admin_hold) AS admin_hold,
                    (b.visibility_status='blocked') AS legal_blocked,
                    (b.is_deleted OR c.is_deleted) AS hard_deleted,
                    tor_purchase_version_readable(
                        $1, p.id, p.chapter_id, p.version_id
                    ) AS canonical_readable,
                    CASE
                      WHEN b.access_level='basic' THEN FALSE
                      WHEN b.access_level='adult' THEN NOT COALESCE(viewer.adult_enabled,FALSE)
                      WHEN b.access_level='pro_adult' THEN NOT EXISTS (
                          SELECT 1 FROM user_level_grants age
                          WHERE age.user_id=p.user_id AND age.level='pro_adult'
                            AND age.is_active
                      )
                      ELSE TRUE
                    END AS age_denied
             FROM library_purchased_chapters l
             JOIN tor_reader_purchases p
               ON p.id=l.purchase_id AND p.user_id=l.user_id
              AND p.chapter_id=l.chapter_id AND p.original_version_id=l.active_version_id
             JOIN chapter_versions v
               ON v.id=p.version_id AND v.chapter_id=p.chapter_id
             JOIN chapters c ON c.id=p.chapter_id
             JOIN books b ON b.id=c.book_id
             LEFT JOIN users viewer ON viewer.id=p.user_id
             LEFT JOIN chapter_purchase_revocations r ON r.purchase_id=p.id
             WHERE l.user_id=$1 AND l.chapter_id=$2
               AND ($3::BIGINT IS NULL OR p.id=$3)",
        )
        .bind(actor.user_id.get())
        .bind(chapter_id.get())
        .bind(purchase_id.map(PositiveId::get))
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?;
        // Separate a normal revoked age permission from an unknown/broken
        // canonical purchase. Both are fail-closed, but only the latter is 503.
        let age_denied = row
            .as_ref()
            .map(|row| row.try_get::<bool, _>("age_denied"))
            .transpose()
            .map_err(|_| DeliveryError::Unavailable)?
            .unwrap_or(false);
        let record = row
            .map(|row| {
                Ok(DirectPurchaseRecord {
                    purchased_version_id: row
                        .try_get("version_id")
                        .map_err(|_| DeliveryError::Unavailable)?,
                    revoked: row
                        .try_get("revoked")
                        .map_err(|_| DeliveryError::Unavailable)?,
                    admin_hold: row
                        .try_get("admin_hold")
                        .map_err(|_| DeliveryError::Unavailable)?,
                    legal_blocked: row
                        .try_get("legal_blocked")
                        .map_err(|_| DeliveryError::Unavailable)?,
                    hard_deleted: row
                        .try_get("hard_deleted")
                        .map_err(|_| DeliveryError::Unavailable)?,
                    canonical_readable: row
                        .try_get("canonical_readable")
                        .map_err(|_| DeliveryError::Unavailable)?,
                })
            })
            .transpose()?;
        let decision = decide_direct_purchase(chapter_id, record);
        if age_denied
            && matches!(
                &decision,
                EntitlementDecision::Denied {
                    reason: DenialReason::Unknown
                }
            )
        {
            return Ok(EntitlementDecision::Denied {
                reason: DenialReason::Locked,
            });
        }
        Ok(decision)
    }
}
