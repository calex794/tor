//! H/UI-19: owner-only controls for package-restricted NEW paid chapters.
//! Separate page avoids nested forms within the script-free composition grid.
use super::{deny, layer_books, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{DefaultBodyLimit, Form, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use std::fmt::Write;
use tor_commerce::repositories::{
    layer_package_sales::{PackagePaidMode, PackageSalePage},
    layers::PgLayers,
};
use tor_contracts::paid_delivery::PositiveId;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaleForm {
    book_id: i64,
    expected_version_id: i64,
    expected_revision: i64,
    mode: String,
    days: Option<String>,
    confirm: String,
    csrf_token: String,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SaleQuery {
    updated: Option<String>,
}

pub(super) fn routes() -> Router<AuthState> {
    Router::new().route(
        "/me/layers/{layer_id}/sales",
        get(page).post(save).layer(DefaultBodyLimit::max(4096)),
    )
}

fn show_page(
    layer: i64,
    data: &PackageSalePage,
    csrf: &str,
    updated: bool,
) -> axum::response::Html<String> {
    let mut list = String::new();
    for book in &data.books {
        let title = pages::escape_html(&book.title);
        let status = if book.restricted_elsewhere {
            "Платные главы зарезервированы для другого пакета.".to_owned()
        } else if book.restricted_here {
            match (book.days, &book.until_utc) {
                (Some(days), _) => format!(
                    "Первые {days} суток от регистрации каждой главы — только через пакет. Для старых глав прямая продажа может быть открыта."
                ),
                (None, Some(until)) => format!(
                    "Ранее установленный срок раннего доступа до {until} UTC."
                ),
                (None, None) => {
                    "Постоянно: новые платные главы продаются только через этот пакет.".to_owned()
                }
            }
        } else {
            "Прямая продажа платных глав доступна.".to_owned()
        };
        let form = if data.editable && !book.restricted_elsewhere {
            format!(
                r#"<form class="ui-form-field" method="post" action="/me/layers/{layer}/sales">
                    <input type="hidden" name="csrf_token" value="{csrf}">
                    <input type="hidden" name="book_id" value="{id}">
                    <input type="hidden" name="expected_version_id" value="{version}">
                    <input type="hidden" name="expected_revision" value="{revision}">
                    <label for="sales-mode-{id}">Условия новых покупок</label>
                    <select class="ui-select" id="sales-mode-{id}" name="mode" required>
                        <option value="" selected disabled>Выберите новый режим</option>
                        <option value="direct">Обычная продажа</option>
                        <option value="early_days">Только пакет — N дней после регистрации каждой главы</option>
                        <option value="package_only">Только пакет — постоянно</option>
                    </select>
                    <label for="sales-days-{id}">Дней от регистрации главы (1–365; только для режима N дней)</label>
                    <input class="ui-input" type="number" id="sales-days-{id}" name="days" min="1" max="365" step="1" value="{days}" required>
                    <label class="ui-check-row"><input type="checkbox" name="confirm" value="yes" required>
                        <span>Подтверждаю изменение новых продаж. Оплаченные права читателей сохраняются.</span>
                    </label>
                    <button class="ui-button ui-button--primary" type="submit">
                        Сохранить режим для книги
                    </button>
                </form>"#,
                csrf = pages::escape_html(csrf),
                id = book.id,
                version = data.version_id,
                revision = book.revision,
                days = book.days.unwrap_or(7),
            )
        } else {
            "<p>Изменения недоступны, пока пакет не опубликован или книга закреплена за другим пакетом.</p>".to_owned()
        };
        write!(
            list,
            r#"<article class="me-now-card package-sale__book">
               <h3>{title}</h3><p>{status}</p>{form}
               </article>"#,
        )
        .expect("format package paid sales");
    }
    if list.is_empty() {
        list.push_str(r#"<div class="ui-empty-state"><p class="ui-empty-state__title">В пакете пока нет книг.</p><p class="ui-empty-state__text">Сначала добавьте книги в редакторе состава.</p></div>"#);
    }
    let notice = if updated {
        r#"<p class="ui-alert ui-alert--success" role="status">Режим новых продаж сохранён.</p>"#
    } else {
        ""
    };
    let disabled = if data.editable {
        ""
    } else {
        "<p>Пакет скрыт или не имеет опубликованной цены. Изменять режимы нельзя.</p>"
    };
    let content = format!(
        r#"<header class="ui-page-header ui-page-header--stackable">
            <div class="ui-page-header__content"><h1 class="ui-page-header__title">Ранний и эксклюзивный доступ</h1></div>
            <a class="ui-button ui-button--ghost" href="/me/layers/{layer}/books">К составу пакета</a>
            </header><div class="book-section-card">
            <p>Режим касается <strong>только новых покупок платных глав</strong>.
               Бесплатные главы, все ранее оплаченные редакции и действующие права
               по пакетам остаются доступными по прежним правилам.</p>
            <p>Срок N дней отсчитывается от <strong>регистрации каждой главы</strong>, а не от
               её публикации или изменения текста. Если глава опубликована после истечения
               N дней, её можно сразу купить отдельно. В одной книге могут одновременно
               быть открытые главы и главы, доступные только через пакет.</p>
            <p>Пока выбран режим «только пакет», книгу нельзя включать в другой пакет.
               Если пакет скрыть либо исключить из него книгу, ограничение снимается
               для новых прямых покупок.</p>
            </div>{notice}{disabled}{list}"#,
    );
    pages::private_account_layout(
        "Управление продажами книг пакета",
        "Настройка раннего и эксклюзивного доступа к платным главам",
        &pages::account_workspace(
            "/me/layers/sales",
            csrf,
            "author-workspace author-editor",
            &content,
        ),
    )
}

async fn page(
    State(state): State<AuthState>,
    Path(raw_layer): Path<i64>,
    Query(query): Query<SaleQuery>,
    headers: HeaderMap,
) -> Response {
    if !layer_books::enabled() {
        return deny(StatusCode::NOT_FOUND);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(error) => return deny(error),
    };
    let (Ok(actor), Ok(layer)) = (PositiveId::new(actor), PositiveId::new(raw_layer)) else {
        return deny(StatusCode::NOT_FOUND);
    };
    let data = match PgLayers::new(state.accounts.pool().clone())
        .package_sale_page(actor, layer)
        .await
    {
        Ok(page) => page,
        Err(error) => return deny(layer_books::status(error)),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    private_response(
        show_page(
            raw_layer,
            &data,
            &csrf,
            query.updated.as_deref() == Some("1"),
        ),
        &cookies,
    )
}

async fn save(
    State(state): State<AuthState>,
    Path(raw_layer): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<SaleForm>,
) -> Response {
    if !layer_books::enabled() {
        return deny(StatusCode::NOT_FOUND);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(error) => return deny(error),
    };
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let (Ok(actor), Ok(layer), Ok(book), Ok(version), Some(mode)) = (
        PositiveId::new(actor),
        PositiveId::new(raw_layer),
        PositiveId::new(form.book_id),
        PositiveId::new(form.expected_version_id),
        PackagePaidMode::parse_with_days(&form.mode, form.days.as_deref()),
    ) else {
        return deny(StatusCode::UNPROCESSABLE_ENTITY);
    };
    if form.confirm != "yes" || form.expected_revision < 0 {
        return deny(StatusCode::UNPROCESSABLE_ENTITY);
    }
    match PgLayers::new(state.accounts.pool().clone())
        .set_package_paid_mode(actor, layer, book, version, form.expected_revision, mode)
        .await
    {
        Ok(_) => private_response(
            Redirect::to(&format!("/me/layers/{raw_layer}/sales?updated=1")),
            &[],
        ),
        Err(error) => deny(layer_books::status(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn h_ui_19_page_displays_paid_only_notice_and_csrf() {
        let html = show_page(
            12,
            &PackageSalePage {
                version_id: 9,
                editable: true,
                books: vec![
                    tor_commerce::repositories::layer_package_sales::PackageSaleBook {
                        id: 41,
                        title: "<script>x</script>".into(),
                        revision: 2,
                        restricted_here: true,
                        restricted_elsewhere: false,
                        until_utc: None,
                        days: None,
                    },
                ],
            },
            "safe-token",
            false,
        )
        .0;
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>x</script>"));
        assert!(html.contains("name=\"expected_revision\" value=\"2\""));
        assert!(html.contains("name=\"csrf_token\" value=\"safe-token\""));
        assert!(html.contains("только новых покупок платных глав"));
        assert!(html.contains(r#"class="ui-check-row""#));
        assert!(html.contains(r#"name="confirm" value="yes" required"#));
        assert!(html.contains(r#"href="/me/layers/12/books""#));
    }
}
