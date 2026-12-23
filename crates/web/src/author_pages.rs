//! Private author book pages. No fake books and no client-supplied user IDs.
use axum::response::Html;
use std::{collections::HashSet, fmt::Write};
use tor_books::services::{authoring::OwnedBookCard, book_registration::ProjectDetails};
use tor_commerce::domain::layers::{LayerTermKind, OwnedLayerSummary};
use tor_contracts::guest_reading::GuestReadingPolicy;

use crate::pages::{escape_html, private_account_layout as layout};

pub fn index(books: &[OwnedBookCard], covers: &HashSet<u64>, csrf: &str) -> Html<String> {
    render_index(books, covers, None, csrf)
}

/// The Layer section is visible only when the author management feature
/// is explicitly enabled; no purchase or subscription is implied.
pub fn index_with_layers(
    books: &[OwnedBookCard],
    covers: &HashSet<u64>,
    layers: &[OwnedLayerSummary],
    csrf: &str,
) -> Html<String> {
    render_index(books, covers, Some(layers), csrf)
}

fn render_index(
    books: &[OwnedBookCard],
    covers: &HashSet<u64>,
    layers: Option<&[OwnedLayerSummary]>,
    csrf: &str,
) -> Html<String> {
    let mut list = String::new();
    if books.is_empty() {
        list.push_str(
            "<div class=\"author-workspace__empty\"><h3>У вас пока нет книг</h3>\
             <p>Создайте книгу, добавьте главы и подготовьте её к публикации.</p></div>",
        );
    } else {
        list.push_str("<ul class=\"author-workspace__books\">");
        for book in books {
            let has_cover = u64::try_from(book.id).is_ok_and(|id| covers.contains(&id));
            let cover = crate::pages::book_card_parts::mini_cover(book.id, has_cover);
            let (status, status_class) = match (
                book.awaiting_deletion,
                book.visibility_status.as_str(),
                book.visibility.as_str(),
            ) {
                (true, _, _) => ("Ожидает удаления", "is-draft"),
                (_, "blocked", _) => ("Заблокирована", "is-draft"),
                (_, "hidden", _) => ("Скрыта", "is-draft"),
                (_, "pending_moderation", _) => ("На модерации", "is-draft"),
                (_, "active", "public") => ("Опубликована", "is-published"),
                (_, "active", "draft") => ("Черновик", "is-draft"),
                _ => ("Статус неизвестен", "is-draft"),
            };
            let workspace = if status_class == "is-published" {
                format!("/books/{}", book.id)
            } else {
                format!("/me/books/{}", book.id)
            };
            let chapter = book.last_chapter_no.map_or_else(
                || "Глав пока нет".to_owned(),
                |number| format!("Последняя добавленная глава №{number}"),
            );
            write!(
                &mut list,
                r#"<li class="author-workspace__book">
<div class="author-workspace__book-summary">{cover}<div>
<h3><a class="author-book-link" href="{workspace}">{title}</a></h3>
<span class="author-book-state {status_class}">{status}</span>
<p>{chapter}</p></div></div>
<a class="ui-button ui-button--primary" href="{workspace}">Управлять книгой</a>
<details class="author-workspace__more"><summary>Другие действия</summary>
<div class="author-workspace__actions">
<a class="text-link" href="/me/books/{id}/settings">Свойства книги</a>
<a class="text-link" href="/me/books/{id}/chapters/new">Добавить главу</a>
<a class="text-link" href="/me/books/{id}/chapters/import">Импорт глав</a>
<a class="text-link" href="/me/books/{id}/settings/delayed-publication">Расписание публикации</a>
<a class="text-link" href="/me/books/{id}/recommendations">Рекомендации</a>
<a class="text-link" href="/books/{id}/stats/reading?days=7">Чтение и продажи</a>
<a class="text-link" href="/me/stats/continuations">Статистика продолжений</a>
<a class="text-link" href="/me/books/{id}/settings/delete">Удаление книги</a>
</div></details>
</li>"#,
                id = book.id,
                title = escape_html(&book.title),
            )
            .expect("write String");
        }
        list.push_str("</ul>");
        if books.len() == 100 {
            list.push_str("<p class=\"author-workspace__limit\">Показаны последние 100 книг.</p>");
        }
    }
    let layer_section = layers.map_or_else(String::new, |owned| {
        let mut section = String::from(
            "<section class=\"author-workspace__layers\" aria-labelledby=\"my-layers-heading\">\
             <h2 id=\"my-layers-heading\">Мои пакеты книг</h2>",
        );
        section.push_str(
            "<p><a class=\"button\" href=\"/me/layers/new\">Создать пакет</a> <a class=\"text-link\" href=\"/me/layers\">Все мои пакеты</a></p>",
        );
        if owned.is_empty() {
            section.push_str("<p class=\"empty-state\">Пакетов пока нет.</p>");
        } else {
            section.push_str("<ul class=\"author-book-list\">");
            for layer in owned {
                write!(
                    section,
                    "<li><a class=\"author-book-link\" href=\"/me/layers/{}/books\">{} — настроить пакет</a></li>",
                    layer.layer_id,
                    escape_html(&layer.title)
                )
                .expect("write String");
            }
            section.push_str("</ul>");
            if owned.len() == 100 {
                section.push_str("<p>Показаны последние 100 пакетов.</p>");
            }
        }
        section.push_str("</section>");
        section
    });
    let content = include_str!("../templates/author_books.html")
        .replace(
            "<!--ACCOUNT_NAVIGATION-->",
            &crate::pages::account_navigation("/me/books", csrf),
        )
        .replace("<!--BOOK_COUNT-->", &books.len().to_string())
        .replace("<!--BOOK_LIST-->", &list)
        .replace("<!--LAYER_SECTION-->", &layer_section);
    layout(
        "Мои книги",
        "Управление вашими книгами и главами.",
        &content,
    )
}

#[cfg(test)]
pub fn layers_index(layers: &[OwnedLayerSummary]) -> Html<String> {
    layers_index_with_forms(layers, "")
}

#[cfg(test)]
pub fn layers_index_with_forms(layers: &[OwnedLayerSummary], csrf: &str) -> Html<String> {
    layers_index_for_owner(layers, csrf, true)
}

pub fn layers_index_for_owner(
    layers: &[OwnedLayerSummary],
    csrf: &str,
    can_create: bool,
) -> Html<String> {
    let mut list = String::new();
    if layers.is_empty() {
        list.push_str(
            "<div class=\"author-layers-page__empty\"><h3>Пакетов пока нет</h3>
             <p>Создайте первый пакет, чтобы объединять книги и продавать доступ к ним.</p></div>",
        );
    } else {
        list.push_str("<ul class=\"author-layers-page__list\">");
        for layer in layers {
            let (status_label, status_class) = match layer.status.as_str() {
                "active" => ("Активен", "is-active"),
                "hidden" => ("Скрыт", "is-hidden"),
                "blocked" => ("Заблокирован", "is-blocked"),
                _ => ("Неизвестный статус", "is-unknown"),
            };
            let terms = match layer.published_terms {
                Some((price, kind)) => {
                    let term = match kind {
                        LayerTermKind::Prepaid30Days => "30 дней",
                        LayerTermKind::Lifetime => "бессрочно",
                    };
                    format!(
                        "Последняя опубликованная цена {} PC · {term}",
                        crate::pc_amount::amount(price)
                    )
                }
                None if layer.status == "blocked" => "Состав и цена недоступны".to_owned(),
                None => "Цена ещё не опубликована".to_owned(),
            };
            write!(&mut list, r#"<li class="author-layer-card author-layer-card--entry"><article class="author-layer-card__listing">
                <div class="author-layer-card__identity">
                  <h3>{}</h3>
                  <span class="author-layer-card__status {status_class}">{status_label}</span>
                  <p class="author-layer-card__summary">{}</p>
                  <p class="author-layer-card__terms">{terms}</p>
                </div>"#, escape_html(&layer.title), escape_html(&layer.description))
                .expect("write package card");
            if matches!(layer.status.as_str(), "active" | "hidden") {
                write!(&mut list, r#"<a class="ui-button ui-button--ghost" href="/me/layers/{}/books">Состав и цена</a>"#, layer.layer_id)
                    .expect("write package link");
            }
            list.push_str("</article></li>");
        }
        list.push_str("</ul>");
        if layers.len() == 100 {
            list.push_str(
                "<p class=\"author-layers-page__limit\">Показаны последние 100 пакетов.</p>",
            );
        }
    }
    let content = include_str!("../templates/author_layers.html")
        .replace(
            "<!--ACCOUNT_NAVIGATION-->",
            &crate::pages::account_navigation("/me/layers", csrf),
        )
        .replace(
            "<!--CREATE_PACKAGE_ACTION-->",
            if can_create {
                r#"<a class="ui-button ui-button--primary" href="/me/layers/new">Создать пакет</a>"#
            } else {
                "Для создания пакета сначала нужна хотя бы одна собственная книга."
            },
        )
        .replace("<!--LAYER_COUNT-->", &layers.len().to_string())
        .replace("<!--LAYER_LIST-->", &list);
    layout("Мои пакеты", "Ваши книжные пакеты и их состав.", &content)
}

pub fn new_book(csrf: &str, command_key: &str, teams: &[(i64, String)]) -> Html<String> {
    let mut options = String::new();
    for (id, name) in teams {
        write!(
            options,
            "<option value=\"{id}\">{}</option>",
            escape_html(name)
        )
        .expect("String");
    }
    let content = include_str!("../templates/author_new_book.html")
        .replace(
            "<!--ACCOUNT_NAVIGATION-->",
            &crate::pages::account_navigation("/me/books/new", csrf),
        )
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--COMMAND_KEY-->", &escape_html(command_key))
        .replace("<!--TEAM_OPTIONS-->", &options)
        .replace(
            "<!--PROJECT_DETAILS_FIELDS-->",
            &project_details_fields(&ProjectDetails::default()),
        )
        .replace(
            "<!--GUEST_READING_FIELDS-->",
            &guest_reading_fields(GuestReadingPolicy::default()),
        );
    layout("Создать книгу", "Новая книга в вашем кабинете.", &content)
}

pub(crate) fn project_details_fields(details: &ProjectDetails) -> String {
    let [vk_url, telegram_url, comment] = details.values();
    include_str!("../templates/author_book_project_fields.html")
        .replace("<!--PROJECT_VK_URL-->", &escape_html(vk_url))
        .replace("<!--PROJECT_TELEGRAM_URL-->", &escape_html(telegram_url))
        .replace("<!--PROJECT_COMMENT-->", &escape_html(comment))
}

/// New-book registration always remains in the open-only preparation mode.
pub(crate) fn guest_reading_fields(policy: GuestReadingPolicy) -> String {
    guest_fields(policy, false, false)
}

pub(crate) fn guest_reading_fields_for_policy(
    policy: GuestReadingPolicy,
    pilot_enabled: bool,
) -> String {
    guest_fields(policy, pilot_enabled, true)
}

fn guest_fields(policy: GuestReadingPolicy, pilot_enabled: bool, editing: bool) -> String {
    debug_assert!(pilot_enabled || policy.mode() == "open");
    let (open, restricted, label, hint) = if pilot_enabled {
        let restricted = policy.mode() == "login_preview";
        (
            if restricted { "" } else { " selected" },
            if restricted { " selected" } else { "" },
            "Полный текст только зарегистрированным",
            "Платность и возрастные ограничения остаются отдельными. Изменение применяется к бесплатным главам после сохранения.",
        )
    } else {
        (
            " selected",
            " disabled",
            "Полный текст только зарегистрированным (пока недоступно)",
            "Платность и возрастные ограничения глав остаются отдельными. Можно подготовить параметры предпросмотра, но до завершения системной приёмки доступен только открытый режим.",
        )
    };
    let mut options = String::new();
    for percent in [10, 20, 30, 50] {
        let selected = if policy.preview_percent() == percent {
            " selected"
        } else {
            ""
        };
        write!(
            options,
            "<option value=\"{percent}\"{selected}>{percent}%</option>"
        )
        .expect("String formatting");
    }
    include_str!("../templates/author_guest_reading_fields.html")
        .replace("<!--GUEST_OPEN_ATTR-->", open)
        .replace("<!--GUEST_RESTRICTED_ATTR-->", restricted)
        .replace("<!--GUEST_RESTRICTED_LABEL-->", label)
        .replace("<!--GUEST_HINT-->", hint)
        .replace("<!--GUEST_CUTOFF-->", &policy.open_through().to_string())
        .replace(
            "<!--GUEST_REQUIRED-->",
            if editing { " required" } else { "" },
        )
        .replace("<!--GUEST_PERCENTS-->", &options)
}

/// Generic duplicate response. Do not reveal whether another user's draft exists.
pub fn create_conflict() -> Html<String> {
    let content = r#"<section class="section auth-section">
      <div class="container"><div class="auth-card author-card" role="alert">
        <p class="eyebrow">Регистрация книги</p>
        <h1>Книга не создана</h1>
        <p>Такое название или ссылка на оригинал уже может использоваться другой книгой.
        Проверьте каталог. Если это ваша книга, откройте её в личном кабинете.
        Также проверьте, не меняли ли вы данные при повторной отправке формы.</p>
        <p><a class="button" href="/catalog">Проверить каталог</a></p>
        <p><a href="/me/books">Мои книги</a> ·
        <a href="/me/books/new">Попробовать с другим названием</a></p>
      </div></div>
    </section>"#;
    layout(
        "Книга не создана",
        "Обнаружено возможное совпадение книги.",
        content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_book_selects_creation_and_reuses_escaped_csrf_for_both_forms() {
        let html = new_book("<csrf>", "<command>", &[(7, "<script>".to_owned())]).0;
        assert!(html.contains("href=\"/me/books/new\" aria-current=\"page\""));
        assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
        assert!(!html.contains("aria-current=\"location\""));
        assert_eq!(
            html.matches("name=\"csrf_token\" value=\"&lt;csrf&gt;\"")
                .count(),
            2
        );
        assert!(html.contains("name=\"command_key\" value=\"&lt;command&gt;\""));
        assert!(!html.contains("<!--ACCOUNT_NAVIGATION-->"));
        assert!(html.contains("<option value=\"7\">&lt;script&gt;</option>"));
        assert!(!html.contains("<!--TEAM_OPTIONS-->"));
    }

    #[test]
    fn new_book_all_metadata_is_visible_in_one_ordered_native_form() {
        let html = new_book("csrf", "command", &[]).0;
        let form = html.split("action=\"/me/books\"").nth(1).unwrap();
        let form = form.split("</form>").next().unwrap();
        assert_eq!(form.matches(" required ").count(), 2);
        for name in [
            "title",
            "target_language",
            "author_name",
            "description",
            "original_title",
            "source_url",
            "extra_source_1",
            "extra_source_2",
            "original_language",
            "release_year",
            "project_status",
            "project_vk_url",
            "project_telegram_url",
            "project_comment",
            "related_book_ids",
            "catalog_section",
            "alt_title_1",
            "alt_title_2",
            "alt_title_3",
            "genres",
            "tags",
            "fandoms",
            "chapter_price_override_pc",
            "team_id",
            "opening_mode",
            "opening_enabled",
            "opening_count",
            "opening_days",
            "opening_time",
            "opening_cap",
            "schedule_enabled",
            "schedule_count",
            "schedule_days",
            "schedule_time",
            "guest_read_mode",
            "guest_open_through_chapter_no",
            "guest_preview_percent",
        ] {
            assert_eq!(form.matches(&format!("name=\"{name}\"")).count(), 1);
        }
        let mut previous = 0;
        for name in [
            "title",
            "alt_title_1",
            "original_title",
            "description",
            "genres",
            "tags",
            "fandoms",
            "source_url",
            "chapter_price_override_pc",
            "team_id",
            "project_status",
            "project_vk_url",
            "project_telegram_url",
            "project_comment",
            "related_book_ids",
            "opening_mode",
            "opening_enabled",
            "opening_count",
            "opening_days",
            "opening_time",
            "opening_cap",
            "schedule_enabled",
            "schedule_count",
            "schedule_days",
            "schedule_time",
            "guest_read_mode",
            "guest_open_through_chapter_no",
            "guest_preview_percent",
        ] {
            let position = form.find(&format!("name=\"{name}\"")).unwrap();
            assert!(position > previous);
            previous = position;
        }
        assert!(!form.contains("<details"));
        assert!(!form.contains("book-optional-fields"));
        assert!(form.contains("value=\"login_preview\" disabled"));
        assert!(!form.contains("name=\"seo_index_owner\""));
        assert!(!form.contains("name=\"seo_enabled\""));
        assert_eq!(form.matches("type=\"submit\">Создать книгу").count(), 1);
    }

    #[test]
    fn author_index_preserves_hostile_titles_navigation_and_the_list_limit() {
        let covers = HashSet::from([100_u64]);
        let empty = index(&[], &covers, "<csrf>").0;
        assert!(empty.contains("У вас пока нет книг"));
        assert!(empty.contains("href=\"/me/books\" aria-current=\"page\""));
        assert!(empty.contains("name=\"csrf_token\" value=\"&lt;csrf&gt;\""));
        assert!(!empty.contains("author-workspace__book\""));
        let mut books: Vec<_> = (1..=100)
            .map(|id| OwnedBookCard {
                id,
                title: format!(
                    "{} <script>alert(1)</script>",
                    "Очень длинное название ".repeat(6)
                ),
                visibility: "draft".into(),
                visibility_status: "active".into(),
                awaiting_deletion: false,
                last_chapter_no: Some(12),
            })
            .collect();
        books[0].visibility = "public".into();
        books[1].visibility = "public".into();
        books[1].visibility_status = "blocked".into();
        books[2].visibility = "public".into();
        books[2].awaiting_deletion = true;
        let html = index(&books, &covers, "csrf").0;
        assert!(html.contains(r#"href="/books/1">Управлять книгой"#));
        for id in [2, 3, 4] {
            assert!(html.contains(&format!(r#"href="/me/books/{id}">Управлять книгой"#)));
            assert!(!html.contains(&format!(r#"href="/books/{id}">Управлять книгой"#)));
        }
        assert!(html.contains("/covers/100/card.webp"));
        assert!(!html.contains("/covers/99/card.webp"));
        assert!(html.contains("Последняя добавленная глава №12"));
        assert!(html.contains("Показаны последние 100 книг."));
        assert!(html.contains("/me/books/100/settings/delete"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!html.contains("<script>alert(1)</script>"));
    }

    #[test]
    fn d_05_owned_layer_navigation_is_escaped_and_feature_scoped() {
        let layers = vec![OwnedLayerSummary {
            layer_id: 91,
            title: "Layer <script>alert(1)</script>".to_owned(),
            description: String::new(),
            status: "active".to_owned(),
            metadata_revision: 1,
            published_terms: None,
        }];
        let visible = index_with_layers(&[], &HashSet::new(), &layers, "csrf").0;
        assert!(visible.contains("/me/layers/91/books"));
        assert!(visible.contains("/me/layers/new"));
        assert!(visible.contains("href=\"/me/layers\""));
        assert!(visible.contains("Layer &lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!visible.contains("<script>alert(1)</script>"));
        assert!(!visible.contains("user_id"));
        let disabled = index(&[], &HashSet::new(), "csrf").0;
        assert!(!disabled.contains("my-layers-heading"));
        assert!(!disabled.contains("/me/layers/91/books"));
    }

    #[test]
    fn d_05_packages_index_is_only_navigation_not_inline_edit_forms() {
        let layers = [
            OwnedLayerSummary {
                layer_id: 91,
                title: "<script>Не доверять</script>".into(),
                description: "<b>Содержание</b>".into(),
                status: "active".into(),
                metadata_revision: 4,
                published_terms: Some((12345, LayerTermKind::Prepaid30Days)),
            },
            OwnedLayerSummary {
                layer_id: 92,
                title: "Скрытый".into(),
                description: "Не опубликован".into(),
                status: "hidden".into(),
                metadata_revision: 5,
                published_terms: None,
            },
            OwnedLayerSummary {
                layer_id: 93,
                title: "Заблокированный".into(),
                description: String::new(),
                status: "blocked".into(),
                metadata_revision: 6,
                published_terms: None,
            },
        ];
        let html = layers_index_with_forms(&layers, "<csrf>").0;
        assert!(html.contains("class=\"account-sidebar\""));
        assert!(html.contains("В списке: 3"));
        assert!(html.contains("href=\"/me/layers/91/books\""));
        assert!(html.contains("href=\"/me/layers/92/books\""));
        assert!(!html.contains("href=\"/me/layers/93/books\""));
        assert!(html.contains("Заблокирован"));
        assert!(html.contains("123,45 PC · 30 дней"));
        assert!(!html.contains("action=\"/me/layers/91/metadata\""));
        assert!(!html.contains("name=\"expected_revision\""));
        assert!(html.contains("&lt;script&gt;Не доверять&lt;/script&gt;"));
        assert!(html.contains("&lt;b&gt;Содержание&lt;/b&gt;"));
        assert!(!html.contains("<script>Не доверять</script>"));
        assert!(!html.contains("user_id"));
        let empty = layers_index_with_forms(&[], "csrf").0;
        assert!(empty.contains("Пакетов пока нет"));
    }

    #[test]
    fn d_05_owner_layer_cards_are_escaped_and_only_link_to_details() {
        let layers = vec![OwnedLayerSummary {
            layer_id: 91,
            title: "Слой <script>alert(1)</script>".to_owned(),
            description: "<b>Описание</b>".to_owned(),
            status: "hidden".to_owned(),
            metadata_revision: 2,
            published_terms: None,
        }];
        let html = layers_index(&layers).0;
        assert!(html.contains("Мои пакеты"));
        assert!(html.contains("href=\"/me/layers/new\""));
        assert!(html.contains("href=\"/me/layers/91/books\""));
        assert!(html.contains("Слой &lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(html.contains("&lt;b&gt;Описание&lt;/b&gt;"));
        assert!(!html.contains("action=\"/me/layers/91/metadata\""));
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(!html.contains("user_id"));
        assert!(!html.contains("wallet"));
    }
}
