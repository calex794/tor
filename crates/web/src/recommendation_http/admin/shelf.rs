//! Read-only staff preview for the 50/40/10 free-chapter shelf.
//! No viewable proofs or audience collection can be minted by a preview.
use super::{actor, pages, Runtime};
use crate::{auth_cookies::deny, pages as html};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::Deserialize;
use std::fmt::Write;
use std::time::Duration;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreviewQuery {
    book: Option<i64>,
    chapter: Option<i64>,
}

pub(crate) async fn page(
    State(state): State<Runtime>,
    headers: HeaderMap,
    Query(query): Query<PreviewQuery>,
) -> Response {
    if let Err(code) = actor(&state, &headers).await {
        return pages::secure_page(deny(code), &[]);
    }
    let policy =
        match tokio::time::timeout(Duration::from_millis(650), state.store.shelf_share_policy())
            .await
        {
            Ok(Ok(policy)) => policy.policy,
            _ => return pages::secure_page(deny(StatusCode::SERVICE_UNAVAILABLE), &[]),
        };
    let [author, team, others] = policy.with_team();
    let [no_team_author, no_team_other] = policy.without_team();
    let mut out = format!(
        r#"<section class="section"><div class="container rec-admin"><header class="ui-page-header"><div><p><a href="/odmen/recommendations">Управление долями и рекомендациями</a></p><h1 class="ui-page-header__title">Полка после бесплатной главы</h1><p>Проверка без персональных данных и записи показов.</p></div></header><section class="book-section-card"><h2>Исходная глава</h2><p data-testid="shelf-preview-shares">Текущие доли: другие книги владельца {}%, книги других участников подтверждённой команды {}%, другие авторы {}%. При отсутствии команды: {}% / {}%.</p><p>Пропорции распределяются между выдачами, а не в одной полке из пяти карточек. Используется анонимный базовый доступ.</p><form method="get" action="/odmen/recommendations/shelf-preview" class="admin-form"><label>Исходная книга (ID)<input class="ui-input" type="number" name="book" min="1" value="{}" required></label><label>ID бесплатной главы для ротации<input class="ui-input" type="number" name="chapter" min="1" value="{}" required></label><p>Укажите числовые идентификаторы книги и её бесплатной главы. Поиск по названию здесь пока не подключён.</p><button type="submit" class="ui-button ui-button--primary">Показать полку</button></form></section>"#,
        author,
        team,
        others,
        no_team_author,
        no_team_other,
        query.book.map_or_else(String::new, |id| id.to_string()),
        query.chapter.map_or_else(String::new, |id| id.to_string()),
    );

    if !state.enabled {
        out.push_str(r#"<p role="status">Публичный рекомендательный блок выключен. Предпросмотр доступен отдельно.</p>"#);
    }
    match (query.book, query.chapter) {
        (None, None) => {}
        (Some(book), Some(chapter)) if book > 0 && chapter > 0 => {
            let result = tokio::time::timeout(
                Duration::from_millis(950),
                state.store.reader_end_shelf(None, book, chapter),
            )
            .await;
            match result {
                Ok(Ok(feed)) => {
                    let counts = ["author", "teammate", "site"].map(|source| {
                        feed.items.iter().filter(|card| card.source == source).count()
                    });
                    let _ = write!(
                        out,
                        "<p data-testid=\"shelf-preview-counts\">Автор: {}, команда: {}, другие авторы: {}. Всего: {}.</p>",
                        counts[0],
                        counts[1],
                        counts[2],
                        feed.items.len()
                    );
                    if feed.items.is_empty() {
                        out.push_str("<p>Подходящих публичных книг не найдено.</p>");
                    } else {
                        out.push_str(&pages::shelf_panel_observed(&feed, None));
                    }
                }
                Ok(Err(_)) | Err(_) => out.push_str(
                    r#"<p role="alert">Предпросмотр сейчас недоступен. Проверьте исходную книгу и состояние PostgreSQL.</p>"#,
                ),
            }
        }
        _ => return pages::secure_page(deny(StatusCode::BAD_REQUEST), &[]),
    }
    out.push_str(
        r#"<p><a href="/odmen/recommendations">Управление долями и рекомендациями</a></p></div></section>"#,
    );
    if let Err(code) = actor(&state, &headers).await {
        return pages::secure_page(deny(code), &[]);
    }
    pages::secure_page(
        html::layout(
            "Полка после главы",
            "Проверка источников рекомендаций",
            &html::admin_shell::render("/odmen/recommendations", &out),
        ),
        &[],
    )
}
