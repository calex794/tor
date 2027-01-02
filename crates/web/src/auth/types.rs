//! Shared account router and handler forms.
use super::*;

pub(super) type AuthorPublishers = (
    Option<Arc<dyn author_chapter_http::PaidChapterPublisher>>,
    Option<Arc<dyn author_chapter_http::FreeChapterPublisher>>,
);

/// Resolve actor from the session database, never client-supplied user IDs.
pub(super) async fn session_user(
    state: &AuthState,
    headers: &HeaderMap,
) -> Result<Option<i64>, StatusCode> {
    let Some(token) = state.cookies.session_token(headers) else {
        return Ok(None);
    };
    state
        .accounts
        .active_session_user(&session_token_digest(&token))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

#[derive(Clone)]
pub(super) struct AuthState {
    pub(super) free_content:
        Option<std::sync::Arc<dyn crate::author_chapter_http::FreeChapterPublisher>>,
    pub(super) editorial: crate::editorial_http::display::DisplayRuntime,
    pub(super) referrals: tor_referrals::repositories::PgReferrals,
    pub(super) accounts: PgAccounts,
    pub(super) reset_delivery: Option<super::reset_delivery::ResetDelivery>,
    pub(super) reset_queue: Option<super::reset_queue::ResetQueue>,
    pub(super) notification_proof_delivery:
        Option<super::notification_proof_delivery::ProofDelivery>,
    pub(super) notification_preferences: tor_reading::repositories::PgNotificationPreferences,
    pub(super) checkout: tor_commerce::repositories::checkout::PgCheckout,
    pub(super) paid_checkout_enabled: bool,
    pub(super) layer_checkout_enabled: bool,
    pub(super) layer_pages_enabled: bool,
    pub(super) swap_browser_enabled: bool,
    pub(super) paid_reader_available: bool,
    pub(super) paid_author_available: bool,
    pub(super) authoring: PgAuthoring,
    pub(super) owner_snapshots: super::layer_routes::owner_snapshots::OwnerSnapshots,
    pub(super) owner_bulk_plans: super::layer_routes::owner_bulk_schedule::OwnerBulkPlans,
    pub(super) owner_team_plans: super::layer_routes::owner_bulk_team::OwnerTeamPlans,
    pub(super) owner_opening_plans: super::layer_routes::owner_bulk_opening::OwnerOpeningPlans,
    pub(super) progress: PgReadingProgress,
    pub(super) sync: PgReadingSync,
    pub(super) bookmarks: PgLibrary,
    pub(super) demand: PgContinuationDemand,
    pub(super) book_follows: tor_reading::repositories::PgBookFollows,
    pub(super) creator_follows: tor_social::services::follow::PgCreatorFollows,
    pub(super) follow_updates: PgFollowUpdates,
    pub(super) reader: PgReader,
    pub(super) rankings: tor_recommendations::repositories::PgRanking,
    pub(super) achievements: tor_recommendations::repositories::PgAchievements,
    pub(super) cookies: CookiePolicy,
    pub(super) password_jobs: PasswordJobs,
    pub(super) cover_preview_storage: Option<Arc<dyn CoverObjectStore>>,
    pub(super) cover_upload_enabled: bool,
    /// Off by default until S020/#486 full cross-surface acceptance.
    pub(super) age_editor_enabled: bool,
}

#[derive(Deserialize)]
pub(super) struct LogoutForm {
    pub(super) csrf_token: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct SavePlaceForm {
    pub(super) csrf_token: Option<String>,
    pub(super) version_id: u64,
    pub(super) block_index: i32,
    pub(super) char_offset: i32,
}

#[derive(Default, Deserialize)]
pub(super) struct LibraryQuery {
    pub(super) after: Option<i64>,
    pub(super) purchased_after: Option<i64>,
    pub(super) updates_after: Option<String>,
    pub(super) view: Option<String>,
    pub(super) layout: Option<String>,
    pub(super) limit: Option<u16>,
    pub(super) shelf_q: Option<String>,
    pub(super) shelf_state: Option<String>,
    pub(super) shelf_favorite: Option<String>,
    pub(super) shelf_age: Option<String>,
    pub(super) shelf_sort: Option<String>,
    pub(super) history_before: Option<i64>,
    pub(super) all_before: Option<i64>,
}

#[derive(Deserialize)]
pub(super) struct NewBookForm {
    pub(super) title: String,
    pub(super) target_language: String,
    pub(super) source_url: Option<String>,
    pub(super) extra_source_1: Option<String>,
    pub(super) extra_source_2: Option<String>,
    pub(super) original_title: Option<String>,
    pub(super) original_language: Option<String>,
    pub(super) release_year: Option<String>,
    pub(super) project_status: Option<String>,
    pub(super) project_vk_url: Option<String>,
    pub(super) project_telegram_url: Option<String>,
    pub(super) project_comment: Option<String>,
    pub(super) related_book_ids: Option<String>,
    pub(super) chapter_price_override_minor: Option<String>,
    pub(super) chapter_price_override_pc: Option<String>,
    pub(super) batch_discount_override_percent: Option<String>,
    pub(super) catalog_section: Option<String>,
    pub(super) alt_title_1: Option<String>,
    pub(super) alt_title_2: Option<String>,
    pub(super) alt_title_3: Option<String>,
    pub(super) author_name: Option<String>,
    pub(super) description: Option<String>,
    pub(super) genres: Option<String>,
    pub(super) tags: Option<String>,
    pub(super) fandoms: Option<String>,
    pub(super) team_id: Option<String>,
    pub(super) opening_mode: Option<String>,
    pub(super) opening_enabled: Option<String>,
    pub(super) opening_count: Option<i32>,
    pub(super) opening_days: Option<i32>,
    pub(super) opening_time: Option<String>,
    pub(super) opening_cap: Option<i32>,
    pub(super) schedule_enabled: Option<String>,
    pub(super) schedule_template_revision: Option<String>,
    pub(super) schedule_count: Option<String>,
    pub(super) schedule_days: Option<String>,
    pub(super) schedule_time: Option<String>,
    pub(super) guest_read_mode: Option<String>,
    pub(super) guest_open_through_chapter_no: Option<String>,
    pub(super) guest_preview_percent: Option<String>,
    pub(super) command_key: String,
    pub(super) csrf_token: Option<String>,
}
