use super::{commands, limits, PgEditorial};
use crate::{domain::editorial::*, services::editorial::EditorialStore};
use async_trait::async_trait;
use sqlx::Row;
use tor_contracts::exposure::PromotionSlot;

#[async_trait]
impl EditorialStore for PgEditorial {
    async fn apply(
        &self,
        administrator: &Administrator,
        key: &str,
        command: &NormalizedCommand,
    ) -> Result<Receipt, EditorialError> {
        commands::apply(self, administrator, key, command).await
    }
    async fn filtered_campaigns(
        &self,
        filter: CampaignFilter<'_>,
    ) -> Result<CampaignPage, EditorialError> {
        filter.validate()?;
        let mut tx = self.pool.begin().await?;
        limits(&mut tx, true).await?;
        let rows=sqlx::query("SELECT c.id,c.book_id,b.title,c.slot,c.status,
          to_char(c.starts_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS starts_at,
          to_char(c.ends_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS ends_at,
          c.priority,c.daily_view_target,c.revision,EXISTS(SELECT 1 FROM rec_materializable_books p WHERE p.id=c.book_id) AS discoverable
          FROM editorial_campaigns c JOIN books b ON b.id=c.book_id
          WHERE ($1::bigint IS NULL OR c.id<$1)
            AND ($2::text IS NULL OR c.status=$2)
            AND ($3::bigint IS NULL OR c.book_id=$3)
          ORDER BY c.id DESC LIMIT 51")
            .bind(filter.after)
            .bind(filter.status)
            .bind(filter.book_id)
            .fetch_all(&mut *tx).await?;
        let mut items = rows
            .into_iter()
            .map(|row| {
                Ok(Campaign {
                    id: row.try_get("id")?,
                    book_id: row.try_get("book_id")?,
                    title: row.try_get("title")?,
                    slot: row
                        .try_get::<String, _>("slot")?
                        .parse()
                        .map_err(|_| EditorialError::Unavailable)?,
                    status: row.try_get("status")?,
                    starts_at: row.try_get("starts_at")?,
                    ends_at: row.try_get("ends_at")?,
                    priority: row.try_get("priority")?,
                    daily_view_target: row.try_get("daily_view_target")?,
                    revision: row.try_get("revision")?,
                    discoverable: row.try_get("discoverable")?,
                })
            })
            .collect::<Result<Vec<_>, EditorialError>>()?;
        let next_cursor = if items.len() > 50 {
            items.truncate(50);
            items.last().map(|c| c.id)
        } else {
            None
        };
        tx.commit().await?;
        Ok(CampaignPage { items, next_cursor })
    }
    async fn cards(
        &self,
        viewer: Option<&Viewer>,
        slot: PromotionSlot,
        host: Option<i64>,
    ) -> Result<Vec<EditorialCard>, EditorialError> {
        self.live_cards(viewer, slot, host).await
    }
}


impl PgEditorial {
    /// Search only materializable books. The existing command independently
    /// rechecks eligibility under its transactional authority before mutation.
    pub async fn campaign_books(
        &self,
        lookup: CampaignBookLookup<'_>,
    ) -> Result<CampaignBookMatches, EditorialError> {
        lookup.validate()?;
        let mut tx = self.pool.begin().await?;
        limits(&mut tx, true).await?;
        let rows: Vec<(i64, String)> = match lookup {
            CampaignBookLookup::Id(id) => sqlx::query_as(
                "SELECT id,title FROM rec_materializable_books WHERE id=$1 LIMIT 1",
            )
            .bind(id)
            .fetch_all(&mut *tx)
            .await?,
            CampaignBookLookup::Title(term) => sqlx::query_as(
                "SELECT b.id,b.title FROM books b
                 JOIN rec_materializable_books p ON p.id=b.id
                 WHERE b.visibility='public' AND NOT b.admin_hold AND NOT b.is_deleted
                   AND book_registration_public_title_text(b.title,b.original_title,b.alt_titles)
                       LIKE '%' || replace(replace(replace(replace(lower($1),'ё','е'),
                                    '!','!!'),'%','!%'),'_','!_') || '%' ESCAPE '!'
                 ORDER BY (replace(lower(b.title),'ё','е')=replace(lower($1),'ё','е')) DESC,
                          b.id DESC LIMIT 21",
            )
            .bind(term)
            .fetch_all(&mut *tx)
            .await?,
        };
        let has_more = rows.len() > 20;
        let items = rows
            .into_iter()
            .take(20)
            .map(|(id, title)| CampaignBook { id, title })
            .collect();
        tx.commit().await?;
        Ok(CampaignBookMatches { items, has_more })
    }
}
