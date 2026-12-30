pub mod book_members;
pub(crate) mod chapter_number;
pub mod cover_private_cleanup;
pub mod cover_publication_ops;
pub mod cover_publications;
pub mod cover_review;
pub mod cover_slots;
pub mod cover_source_cleanup;
pub mod free_expected_inventory;
pub mod free_inventory_cycles;
pub mod free_key_quarantine;
pub mod free_observed_reconcile;
pub mod free_pack_activation;
pub mod free_pack_attach;
pub mod free_pack_cutover;
pub mod free_pack_jobs;
pub mod free_pack_planner;
pub mod free_pack_reader;
pub mod free_pack_rollback;
pub mod free_pack_sources;
pub mod free_s3_publish;
pub mod guest_prefix;
pub mod personal_books;
pub mod recommendation_policy;
pub mod translation_team_analytics;
pub mod translation_team_books;
pub mod translation_team_invites;
pub mod translation_team_media;
pub mod translation_team_publication;
pub mod translation_teams;
pub(crate) mod version_shape;
// S030: only PgOwnerTransfer is public; sealed permit remains crate-private.
pub mod owner_transfer;
// B-09d canonical Book tier, locked under caller-owned transfer transaction.
pub mod admin_paid_assets;
pub mod admin_unsealed_text;
pub(crate) mod book_step_up;
pub(crate) mod owner_transfer_tier;
pub mod paid_assets;
pub mod paid_storage;
pub mod postgres;
pub mod revenue_shares;
pub mod shadow;
pub use postgres::PgCatalog;
pub use shadow::PgShadowCatalog;

use crate::domain::{Book, Visibility};
use crate::services::{CatalogError, PublicBookRepository};
use async_trait::async_trait;
use std::sync::Arc;

/// Temporary local adapter: production catalog must use PostgreSQL and real ACLs.
#[derive(Clone, Default)]
pub struct InMemoryCatalog {
    books: Arc<Vec<Book>>,
}

impl InMemoryCatalog {
    /// The demo uses fixed anonymous data; production state is not persisted here.
    pub fn demo() -> Self {
        use crate::domain::BookKey;
        let rows = [
            (1, "Первое знакомство", Visibility::Public),
            (2, "Книжная полка", Visibility::Public),
            (3, "Закрытый черновик", Visibility::Draft),
        ];
        let books = rows
            .into_iter()
            .map(|(id, title, visibility)| {
                Book::new(
                    id,
                    BookKey::new(format!("demo:{id}"), "ru").expect("demo key"),
                    title,
                    visibility,
                )
                .expect("demo book")
            })
            .collect();
        Self::new(books)
    }

    pub fn new(books: Vec<Book>) -> Self {
        Self {
            books: Arc::new(books),
        }
    }
}

#[async_trait]
impl PublicBookRepository for InMemoryCatalog {
    async fn list_public(&self, limit: usize) -> Result<Vec<Book>, CatalogError> {
        Ok(self
            .books
            .iter()
            .filter(|book| book.visibility() == Visibility::Public)
            .take(limit)
            .cloned()
            .collect())
    }

    async fn get_public(&self, id: u64) -> Result<Option<Book>, CatalogError> {
        Ok(self
            .books
            .iter()
            .find(|book| book.id() == id && book.visibility() == Visibility::Public)
            .cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::BookKey;

    #[tokio::test]
    async fn never_returns_drafts() {
        let draft = Book::new(
            1,
            BookKey::new("source:1", "ru").expect("key"),
            "Draft",
            Visibility::Draft,
        )
        .expect("book");
        let published = Book::new(
            2,
            BookKey::new("source:2", "ru").expect("key"),
            "Published",
            Visibility::Public,
        )
        .expect("book");
        let repo = InMemoryCatalog::new(vec![draft, published]);
        let found = repo.list_public(10).await.expect("query");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title(), "Published");
    }
}
