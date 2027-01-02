//! Request-local navigation capabilities and unread counts, not authorization grants.
use std::time::Duration;
use tor_accounts::repositories::PgAccounts;
use tor_books::repositories::postgres::PgAuthoring;
use tor_commerce::repositories::creator_finance::PgCreatorFinance;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AccountSections {
    pub(crate) has_books: bool,
    pub(crate) show_teams: bool,
    pub(crate) has_income_history: bool,
    pub(crate) unread_notifications: Option<u16>,
    pub(crate) unread_discussions: Option<u16>,
}

// Best-effort bounded reads only on authenticated account documents.
// Bound the optional work and keep each projection independent on failure.
pub(super) async fn load(
    accounts: &PgAccounts,
    actor: i64,
    can_create_books: bool,
) -> AccountSections {
    let books = PgAuthoring::new(accounts.pool().clone());
    let finance = PgCreatorFinance::new(accounts.pool().clone());
    let budget = Duration::from_millis(250);
    let notifications = tor_social::repositories::notifications::PgNotifications::new(accounts.pool().clone());
    let inbox = tor_discussions::repositories::inbox::PgInbox::new(accounts.pool().clone());
    let teams = tor_books::repositories::translation_teams::PgTranslationTeams::new(accounts.pool().clone());
    let (book_result, income_result, notification_result, discussion_result, team_result) = tokio::join!(
        tokio::time::timeout(budget, books.has_workspace_books(actor)),
        tokio::time::timeout(budget, finance.has_book_earning_history(actor)),
        tokio::time::timeout(budget, notifications.unread_count_capped(actor)),
        tokio::time::timeout(budget, inbox.unread_count_capped(actor)),
        tokio::time::timeout(budget, teams.has_account_team_workspace(actor)),
    );
    AccountSections {
        has_books: matches!(book_result, Ok(Ok(true))),
        show_teams: can_create_books || matches!(team_result, Ok(Ok(true))),
        has_income_history: matches!(income_result, Ok(Ok(true))),
        unread_notifications: notification_result.ok().and_then(Result::ok),
        unread_discussions: discussion_result.ok().and_then(Result::ok),
    }
}
