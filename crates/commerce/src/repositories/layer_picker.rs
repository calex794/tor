//! D-05: owner-only book picker with the same eligibility as add_book().
//! The picker is not a grant to write: add_book() takes the Book lock and
//! rechecks every condition, including races with team membership changes.
use super::layers::PgLayers;
use crate::domain::layers::{
    LayerBookCandidate, LayerBookCandidatePage, LayerCurrentBookPage, LayerError, LayerTermKind,
    OwnedLayerSummary,
};
use sqlx::{postgres::PgRow, Row};
use tor_contracts::paid_delivery::PositiveId;

fn owner_summary(row: &PgRow) -> Result<OwnedLayerSummary, sqlx::Error> {
    let price: Option<i64> = row.try_get("price_minor")?;
    let term: Option<String> = row.try_get("term_kind")?;
    let published_terms = match (price, term.as_deref()) {
        (Some(price), Some("prepaid_30d")) => Some((price, LayerTermKind::Prepaid30Days)),
        (Some(price), Some("lifetime")) => Some((price, LayerTermKind::Lifetime)),
        (None, None) => None,
        _ => return Err(sqlx::Error::Protocol("invalid owner offer terms".into())),
    };
    Ok(OwnedLayerSummary {
        layer_id: row.try_get("id")?,
        title: row.try_get("title")?,
        description: row.try_get("description")?,
        status: row.try_get("status")?,
        metadata_revision: row.try_get("metadata_revision")?,
        published_terms,
    })
}

impl PgLayers {
    /// Private author navigation, not a public Layer catalogue.
    /// Bounded results and actor ownership are enforced in SQL.
    pub async fn owned_layers(
        &self,
        actor: PositiveId,
        limit: u16,
    ) -> Result<Vec<OwnedLayerSummary>, LayerError> {
        if !(1..=100).contains(&limit) {
            return Err(LayerError::Invalid);
        }
        let rows = sqlx::query(
            "SELECT l.id,l.title,l.description,l.status,l.metadata_revision,o.price_minor,o.term_kind
             FROM commerce_layers l
             LEFT JOIN commerce_layer_offers o ON o.id=l.current_offer_id AND o.layer_id=l.id
                AND l.status IN ('active','hidden')
             WHERE l.owner_user_id=$1
             ORDER BY l.id DESC LIMIT $2",
        )
        .bind(actor.get())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(|_| LayerError::Unavailable)?;
        rows.iter()
            .map(|row| owner_summary(row).map_err(|_| LayerError::Unavailable))
            .collect()
    }

    /// Single owner-only package, independently of the 100-item index limit.
    pub async fn owner_layer(
        &self,
        actor: PositiveId,
        layer: PositiveId,
    ) -> Result<OwnedLayerSummary, LayerError> {
        let row = sqlx::query(
            "SELECT l.id,l.title,l.description,l.status,l.metadata_revision,o.price_minor,o.term_kind
             FROM commerce_layers l
             LEFT JOIN commerce_layer_offers o ON o.id=l.current_offer_id AND o.layer_id=l.id
                AND l.status IN ('active','hidden')
             WHERE l.id=$1 AND l.owner_user_id=$2",
        )
        .bind(layer.get())
        .bind(actor.get())
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| LayerError::Unavailable)?
        .ok_or(LayerError::Inaccessible)?;
        owner_summary(&row).map_err(|_| LayerError::Unavailable)
    }

    /// Owner-private state; hidden packages are viewable, not saleable.
    pub async fn owner_layer_status(
        &self,
        actor: PositiveId,
        layer: PositiveId,
    ) -> Result<String, LayerError> {
        sqlx::query_scalar("SELECT status FROM commerce_layers WHERE id=$1 AND owner_user_id=$2")
            .bind(layer.get())
            .bind(actor.get())
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| LayerError::Unavailable)?
            .ok_or(LayerError::Inaccessible)
    }

    /// Read only the owner's immutable current version. This is advisory:
    /// remove_book_if_current() revalidates the version under the Layer lock.
    pub async fn current_books(
        &self,
        actor: PositiveId,
        layer: PositiveId,
        after: Option<PositiveId>,
        limit: u16,
    ) -> Result<LayerCurrentBookPage, LayerError> {
        if !(1..=50).contains(&limit) {
            return Err(LayerError::Invalid);
        }
        let version: i64 = sqlx::query_scalar(
            "SELECT current_version_id FROM commerce_layers
             WHERE id=$1 AND owner_user_id=$2 AND status IN ('active','hidden')",
        )
        .bind(layer.get())
        .bind(actor.get())
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| LayerError::Unavailable)?
        .ok_or(LayerError::Inaccessible)?;
        let records = sqlx::query(
            "SELECT vb.book_id,b.title FROM commerce_layer_version_books vb
             JOIN books b ON b.id=vb.book_id
             WHERE vb.layer_version_id=$1 AND vb.book_id>$2
             ORDER BY vb.book_id LIMIT $3",
        )
        .bind(version)
        .bind(after.map_or(0, PositiveId::get))
        .bind(i64::from(limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| LayerError::Unavailable)?;
        let has_more = records.len() > usize::from(limit);
        let mut books = Vec::with_capacity(records.len().min(usize::from(limit)));
        for record in records.into_iter().take(usize::from(limit)) {
            books.push(LayerBookCandidate {
                book_id: record
                    .try_get("book_id")
                    .map_err(|_| LayerError::Unavailable)?,
                title: record
                    .try_get("title")
                    .map_err(|_| LayerError::Unavailable)?,
            });
        }
        Ok(LayerCurrentBookPage {
            current_version_id: version,
            next_after: if has_more {
                books.last().map(|book| book.book_id)
            } else {
                None
            },
            books,
        })
    }

    /// Keyset-paginated, bounded books that this actor may add to a Layer now.
    /// A collaborator with even a zero-percent share makes a Book ineligible.
    /// Historical (removed) memberships are not considered active team seats.
    pub async fn addable_books(
        &self,
        actor: PositiveId,
        layer: PositiveId,
        after: Option<PositiveId>,
        limit: u16,
    ) -> Result<LayerBookCandidatePage, LayerError> {
        self.addable_books_matching(actor, layer, after, limit, "")
            .await
    }

    /// Search is server-side and scoped to owned, eligible Books. The
    /// submitted text is a literal substring, never a SQL wildcard.
    pub async fn addable_books_matching(
        &self,
        actor: PositiveId,
        layer: PositiveId,
        after: Option<PositiveId>,
        limit: u16,
        query: &str,
    ) -> Result<LayerBookCandidatePage, LayerError> {
        let query = query.trim();
        if !(1..=50).contains(&limit) || query.chars().count() > 100 {
            return Err(LayerError::Invalid);
        }
        let current: Option<i64> = sqlx::query_scalar(
            "SELECT current_version_id FROM commerce_layers
             WHERE id=$1 AND owner_user_id=$2 AND status='active'",
        )
        .bind(layer.get())
        .bind(actor.get())
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| LayerError::Unavailable)?;
        let current = current.ok_or(LayerError::Inaccessible)?;

        // This must match PgLayers::add_book's server-side check exactly.
        // No Book lock here: a picker GET is advisory and can become stale.
        let results = sqlx::query(
            "SELECT b.id,b.title FROM books b
             WHERE b.owner_user_id=$1
               AND b.id>$2
               AND NOT b.admin_hold
               AND NOT b.is_deleted
               AND EXISTS(
                 SELECT 1 FROM book_members m
                 WHERE m.book_id=b.id AND m.user_id=$1
                   AND m.is_active AND m.role='owner'
               )
               AND NOT EXISTS(
                 SELECT 1 FROM book_members m
                 WHERE m.book_id=b.id AND m.is_active
                   AND (m.user_id<>$1 OR m.role<>'owner')
               )
               AND NOT EXISTS(
                 SELECT 1 FROM commerce_layer_version_books vb
                 WHERE vb.layer_version_id=$3 AND vb.book_id=b.id
               )
               AND ($5='' OR POSITION(lower($5) IN lower(b.title))>0)
             ORDER BY b.id LIMIT $4",
        )
        .bind(actor.get())
        .bind(after.map_or(0, PositiveId::get))
        .bind(current)
        .bind(i64::from(limit) + 1)
        .bind(query)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| LayerError::Unavailable)?;

        let has_more = results.len() > usize::from(limit);
        let mut books = Vec::with_capacity(results.len().min(usize::from(limit)));
        for record in results.into_iter().take(usize::from(limit)) {
            books.push(LayerBookCandidate {
                book_id: record.try_get("id").map_err(|_| LayerError::Unavailable)?,
                title: record
                    .try_get("title")
                    .map_err(|_| LayerError::Unavailable)?,
            });
        }
        Ok(LayerBookCandidatePage {
            next_after: if has_more {
                books.last().map(|book| book.book_id)
            } else {
                None
            },
            books,
        })
    }
}
