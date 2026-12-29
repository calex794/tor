//! Exact neutral guest acquisition from bounded ordered Book prefixes.
//! If any prefix cannot establish the reference's candidate set, use the
//! original query in the same live read-only transaction.
use super::{
    home::{EDITORIAL_POOL_LIMIT, WALK_STRIDE},
    PgEditorial,
};
use crate::domain::{editorial::EditorialError, home_allocation::MAX_CANDIDATES};
use sqlx::{postgres::PgRow, Postgres, Row, Transaction};

impl PgEditorial {
    pub(super) async fn guest_home_rows_in(
        tx: &mut Transaction<'_, Postgres>,
        excluded: &[i64],
    ) -> Result<Option<Vec<PgRow>>, EditorialError> {
        let rows = sqlx::query(include_str!("home_guest.sql"))
            .bind(excluded)
            .bind(EDITORIAL_POOL_LIMIT)
            .bind(i64::try_from(MAX_CANDIDATES).map_err(|_| EditorialError::Unavailable)?)
            .bind(WALK_STRIDE)
            .fetch_all(&mut **tx)
            .await?;
        // Empty catalogue or an exhausted candidate prefix is not a cache
        // hit. Let the independent reference distinguish genuine shortage.
        if rows.is_empty() {
            return Ok(None);
        }
        for row in &rows {
            if !row.try_get::<bool, _>("scope_complete")? {
                return Ok(None);
            }
        }
        Ok(Some(rows))
    }
}
