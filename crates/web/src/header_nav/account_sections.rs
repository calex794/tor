//! Request-local author navigation capabilities, not authorization grants.
use std::time::Duration;
use tor_accounts::repositories::PgAccounts;
use tor_books::repositories::postgres::PgAuthoring;
use tor_commerce::repositories::creator_finance::PgCreatorFinance;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AuthorSections {
    pub(crate) has_books: bool,
    pub(crate) has_income_history: bool,
}

// Best-effort indexed EXISTS reads only on authenticated account documents.
// Bound the optional work and keep each projection independent on failure.
pub(super) async fn load(accounts: &PgAccounts, actor: i64) -> AuthorSections {
    let books = PgAuthoring::new(accounts.pool().clone());
    let finance = PgCreatorFinance::new(accounts.pool().clone());
    let budget = Duration::from_millis(250);
    let (book_result, income_result) = tokio::join!(
        tokio::time::timeout(budget, books.has_workspace_books(actor)),
        tokio::time::timeout(budget, finance.has_book_earning_history(actor)),
    );
    AuthorSections {
        has_books: matches!(book_result, Ok(Ok(true))),
        has_income_history: matches!(income_result, Ok(Ok(true))),
    }
}
