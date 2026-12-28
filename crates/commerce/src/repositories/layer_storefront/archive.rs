//! D-05: private, bounded archive summary for already paid Layer terms.
//! A historical Book title never comes from the public Layer storefront.
//! Only live, actor-owned pre-deletion terms can enumerate its immutable reading entry.
use super::{ArchivedLayerBook, ArchivedLayerReader, LayerTermCard};
use crate::domain::layers::LayerError;
use sqlx::{PgPool, Row};
use std::collections::HashMap;

pub(super) async fn list_owned_archived_books(
    actor: i64,
    pool: &PgPool,
    terms: &[LayerTermCard],
) -> Result<HashMap<i64, Vec<ArchivedLayerBook>>, LayerError> {
    let ids: Vec<i64> = terms.iter().map(|term| term.term_id).collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    // Keep the paid entry when one exists. Otherwise link one verifiable
    // frozen FREE edition; the private destination independently checks D/B/G.
    let rows = sqlx::query(
        "SELECT t.id AS term_id,b.id AS book_id,b.title,
                entry.chapter_id,entry.reader_kind
         FROM commerce_layer_terms t
         JOIN users viewer ON viewer.id=t.user_id
              AND viewer.account_state='active'
         JOIN books b ON b.lifecycle_status='ordinary_deleted'
              AND b.ordinary_deleted_at IS NOT NULL
              AND b.visibility_status='active'
              AND NOT b.admin_hold AND NOT b.is_deleted
         JOIN LATERAL (
           SELECT c.id AS chapter_id,c.chapter_no,1 AS reader_kind
           FROM chapters c JOIN chapter_publications cp ON cp.chapter_id=c.id
           WHERE c.book_id=b.id AND c.visibility='public'
             AND c.access_level='paid' AND c.price_amount>0
             AND NOT c.admin_hold AND NOT c.is_deleted
             AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
           UNION ALL
           SELECT c.id,c.chapter_no,
                  CASE WHEN g.placement_kind='pack' THEN 3 ELSE 2 END
           FROM book_layer_free_archive_versions snapshot
           JOIN chapters c ON c.id=snapshot.chapter_id AND c.book_id=b.id
           JOIN chapter_versions v ON v.id=snapshot.version_id AND v.chapter_id=c.id
           LEFT JOIN free_edition_active_storage a
             ON a.chapter_id=c.id AND a.version_id=v.id
           LEFT JOIN free_edition_storage_generations g
             ON g.chapter_id=a.chapter_id AND g.version_id=a.version_id
             AND g.generation=a.generation
           LEFT JOIN free_storage_packs p ON p.id=g.pack_id
           LEFT JOIN free_chapter_storage_objects f
             ON f.chapter_id=c.id AND f.version_id=v.id AND f.sha256=v.content_sha256
           LEFT JOIN d001_free_single_admission_gates gate
             ON gate.chapter_id=f.chapter_id AND gate.version_id=f.version_id
             AND gate.sealed_at IS NULL
           WHERE snapshot.book_id=b.id AND snapshot.request_revision=b.lifecycle_revision-1
             AND c.visibility='public' AND c.access_level='free' AND c.price_amount=0
             AND NOT c.admin_hold AND NOT c.is_deleted
             AND (
                 (g.placement_kind='pack' AND p.id IS NOT NULL
                  AND g.content_sha256=v.content_sha256 AND g.size_bytes BETWEEN 1 AND 200000)
                 OR
                 (g.placement_kind IS DISTINCT FROM 'pack' AND gate.chapter_id IS NOT NULL
                  AND f.size_bytes BETWEEN 1 AND 200000)
             )
           ORDER BY reader_kind,chapter_no,chapter_id
           LIMIT 1
         ) entry ON true
         WHERE t.user_id=$1 AND t.id=ANY($2::bigint[])
           AND EXISTS (
               SELECT 1 FROM commerce_layer_terms legacy
               WHERE legacy.user_id=t.user_id
                 AND legacy.layer_id=t.layer_id
                 AND legacy.access_origin_version_id=t.access_origin_version_id
                 AND legacy.purchased_at<COALESCE((
                     SELECT req.requested_at
                     FROM book_ordinary_deletion_requests req
                     WHERE req.book_id=b.id
                       AND req.request_revision=b.lifecycle_revision-1
                 ),b.ordinary_deleted_at)
                 AND (legacy.expires_at IS NULL OR
                      legacy.expires_at>COALESCE((
                          SELECT req.requested_at
                          FROM book_ordinary_deletion_requests req
                          WHERE req.book_id=b.id
                            AND req.request_revision=b.lifecycle_revision-1
                      ),b.ordinary_deleted_at))
           )
           AND t.started_at<=now()
           AND (t.expires_at IS NULL OR t.expires_at>now())
           AND NOT EXISTS (
               SELECT 1 FROM commerce_layer_term_revocations r
               WHERE r.term_id=t.id
           )
           AND (
               b.access_level='basic'
               OR (b.access_level='adult' AND viewer.adult_enabled)
               OR (b.access_level='pro_adult' AND EXISTS (
                   SELECT 1 FROM user_level_grants age
                   WHERE age.user_id=viewer.id AND age.level='pro_adult'
                     AND age.is_active
               ))
           )
           AND EXISTS (
               SELECT 1 FROM commerce_layer_versions origin
               JOIN commerce_layer_versions v
                 ON v.layer_id=origin.layer_id
                AND v.version_no>=origin.version_no
                AND (t.expires_at IS NULL OR v.created_at<t.expires_at)
               JOIN commerce_layer_version_books vb
                 ON vb.layer_version_id=v.id AND vb.book_id=b.id
               WHERE origin.id=t.access_origin_version_id
                 AND origin.layer_id=t.layer_id
                 AND v.created_at<COALESCE((
                     SELECT req.requested_at
                     FROM book_ordinary_deletion_requests req
                     WHERE req.book_id=b.id
                       AND req.request_revision=b.lifecycle_revision-1
                 ),b.ordinary_deleted_at)
           )
         ORDER BY t.id,b.id LIMIT 5000",
    )
    .bind(actor)
    .bind(&ids)
    .fetch_all(pool)
    .await
    .map_err(|_| LayerError::Unavailable)?;
    let mut result: HashMap<i64, Vec<ArchivedLayerBook>> = HashMap::new();
    for row in rows {
        let term: i64 = row
            .try_get("term_id")
            .map_err(|_| LayerError::Unavailable)?;
        result.entry(term).or_default().push(ArchivedLayerBook {
            book_id: row
                .try_get("book_id")
                .map_err(|_| LayerError::Unavailable)?,
            title: row.try_get("title").map_err(|_| LayerError::Unavailable)?,
            chapter_id: row
                .try_get("chapter_id")
                .map_err(|_| LayerError::Unavailable)?,
            reader: match row
                .try_get::<i32, _>("reader_kind")
                .map_err(|_| LayerError::Unavailable)?
            {
                1 => ArchivedLayerReader::Paid,
                2 => ArchivedLayerReader::FreeSingle,
                3 => ArchivedLayerReader::FreePack,
                _ => return Err(LayerError::Unavailable),
            },
        });
    }
    Ok(result)
}
