//! Authenticated account home. Routing and RIL registration stay in auth.rs.
use super::*;

#[derive(Deserialize)]
pub(super) struct OverviewQuery {
    income_days: Option<u16>,
    issues_before: Option<i64>,
}

pub(super) async fn show(
    State(state): State<AuthState>,
    headers: HeaderMap,
    query: Result<axum::extract::Query<OverviewQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let Some(token) = state.cookies.session_token(&headers) else {
        return private_response(Redirect::to("/login"), &[]);
    };
    let digest = session_token_digest(&token);
    let verified = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let Ok(axum::extract::Query(query)) = query else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let income_days = query.income_days.unwrap_or(30);
    if !matches!(income_days, 7 | 14 | 30 | 90)
        || query.issues_before.is_some_and(|id| id <= 0)
    {
        return deny(StatusCode::BAD_REQUEST);
    }
    page(
        state,
        headers,
        verified.actor.user_id.get(),
        verified.administrator,
        income_days,
        query.issues_before,
    )
    .await
}

pub(super) async fn page(
    state: AuthState,
    headers: HeaderMap,
    user_id: i64,
    _administrator: bool,
    income_days: u16,
    issues_before: Option<i64>,
) -> Response {
    let name = match state.accounts.user_display_name(user_id).await {
        Ok(Some(value)) => value,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let discussions =
        tor_discussions::repositories::public_book_comments::PgPublicBookComments::new(
            state.accounts.pool().clone(),
        );
    let replies = match discussions.received_replies(user_id, 10).await {
        Ok(replies) => replies,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let unread = match state.follow_updates.unread_count_capped(user_id).await {
        Ok(count) => count,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let revisions = match tor_social::repositories::notifications::PgNotifications::new(
        state.accounts.pool().clone(),
    )
    .unread_chapter_revisions_capped(user_id)
    .await
    {
        Ok(count) => count,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let achievements = match state.achievements.snapshot(user_id).await {
        Ok(achievements) => achievements,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    // The existing Library resolver is the sole source of Home resume links.
    // Failure is unavailable, never a fallback URL that could bypass access.
    let resumes = match state.progress.continue_reading(user_id).await {
        Ok(items) => items,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    // Paid-only Books have no free cursor. Reuse Library's live D policy
    // (including session, age, deletion and refund gates) for their links.
    let paid_only = if state.paid_reader_available {
        let Some(session) = state.cookies.session_token(&headers) else {
            return deny(StatusCode::UNAUTHORIZED);
        };
        let digest = session_token_digest(&session);
        match state
            .bookmarks
            .purchased_only_books(user_id, &digest, 2, None)
            .await
        {
            Ok(page) => page.items,
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        Vec::new()
    };
    // Optional overview facts are fetched in parallel and independently
    // bounded. A slow aggregate must not hide the rest of the account.
    let Some(session) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&session);
    let finance = tor_commerce::repositories::creator_finance::PgCreatorFinance::new(
        state.accounts.pool().clone(),
    );
    let budget = std::time::Duration::from_millis(250);
    let sections = crate::header_nav::account_sections();
    let stats = tor_reading::repositories::book_stats::PgBookStats::new(state.accounts.pool().clone());
    let issue_repo = tor_discussions::repositories::text_issues::PgTextIssues::new(
        state.accounts.pool().clone(),
    );
    let (wallet, library, unread_chapters, opens, income, queue, issues) = tokio::join!(
        tokio::time::timeout(budget, finance.reader_wallet_balance(user_id, &digest)),
        tokio::time::timeout(budget, state.bookmarks.navigation_counts(user_id, &digest)),
        tokio::time::timeout(budget, state.bookmarks.home_unread_chapters(user_id, &digest)),
        async {
            if sections.has_books {
                tokio::time::timeout(budget, stats.workspace_overview_opens(user_id, &digest))
                    .await.ok().and_then(Result::ok).flatten()
            } else {
                None
            }
        },
        async {
            if sections.has_income_history {
                tokio::time::timeout(budget, finance.overview_income(user_id, &digest, income_days))
                    .await.ok().and_then(Result::ok).flatten()
            } else {
                None
            }
        },
        async {
            if sections.has_books {
                tokio::time::timeout(budget, state.authoring.workspace_overview_queue(user_id, &digest))
                    .await.ok().and_then(Result::ok).flatten()
            } else {
                None
            }
        },
        async {
            if sections.has_books {
                tokio::time::timeout(budget, issue_repo.open_issue_summary(user_id, &digest, issues_before))
                    .await.ok().and_then(Result::ok).flatten()
            } else {
                None
            }
        },
    );
    let metrics = pages::account::OverviewReaderMetrics {
        wallet_minor: wallet.ok().and_then(Result::ok).flatten(),
        library_books: library
            .ok()
            .and_then(Result::ok)
            .flatten()
            .map(|counts| counts.all_books),
        unread_chapters: unread_chapters.ok().and_then(Result::ok).flatten(),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let mut page = pages::my_account_with_achievements_refunds_and_swap(
        &name,
        &csrf,
        &replies,
        unread,
        &achievements,
        state.swap_browser_enabled,
        false,
    );
    let email_status = match tor_contracts::auth::UserId::new(user_id) {
        Ok(actor) => state.accounts.registration_email_state(actor).await,
        Err(_) => return deny(StatusCode::UNAUTHORIZED),
    };
    let email_markup = match email_status {
        Ok(Some(status)) => email_confirmation::account_markup(
            status,
            email_confirmation::resend_available(&state),
            &csrf,
        ),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => "<p>Статус электронной почты временно недоступен.</p>".to_owned(),
    };
    page.0 = page
        .0
        .replace("<!--ACCOUNT_EMAIL_CONFIRMATION-->", &email_markup)
        .replace("<!--ACCOUNT_READER_METRICS-->", &metrics.render())
        .replace(
            "<!--ACCOUNT_AUTHOR_METRICS-->",
            &pages::account::overview_author_metrics(opens, income.as_ref(), income_days),
        )
        .replace(
            "<!--ACCOUNT_WORK_METRICS-->",
            &pages::account::overview_work_metrics(queue.as_ref(), issues.as_ref(), income_days, issues_before),
        );
    let resume_cards = pages::account_resume_cards(&resumes, &paid_only);
    let resume_markup = if resume_cards.is_empty() {
        r#"<a class="me-now-item me-now-item--reading" href="/me/library"><span class="me-now-item__copy">Открыть библиотеку</span><span class="me-now-item__arrow" aria-hidden="true">→</span></a>"#
    } else {
        &resume_cards
    };
    page.0 = page.0.replace("<!--RET_RESUME_CARDS-->", resume_markup);
    let changed = if revisions == 0 {
        String::new()
    } else {
        let count = if revisions >= 100 {
            "99+".to_owned()
        } else {
            revisions.to_string()
        };
        format!(
            "<a class=\"me-now-item me-now-item--reading\" \
             href=\"/me/library?view=updates#updated-chapters\" \
             aria-label=\"Обновились главы: {count}\">\
             <span class=\"me-now-item__copy\">\
             <strong class=\"me-now-item__title\">Обновились главы: {count}</strong>\
             <span class=\"me-now-item__text\">Новые редакции опубликованных глав.</span>\
             </span><span class=\"me-now-item__arrow\" aria-hidden=\"true\">→</span></a>"
        )
    };
    page.0 = page.0.replace("<!--FOLLOWED_REVISION_NOTICE-->", &changed);
    private_response(page, &cookies)
}
