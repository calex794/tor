//! E-05: private, keyset-paged followed creators. No public follower listing.
use super::{account::private_account_layout, account_navigation, escape_html};
use axum::response::Html;
use std::fmt::Write as _;
use tor_social::services::follow::FollowedCreator;

pub fn creator_follows(
    creators: &[FollowedCreator],
    next: Option<i64>,
    csrf: &str,
) -> Html<String> {
    let mut cards = if creators.is_empty() {
        String::from(
            r#"<section class="book-section-card creator-follow-empty"><h2>Пока нет подписок</h2><p>Вы пока не подписаны на авторов. Откройте книгу и нажмите «Следить за автором».</p><a class="ui-button" href="/catalog">Перейти в каталог</a></section>"#,
        )
    } else {
        String::from(r#"<ul class="creator-follow-list">"#)
    };
    for creator in creators {
        write!(
            cards,
            "<li class=\"book-section-card creator-follow-card\"><h2>{}</h2><p class=\"creator-follow-date\">Подписка с {} (UTC)</p>",
            escape_html(&creator.display_name),
            escape_html(&creator.started_day),
        )
        .expect("String");
        if let Some((book_id, title)) = &creator.source_book {
            write!(
                cards,
                "<p>Источник: <a class=\"text-link\" href=\"/books/{book_id}\">{}</a></p>",
                escape_html(title),
            )
            .expect("String");
        }
        write!(
            cards,
            "<form method=\"post\" action=\"/me/creators/{}/unfollow\">\
              <input type=\"hidden\" name=\"csrf_token\" value=\"{}\">\
              <button class=\"ui-button ui-button--ghost\" type=\"submit\">Отписаться от автора</button>\
             </form></li>",
            creator.creator_user_id,
            escape_html(csrf),
        )
        .expect("String");
    }
    if !creators.is_empty() {
        cards.push_str("</ul>");
    }
    if let Some(cursor) = next {
        write!(
            cards,
            "<p><a class=\"text-link\" href=\"/me/creators?after={cursor}\">Следующая страница</a></p>"
        )
        .expect("String");
    }
    let content = format!(
        r#"<section class="me-page"><div class="container account-layout">{navigation}
           <div class="account-main creator-follow-workspace" role="region" aria-label="Подписки на авторов">
           {cards}
           </div></div></section>"#,
        navigation = account_navigation("/me/creators", csrf),
    );
    private_account_layout(
        "Подписки на авторов",
        "Ваши подписки на аккаунты авторов.",
        &content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_creator_page_uses_account_navigation_and_catalog_link() {
        let page = creator_follows(&[], None, "csrf").0;
        assert!(page.contains(r#"href="/me/creators" aria-current="page""#));
        assert!(page.contains("creator-follow-empty"));
        assert!(page.contains(r#"role="region" aria-label="Подписки на авторов""#));
        assert!(!page.contains("creator-follow-workspace__heading"));
        assert!(!page.contains(">Подписки на авторов</h1>"));
        assert!(!page.contains(r#"class="ui-page-header__title">Подписки на авторов"#));
        assert!(page.contains(r#"href="/catalog">Перейти в каталог"#));
        assert!(!page.contains(r#"class="creator-follow-list""#));
    }

    #[test]
    fn e_05_follower_list_escapes_source_names_and_csrf() {
        let page = creator_follows(
            &[FollowedCreator {
                period_id: 2,
                creator_user_id: 17,
                display_name: "<script>Harmful".to_owned(),
                started_day: "2026-10-31".to_owned(),
                source_book: Some((28, "<img src=x>".to_owned())),
            }],
            Some(2),
            "csrf\"><script>",
        )
        .0;
        assert!(page.contains("&lt;script&gt;Harmful"));
        assert!(page.contains("&lt;img src=x&gt;"));
        assert!(page.contains("href=\"/books/28\""));
        assert!(page.contains("href=\"/me/creators?after=2\""));
        assert!(page.contains("action=\"/me/creators/17/unfollow\""));
        assert!(!page.contains("<script>Harmful"));
        assert!(!page.contains("value=\"csrf\"><script>"));
    }
}
