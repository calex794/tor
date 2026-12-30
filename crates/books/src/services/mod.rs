use crate::domain::{Book, Visibility};
use async_trait::async_trait;
use std::{error::Error, fmt};

pub const DEFAULT_PAGE_SIZE: usize = 20;
pub const MAX_PAGE_SIZE: usize = 100;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogError {
    InvalidLimit,
    Unavailable,
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl Error for CatalogError {}

/// The port defines a query for public books only; no caller can widen visibility.
#[async_trait]
pub trait PublicBookRepository: Send + Sync {
    async fn list_public(&self, limit: usize) -> Result<Vec<Book>, CatalogError>;
    async fn get_public(&self, id: u64) -> Result<Option<Book>, CatalogError>;
}

pub struct ListPublicBooks<'a> {
    repository: &'a dyn PublicBookRepository,
}

impl<'a> ListPublicBooks<'a> {
    pub fn new(repository: &'a dyn PublicBookRepository) -> Self {
        Self { repository }
    }

    pub async fn execute(&self, limit: usize) -> Result<Vec<Book>, CatalogError> {
        if !(1..=MAX_PAGE_SIZE).contains(&limit) {
            return Err(CatalogError::InvalidLimit);
        }
        let books = self.repository.list_public(limit).await?;
        // A defective adapter is not permitted to expand the public read model.
        if books
            .iter()
            .any(|book| book.visibility() != Visibility::Public)
        {
            return Err(CatalogError::Unavailable);
        }
        Ok(books.into_iter().take(limit).collect())
    }
}

pub struct GetPublicBook<'a> {
    repository: &'a dyn PublicBookRepository,
}
impl<'a> GetPublicBook<'a> {
    pub fn new(repository: &'a dyn PublicBookRepository) -> Self {
        Self { repository }
    }
    pub async fn execute(&self, id: u64) -> Result<Option<Book>, CatalogError> {
        if id == 0 {
            return Ok(None);
        }
        let book = self.repository.get_public(id).await?;
        if book
            .as_ref()
            .is_some_and(|book| book.visibility() != Visibility::Public)
        {
            return Err(CatalogError::Unavailable);
        }
        Ok(book)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::BookKey;

    struct DefectiveRepository;

    #[async_trait]
    impl PublicBookRepository for DefectiveRepository {
        async fn list_public(&self, _limit: usize) -> Result<Vec<Book>, CatalogError> {
            let key = BookKey::new("source:1", "ru").expect("key");
            Ok(vec![
                Book::new(1, key, "Hidden", Visibility::Draft).expect("book")
            ])
        }
        async fn get_public(&self, _id: u64) -> Result<Option<Book>, CatalogError> {
            let key = BookKey::new("source:1", "ru").expect("key");
            Ok(Some(
                Book::new(1, key, "Hidden", Visibility::Draft).expect("book"),
            ))
        }
    }

    #[tokio::test]
    async fn rejects_private_by_id_even_for_broken_adapter() {
        let use_case = GetPublicBook::new(&DefectiveRepository);
        assert!(matches!(
            use_case.execute(1).await,
            Err(CatalogError::Unavailable)
        ));
        assert!(matches!(use_case.execute(0).await, Ok(None)));
    }

    #[tokio::test]
    async fn rejects_unbounded_read() {
        let use_case = ListPublicBooks::new(&DefectiveRepository);
        assert_eq!(
            use_case.execute(MAX_PAGE_SIZE + 1).await,
            Err(CatalogError::InvalidLimit)
        );
    }

    #[tokio::test]
    async fn fails_closed_when_adapter_returns_private_book() {
        let use_case = ListPublicBooks::new(&DefectiveRepository);
        assert_eq!(use_case.execute(20).await, Err(CatalogError::Unavailable));
    }
}

/// Owner-scoped authoring validation (B-01/B-03).
pub mod author_toc;
pub mod authoring;
pub mod book_delayed_schedule;
pub mod chapter_display_order;
pub mod chapter_price_defaults;
pub mod owned_book_list;
pub mod personal_books;

/// B-09/S030: deny unsafe ownership transfers until verified A/B/D/B-10 guards exist.
pub mod owner_transfer_policy;

/// Strict UUID references in the immutable paid Markdown body.
pub mod paid_asset_markers;

/// Bounded policy arithmetic for paid-to-free opening, without a write path.
pub mod paid_free_opening;
pub mod paid_opening_selection;

/// Per-book manual Shadow SEO eligibility and indexing owner.
pub mod shadow_seo;

/// H-09/S023: bounded NEwBOO-compatible chapter TXT/Markdown file import.
pub mod chapter_file_import;

/// Bounded DOCX extraction, validated by the same S023 chapter parser.
pub mod docx_import;
/// Bounded ZIP of numbered chapter files (TXT, MD or DOCX).
pub mod zip_import;

pub mod book_registration;
pub mod title_suggestions;
pub mod translation_teams;
