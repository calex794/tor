//! Public catalogue campaign scopes only; no reader, observation or money tables.
use super::{home::EDITORIAL_POOL_LIMIT, limits, PgEditorial};
use crate::domain::{editorial::EditorialError, home_pacing::CampaignTarget};
use sqlx::Row;

pub(super) async fn targets(store: &PgEditorial) -> Result<Vec<CampaignTarget>, EditorialError> {
    let mut tx = store.pool.begin().await?;
    limits(&mut tx, true).await?;
    // Rotate the same global active assignment window as serving, before
    // filtering target eligibility. Per-viewer pool differences fall back
    // to the ordinary weight; the cache never grants discovery rights.
    let rows = sqlx::query(
        "WITH active AS MATERIALIZED (
           SELECT DISTINCT ON(c.book_id) c.id AS campaign_id,c.book_id,c.revision,
                  c.daily_view_target,c.starts_at,c.updated_at
           FROM editorial_campaigns c JOIN rec_materializable_books b ON b.id=c.book_id
           WHERE c.slot='home_promo_strip' AND c.status='active'
             AND c.starts_at<=now() AND c.ends_at>now()
           ORDER BY c.book_id,c.priority DESC,c.id
         ), ranked AS (
           SELECT active.*,row_number() OVER(ORDER BY campaign_id)-1 AS position,
                  count(*) OVER() AS pool_size FROM active
         ), selected_window AS MATERIALIZED (
           SELECT * FROM ranked
           ORDER BY mod(position+pool_size-mod(
             floor(extract(epoch FROM now())/300)::bigint*$1::bigint,pool_size),pool_size),
             campaign_id LIMIT $1
         )
         SELECT campaign_id,book_id,revision,daily_view_target FROM selected_window
         WHERE daily_view_target>0
           AND starts_at<=to_timestamp((floor((extract(epoch FROM now())-900)/3600)*3600-86400)::double precision)
           AND updated_at<=to_timestamp((floor((extract(epoch FROM now())-900)/3600)*3600-86400)::double precision)
         ORDER BY campaign_id",
    )
    .bind(EDITORIAL_POOL_LIMIT)
    .fetch_all(&mut *tx)
    .await?;
    let targets = rows
        .into_iter()
        .map(|row| {
            Ok(CampaignTarget {
                campaign_id: row.try_get("campaign_id")?,
                book_id: row.try_get("book_id")?,
                revision: row.try_get("revision")?,
                daily_views: u64::try_from(row.try_get::<i64, _>("daily_view_target")?)
                    .map_err(|_| EditorialError::Unavailable)?,
            })
        })
        .collect::<Result<Vec<_>, EditorialError>>()?;
    tx.commit().await?;
    Ok(targets)
}
