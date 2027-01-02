//! User account pages; preserves the original `pages` public entry points.
use super::{escape_html, layout};
use axum::response::Html;
use std::fmt::Write as _;
use tor_discussions::repositories::public_book_comments::ReceivedReply;
use tor_recommendations::repositories::ReaderAchievements;
mod account_resume;
mod overview_metrics;
pub(crate) use overview_metrics::OverviewReaderMetrics;
mod overview_author;
pub(crate) use overview_author::overview_author_metrics;
mod overview_work;
pub(crate) use overview_work::overview_work_metrics;
pub(crate) mod section_tabs;
mod workspace;
pub use account_resume::account_resume_cards;
pub use workspace::{account_navigation, account_workspace};

fn auth_next_markup(next: Option<&str>) -> (String, String) {
    let Some(next) = next else {
        return (String::new(), String::new());
    };
    let escaped = escape_html(next);
    (
        format!(r#"<input type="hidden" name="next" value="{escaped}">"#),
        format!("?next={escaped}"),
    )
}

#[allow(dead_code)] // Legacy no-return form remains part of the internal page API.
pub fn registration_form(csrf: &str) -> Html<String> {
    registration_form_with_next(csrf, None)
}

pub fn registration_form_with_next(csrf: &str, next: Option<&str>) -> Html<String> {
    registration_form_with_error_and_next(csrf, "", "", None, next)
}

/// Use server-side validation instead of the browser's locale-dependent
/// English popups. Keep the email, but never replay the password or legacy name.
#[allow(dead_code)] // Legacy no-return form remains part of the internal page API.
pub fn registration_form_with_error(
    csrf: &str,
    display_name: &str,
    email: &str,
    error: Option<&str>,
) -> Html<String> {
    registration_form_with_error_and_next(csrf, display_name, email, error, None)
}

pub fn registration_form_with_error_and_next(
    csrf: &str,
    _display_name: &str,
    email: &str,
    error: Option<&str>,
    next: Option<&str>,
) -> Html<String> {
    let banner = error
        .map(|message| {
            format!(
                "<p class=\"auth-form__error\" role=\"alert\">{}</p>",
                escape_html(message)
            )
        })
        .unwrap_or_default();
    let (return_field, login_next) = auth_next_markup(next);
    let content = include_str!("../../templates/register_active.html")
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--EMAIL-->", &escape_html(email))
        .replace("<!--FORM_ERROR-->", &banner)
        .replace("<!--AUTH_RETURN_FIELD-->", &return_field)
        .replace("<!--AUTH_LOGIN_NEXT-->", &login_next)
        .replace(
            "<!--AUTH_PANDA-->",
            include_str!("../../templates/auth_panda.html"),
        );
    layout("Регистрация", "Создать личный кабинет читателя.", &content)
}

#[allow(dead_code)] // Legacy no-return form remains part of the internal page API.
pub fn login_form(csrf: &str) -> Html<String> {
    login_form_with_next(csrf, None)
}

pub fn login_form_with_next(csrf: &str, next: Option<&str>) -> Html<String> {
    let (return_field, register_next) = auth_next_markup(next);
    let content = include_str!("../../templates/login_active.html")
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--AUTH_RETURN_FIELD-->", &return_field)
        .replace("<!--AUTH_REGISTER_NEXT-->", &register_next)
        .replace(
            "<!--AUTH_PANDA-->",
            include_str!("../../templates/auth_panda.html"),
        );
    layout("Вход", "Войти в личный кабинет.", &content)
}

/// Private settings page: no password is returned in HTML or client-side scripts.
pub fn password_change_form(csrf: &str, message: Option<&str>) -> Html<String> {
    let banner = message
        .map(|text| {
            format!(
                "<p class=\"auth-form__error\" role=\"alert\">{}</p>",
                escape_html(text)
            )
        })
        .unwrap_or_default();
    let body = include_str!("../../templates/password_change.html")
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--FORM_ERROR-->", &banner);
    private_account_layout(
        "Смена пароля",
        "Настройки безопасности учётной записи.",
        &account_workspace(
            "/me/settings/password",
            csrf,
            "account-settings-page",
            &body,
        ),
    )
}

/// Branded, standalone error page: only fixed site links, no account data or
/// database diagnostics. The caller keeps the original HTTP error status.
pub fn account_error_page(title: &str, message: &str, retry_registration: bool) -> Html<String> {
    let (primary_href, primary_label, secondary_href, secondary_label) = if retry_registration {
        ("/register", "Повторить регистрацию", "/login", "Войти")
    } else {
        ("/login", "Попробовать снова", "/register", "Регистрация")
    };
    let body = include_str!("../../templates/account_error.html")
        .replace("<!--ERROR_HEADING-->", &escape_html(title))
        .replace("<!--ERROR_MESSAGE-->", &escape_html(message))
        .replace("<!--PRIMARY_HREF-->", primary_href)
        .replace("<!--PRIMARY_LABEL-->", primary_label)
        .replace("<!--SECONDARY_HREF-->", secondary_href)
        .replace("<!--SECONDARY_LABEL-->", secondary_label);
    layout(
        "Ошибка учётной записи",
        "Сообщение об ошибке входа или регистрации.",
        &body,
    )
}

#[allow(dead_code)] // Legacy renderer retained for existing callers and snapshot tests.
pub fn my_account(name: &str, csrf: &str, replies: &[ReceivedReply]) -> Html<String> {
    my_account_with_follow_updates(name, csrf, replies, 0)
}

/// Show a bounded private alert only for new, unacknowledged releases.
pub fn my_account_with_follow_updates(
    name: &str,
    csrf: &str,
    replies: &[ReceivedReply],
    unread: u16,
) -> Html<String> {
    render_my_account(name, csrf, replies, unread, None)
}

#[allow(dead_code)] // Kept for legacy callers and inline tests.
pub fn my_account_with_achievements(
    name: &str,
    csrf: &str,
    replies: &[ReceivedReply],
    unread: u16,
    achievements: &ReaderAchievements,
) -> Html<String> {
    render_my_account(name, csrf, replies, unread, Some(achievements))
}

#[allow(dead_code)] // Retained for the established swap-only renderer and its snapshot tests.
pub fn my_account_with_achievements_and_swap(
    name: &str,
    csrf: &str,
    replies: &[ReceivedReply],
    unread: u16,
    achievements: &ReaderAchievements,
    swap_enabled: bool,
) -> Html<String> {
    my_account_with_achievements_refunds_and_swap(
        name,
        csrf,
        replies,
        unread,
        achievements,
        swap_enabled,
        false,
    )
}

pub fn my_account_with_achievements_refunds_and_swap(
    name: &str,
    csrf: &str,
    replies: &[ReceivedReply],
    unread: u16,
    achievements: &ReaderAchievements,
    swap_enabled: bool,
    refund_enabled: bool,
) -> Html<String> {
    let html = render_my_account(name, csrf, replies, unread, Some(achievements));
    let swap_link = if swap_enabled {
        "<a class=\"dashboard-nav__item\" href=\"/me/refunds/swap\">Обмен глав</a>"
    } else {
        ""
    };
    let refund_link = if refund_enabled {
        "<a class=\"dashboard-nav__item\" href=\"/me/refunds\">Заявки на возврат</a>"
    } else {
        ""
    };
    Html(
        html.0
            .replace("<!--SWAP_NAV_LINK-->", &workspace::optional_navigation_link(swap_link))
            .replace("<!--REFUND_NAV_LINK-->", &workspace::optional_navigation_link(refund_link)),
    )
}

fn render_my_account(
    name: &str,
    csrf: &str,
    replies: &[ReceivedReply],
    unread: u16,
    achievements: Option<&ReaderAchievements>,
) -> Html<String> {
    let count = if unread >= 100 {
        "99+".to_owned()
    } else {
        unread.to_string()
    };
    let alert = if unread == 0 {
        String::new()
    } else {
        format!(
            "<a class=\"me-now-item me-now-item--reading\" href=\"/me/library#new-chapters\" \
             aria-label=\"Новые главы подписок: {count}\"><span class=\"me-now-item__copy\">\
             <strong class=\"me-now-item__title\">Новые главы подписок: {count}</strong>\
             <span class=\"me-now-item__text\">Бесплатные и платные продолжения ваших книг.</span>\
             </span><span class=\"me-now-item__arrow\" aria-hidden=\"true\">→</span></a>"
        )
    };
    let content = include_str!("../../templates/me.html")
        .replace(
            "<!--ACCOUNT_NAVIGATION-->",
            &account_navigation("/me", csrf),
        )
        .replace("<!--DISPLAY_NAME-->", &escape_html(name))
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--FOLLOWED_RELEASE_NOTICE-->", &alert)
        .replace("<!--RECEIVED_REPLIES-->", &received_replies(replies, csrf))
        .replace(
            "<!--READER_ACHIEVEMENTS-->",
            &reader_achievements(achievements),
        );
    private_account_layout("Мой кабинет", "Учётная запись и личный кабинет.", &content)
}

/// Switch public navigation to the authenticated account shell.
pub fn private_account_layout(title: &str, description: &str, content: &str) -> Html<String> {
    let html = layout(title, description, content);
    Html(
        html.0
            .replace(
                r#"<a class="button button--small site-header__login" href="/login">Войти</a>"#,
                r#"<a class="button button--small site-header__profile" href="/me" aria-label="Кабинет"><span class="site-header__avatar" aria-hidden="true">К</span><span class="site-header__profile-name">Мой кабинет</span></a>"#,
            )
            .replace(
                "<a class=\"site-mobile-nav__link\" href=\"/login\">Войти</a>",
                "<a class=\"site-mobile-nav__link\" href=\"/me\">Кабинет</a>",
            ),
    )
}

fn reader_achievements(snapshot: Option<&ReaderAchievements>) -> String {
    let Some(snapshot) = snapshot else {
        return String::new();
    };
    let earned = snapshot
        .badges
        .iter()
        .filter(|badge| badge.unlocked_on.is_some())
        .count();
    let mut cards = format!(
        "<details class=\"me-home-achievements\"><summary><span id=\"me-achievements-title\">Достижения</span>\
         <span class=\"me-home-achievements__stats\">{earned}/{} · Прочитано глав: {}</span></summary>\
         <div class=\"me-block-grid achievement-grid\">",
        snapshot.badges.len(),
        snapshot.completed_chapters,
    );
    for badge in &snapshot.badges {
        let definition = badge.definition;
        let done = badge.unlocked_on.is_some();
        let status = if done {
            "Получено"
        } else {
            "Пока не получено"
        };
        let progress = snapshot.completed_chapters.min(definition.threshold);
        let unlocked = if done { " is-unlocked" } else { "" };
        write!(
            cards,
            "<article class=\"achievement-card{unlocked}\">\
             <div class=\"achievement-card__top\">\
             <span class=\"achievement-card__icon\" aria-hidden=\"true\">★</span>\
             <span class=\"achievement-card__status\">{status}</span></div>\
             <h3 class=\"achievement-card__title\">{}</h3>\
             <p class=\"achievement-card__description\">{}</p>\
             <div class=\"achievement-card__progress\">\
             <span class=\"achievement-card__progress-text\">{status}: {progress}/{} глав</span>\
             <progress value=\"{progress}\" max=\"{}\" aria-label=\"Прогресс достижения «{}»\"></progress>\
             </div>",
            escape_html(definition.title),
            escape_html(definition.description),
            definition.threshold,
            definition.threshold.max(1),
            escape_html(definition.title),
        )
        .expect("String");
        if let Some(unlocked_on) = &badge.unlocked_on {
            write!(
                cards,
                "<p class=\"achievement-card__date\">Дата получения: {}</p>",
                escape_html(unlocked_on),
            )
            .expect("String");
        }
        cards.push_str("</article>");
    }
    cards.push_str("</div></details>");
    cards
}

fn received_replies(replies: &[ReceivedReply], csrf: &str) -> String {
    if replies.is_empty() {
        return String::new();
    }
    let mut html = String::from(
        "<section class=\"me-home-panel me-home-replies\" aria-labelledby=\"me-replies-title\">\
         <header class=\"me-home-panel__heading\"><h2 id=\"me-replies-title\">Последние ответы вам</h2>\
         <a href=\"/me/inbox\">Все обсуждения</a></header><div class=\"me-now-list\">",
    );
    for reply in replies.iter().take(10) {
        // The existing descending cursor includes this exact reply on arrival.
        let cursor = reply
            .comment_id
            .checked_add(1)
            .map(|after| format!("?after={after}"))
            .unwrap_or_default();
        write!(
            html,
            "<a class=\"me-now-item me-now-item--reading\" href=\"/books/{}/comments{cursor}#comment-{}\">",
            reply.book_id, reply.comment_id,
        )
        .expect("String");
        write!(
            html,
            "<span class=\"me-now-item__copy\"><strong class=\"me-now-item__title\">Ответ в книге «{}»</strong><span class=\"me-now-item__text\">Открыть ответ на ваш комментарий</span></span><span class=\"me-now-item__arrow\" aria-hidden=\"true\">→</span></a>",
            escape_html(&reply.book_title),
        )
        .expect("String");
        let (status, next_state, action) = if reply.is_read {
            ("Прочитано", "unread", "Отметить непрочитанным")
        } else {
            ("Не прочитано", "read", "Отметить прочитанным")
        };
        write!(
            html,
            "<p class=\"ui-section-header__text\">{status}</p><form method=\"post\" action=\"/me/replies/{}/read-state\"><input type=\"hidden\" name=\"csrf_token\" value=\"{}\"><input type=\"hidden\" name=\"state\" value=\"{next_state}\"><button class=\"ui-button ui-button--ghost ui-button--small\" type=\"submit\">{action}</button></form>",
            reply.comment_id, escape_html(csrf),
        )
        .expect("String");
    }
    html.push_str("</div></section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn e_03_received_reply_links_escape_titles_and_contain_no_message_copy() {
        let replies = vec![ReceivedReply {
            comment_id: 26,
            book_id: 4,
            book_title: "<img src=x onerror=alert(1)>".to_owned(),
            is_read: false,
        }];
        let html = my_account("Reader", "csrf", &replies).0;
        assert!(html.contains("/books/4/comments?after=27#comment-26"));
        assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
        assert!(!html.contains("<img src=x"));
        assert!(!html.contains("<!--RECEIVED_REPLIES-->"));
        assert!(html.contains("id=\"me-replies-title\""));
        let empty = my_account("Reader", "csrf", &[]).0;
        assert!(!empty.contains("id=\"me-replies-title\""));
        assert!(!empty.contains("Ответов пока нет"));
    }

    #[test]
    fn c_16_dashboard_links_to_unread_free_and_paid_release_updates() {
        let html = my_account_with_follow_updates("Reader", "csrf", &[], 2).0;
        assert!(html.contains("href=\"/me/library#new-chapters\""));
        assert!(html.contains("Новые главы подписок: 2"));
        assert!(html.contains("Бесплатные и платные"));
        let big = my_account_with_follow_updates("Reader", "csrf", &[], 100).0;
        assert!(big.contains("Новые главы подписок: 99+"));
        assert!(!my_account_with_follow_updates("Reader", "csrf", &[], 0)
            .0
            .contains("href=\"/me/library#new-chapters\""));
    }

    #[test]
    fn restored_ne_wboo_auth_panda_has_no_client_side_auth_logic() {
        for html in [
            registration_form("csrf-value").0,
            login_form("csrf-value").0,
        ] {
            assert!(html.contains("auth-card auth-card--newboo"));
            assert!(html.contains("auth-panda__svg"));
            assert!(html.contains("viewBox=\"0 0 260 190\""));
            assert!(html.contains("auth-panda__cover-arms"));
            assert!(html.contains("name=\"website\""));
            assert!(html.contains("auth-form__website-trap"));
            assert!(!html.contains("<!--AUTH_PANDA-->"));
            let trusted = r#"<script src="/assets/appearance.js"></script>"#;
            assert_eq!(html.matches(trusted).count(), 1);
            assert!(!html.replacen(trusted, "", 1).contains("<script"));
        }
    }

    #[test]
    fn russian_validation_remains_server_side_and_never_returns_password() {
        let html = registration_form_with_error(
            "csrf-value",
            "Читатель <b>",
            "reader@example.test",
            Some("Пароль должен содержать от 8 до 128 символов"),
        )
        .0;
        assert!(html.contains("novalidate"));
        assert!(html.contains("name=\"csrf_token\" value=\"csrf-value\""));
        assert!(html.contains("Пароль должен содержать от 8 до 128 символов"));
        assert!(!html.contains("Читатель &lt;b&gt;"));
        assert!(!html.contains("Читатель <b>"));
        assert!(!html.contains("name=\"display_name\""));
        assert!(html.contains("value=\"reader@example.test\""));
        assert!(html.contains("autocomplete=\"new-password\""));
        assert!(!html.contains("value=\"1234\""));
    }

    #[test]
    fn f_12_dashboard_shows_only_verified_private_reader_badges() {
        use tor_recommendations::repositories::ReaderBadge;
        use tor_recommendations::services::achievements::READER_ACHIEVEMENTS_V1;
        let achievements = ReaderAchievements {
            completed_chapters: 1,
            badges: vec![
                ReaderBadge {
                    definition: READER_ACHIEVEMENTS_V1[0],
                    unlocked_on: Some("2026-10-31".to_owned()),
                },
                ReaderBadge {
                    definition: READER_ACHIEVEMENTS_V1[1],
                    unlocked_on: None,
                },
            ],
        };
        let page = my_account_with_achievements("Reader", "csrf", &[], 0, &achievements).0;
        assert!(page.contains("Достижения"));
        assert!(page.contains("<details class=\"me-home-achievements\"><summary>"));
        assert!(page.contains("1/2 · Прочитано глав: 1"));
        assert!(!page.contains("<details class=\"me-home-achievements\" open"));
        assert!(page.contains("class=\"me-block-grid achievement-grid\""));
        assert!(page.contains("class=\"achievement-card is-unlocked\""));
        assert!(page.contains("<progress value=\"1\" max=\"10\""));
        assert!(page.contains("Первая глава"));
        assert!(page.contains("Получено: 1/1 глав"));
        assert!(page.contains("Пока не получено: 1/10 глав"));
        assert!(page.contains("Дата получения: 2026-10-31"));
        assert!(!page.contains("<!--READER_ACHIEVEMENTS-->"));
        assert!(!page.contains("source_event_id"));
        assert!(!my_account("Reader", "csrf", &[])
            .0
            .contains("Получено: 1/1 глав"));
    }

    #[test]
    fn profile_v5_overview_has_one_navigation_and_no_duplicate_tiles() {
        let html = my_account("<Читатель>", "csrf-token", &[]).0;
        assert!(html.contains("class=\"me-page\""));
        assert!(html.contains("class=\"me-home\""));
        assert!(html.contains("class=\"account-main\""));
        assert!(html.contains("class=\"account-sidebar\""));
        assert!(html.contains("href=\"/me\" aria-current=\"page\""));
        // This pure renderer has no verified-session header; the live header
        // provides logout independently of the account sidebar.
        assert!(!html.contains("action=\"/logout\""));
        assert!(!html.contains("class=\"account-sidebar__logout\""));
        assert!(html.contains("id=\"me-resume-title\""));
        assert!(html.contains("id=\"me-updates-title\""));
        assert!(!html.contains("class=\"account-sidebar__header\""));
        assert_eq!(html.matches("class=\"dashboard-nav__group-label\"").count(), 2);
        assert!(!html.contains("<details class=\"account-nav-group\""));
        assert!(!html.contains("class=\"dashboard-tile "));
        assert!(!html.contains("id=\"me-reading-title\""));
        assert!(!html.contains("id=\"me-work-title\""));
        assert!(!html.contains("Вы вошли как"));
        assert!(!html.contains("Учётная запись активна"));
        assert!(!html.contains("Чтение, библиотека и работа с книгами"));
        assert!(!html.contains("id=\"me-now-title\""));
        for route in [
            "/me/library",
            "/collections",
            "/me/settings",
            "/me/books",
            "/catalog",
        ] {
            assert!(html.contains(&format!("href=\"{route}\"")));
        }
        assert!(html.contains("&lt;Читатель&gt;"));
        assert!(!html.contains("<Читатель>"));
        assert!(!html.contains("Приватность"));
        assert!(!html.contains("персонального анализа"));
        assert!(!html.contains("href=\"/me/purchases\""));
        assert!(!html.contains("href=\"/me/finance\""));
        assert!(!html.contains("href=\"/me/stats/continuations\""));
        assert!(!html.contains("href=\"/me/teams\""));
    }
    #[test]
    fn authenticated_pages_show_profile_instead_of_login_links() {
        let html =
            private_account_layout("Уведомления", "Ваши уведомления", "<p>Уведомления</p>").0;
        assert!(html.contains("site-header__profile\" href=\"/me\" aria-label=\"Кабинет\""));
        assert!(html.contains("site-header__profile-name\">Мой кабинет</span>"));
        assert!(!html.contains("href=\"/login\">Войти</a>"));
        assert!(!html.contains("href=\"/register\">Регистрация</a>"));
    }

    #[test]
    fn d_06_swap_link_requires_explicit_browser_opt_in() {
        let achievements = ReaderAchievements {
            completed_chapters: 0,
            badges: Vec::new(),
        };
        let hidden =
            my_account_with_achievements_and_swap("Reader", "csrf", &[], 0, &achievements, false).0;
        assert!(!hidden.contains("href=\"/me/refunds/swap\""));
        let enabled =
            my_account_with_achievements_and_swap("Reader", "csrf", &[], 0, &achievements, true).0;
        assert!(enabled.contains("href=\"/me/refunds/swap\""));
        assert!(enabled
            .split("<div class=\"account-nav-groups\">")
            .next()
            .unwrap_or_default()
            .contains("href=\"/me/refunds/swap\""));

        let refund_only = my_account_with_achievements_refunds_and_swap(
            "Reader",
            "csrf",
            &[],
            0,
            &achievements,
            false,
            true,
        )
        .0;
        assert!(refund_only.contains("href=\"/me/refunds\""));
        assert!(refund_only
            .split("<div class=\"account-nav-groups\">")
            .next()
            .unwrap_or_default()
            .contains("href=\"/me/refunds\""));
        assert!(!refund_only.contains("href=\"/me/refunds/swap\""));
        assert!(!hidden.contains("href=\"/me/refunds\""));
    }
}
