//! D-05 profile cards: only current public BASIC storefront metadata.
use crate::domain::{layer_feedback::LayerRatingSummary, layers::LayerError};
use sqlx::{PgPool, Row};

#[derive(Debug, Clone)]
pub struct ProfilePackageCard {
    pub id: i64,
    pub title: String,
    pub price_minor: i64,
    pub term_kind: String,
    pub basic_book_count: i64,
    pub book_ids: Vec<i64>,
    pub rating: Option<LayerRatingSummary>,
}

/// Same conservative eligibility as the original creator package shelf.
/// No buyer, grant, payment mutation, protected text or fabricated rating.
pub async fn public_creator_package_cards(
    pool: &PgPool,
    creator: i64,
) -> Result<Vec<ProfilePackageCard>, LayerError> {
    if creator <= 0 {
        return Err(LayerError::Invalid);
    }
    let mut tx = pool.begin().await.map_err(|_| LayerError::Unavailable)?;
    sqlx::query("SET LOCAL statement_timeout='750ms'")
        .execute(&mut *tx)
        .await
        .map_err(|_| LayerError::Unavailable)?;
    let rows = sqlx::query(
        "WITH selected AS MATERIALIZED (
             SELECT l.id,l.title,l.current_version_id,o.price_minor,o.term_kind
             FROM commerce_layers l
             JOIN users u ON u.id=l.owner_user_id AND u.account_state='active'
             JOIN commerce_layer_offers o ON o.id=l.current_offer_id AND o.layer_id=l.id
             WHERE l.owner_user_id=$1 AND l.status='active' AND l.current_version_id IS NOT NULL
               AND EXISTS (
                   SELECT 1 FROM commerce_layer_version_books vb JOIN books b ON b.id=vb.book_id
                   WHERE vb.layer_version_id=l.current_version_id
                     AND b.visibility='public' AND b.visibility_status='active'
                     AND b.access_level='basic' AND NOT b.admin_hold AND NOT b.is_deleted
                     AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               )
             ORDER BY l.id DESC LIMIT 12
         )
         SELECT l.id,l.title,l.price_minor,l.term_kind,books.basic_book_count,books.book_ids
         FROM selected l
         CROSS JOIN LATERAL (
             SELECT count(*)::bigint AS basic_book_count,
                    (array_agg(b.id ORDER BY b.id))[1:2] AS book_ids
             FROM commerce_layer_version_books vb JOIN books b ON b.id=vb.book_id
             WHERE vb.layer_version_id=l.current_version_id
               AND b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic' AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
         ) books
         ORDER BY l.id DESC",
    )
    .bind(creator)
    .fetch_all(&mut *tx)
    .await
    .map_err(|_| LayerError::Unavailable)?;
    tx.commit().await.map_err(|_| LayerError::Unavailable)?;
    rows.into_iter()
        .map(|row| {
            let read = || -> Result<ProfilePackageCard, sqlx::Error> {
                Ok(ProfilePackageCard {
                    id: row.try_get("id")?,
                    title: row.try_get("title")?,
                    price_minor: row.try_get("price_minor")?,
                    term_kind: row.try_get("term_kind")?,
                    basic_book_count: row.try_get("basic_book_count")?,
                    book_ids: row.try_get("book_ids")?,
                    rating: None,
                })
            };
            read().map_err(|_| LayerError::Unavailable)
        })
        .collect()
}
