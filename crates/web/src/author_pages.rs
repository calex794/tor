//! Private author book pages. No fake books and no client-supplied user IDs.
use axum::response::Html;
use std::fmt::Write;
use tor_books::services::book_registration::ProjectDetails;
use tor_commerce::domain::layers::{LayerTermKind, OwnedLayerSummary};
use tor_contracts::guest_reading::GuestReadingPolicy;

use crate::pages::{escape_html, private_account_layout as layout};

mod owned_book_list;
pub use owned_book_list::{index, index_with_layers};
pub(crate) use owned_book_list::{index_with_card_facts, OwnedBookNavigation, OwnerCardMetrics};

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

#[cfg(test)]
pub fn new_book(csrf: &str, command_key: &str, teams: &[(i64, String)]) -> Html<String> {
    new_book_with_guest_reading(csrf, command_key, teams, false)
}

pub(crate) fn new_book_with_guest_reading(
    csrf: &str,
    command_key: &str,
    teams: &[(i64, String)],
    guest_reading: bool,
) -> Html<String> {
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
            &guest_fields(GuestReadingPolicy::default(), guest_reading, false, false),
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

pub(crate) fn guest_reading_fields_for_policy(
    policy: GuestReadingPolicy,
    pilot_enabled: bool,
    review: bool,
) -> String {
    guest_fields(policy, pilot_enabled, true, review)
}

fn guest_fields(
    policy: GuestReadingPolicy,
    pilot_enabled: bool,
    editing: bool,
    review: bool,
) -> String {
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
            "Ограничение гостевого чтения пока недоступно.",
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
    let (panel_start, panel_end, preview_start, preview_end, footer) = if editing {
        let start = if review || policy.mode() == "login_preview" {
            r#"<details class="guest-preview-details" data-guest-preview open><summary>Параметры предпросмотра</summary><div class="author-editor__fields">"#
        } else {
            r#"<details class="guest-preview-details" data-guest-preview><summary>Параметры предпросмотра</summary><div class="author-editor__fields">"#
        };
        (
            r#"<div id="book-guest-reading-panel" class="bp-guest-fields">"#,
            "</div>",
            start,
            "</div></details>",
            "",
        )
    } else {
        (
            r#"<fieldset class="author-editor__panel" id="book-guest-reading-panel"><legend>Доступ к бесплатным главам</legend><p class="author-editor__hint"><!--GUEST_HINT--></p>"#,
            "</fieldset>",
            "",
            "",
            r#"<p class="author-editor__hint">Показ в поисковых системах регулирует администрация сайта. Ограничение для гостей не защищает текст от копирования.</p>"#,
        )
    };
    include_str!("../templates/author_guest_reading_fields.html")
        .replace("<!--GUEST_PANEL_START-->", panel_start)
        .replace("<!--GUEST_PANEL_END-->", panel_end)
        .replace("<!--GUEST_PREVIEW_START-->", preview_start)
        .replace("<!--GUEST_PREVIEW_END-->", preview_end)
        .replace("<!--GUEST_FOOTER-->", footer)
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
    use std::collections::HashSet;
    use tor_books::services::owned_book_list::{OwnedBookListRow, OwnedBooksPage};

    #[test]
    fn new_book_selects_parent_and_escapes_csrf_for_creation_form() {
        let html = new_book("<csrf>", "<command>", &[(7, "<script>".to_owned())]).0;
        assert!(html.contains("href=\"/me/books\" aria-current=\"location\""));
        assert_eq!(html.matches("aria-current=\"location\"").count(), 1);
        assert!(!html.contains("aria-current=\"page\""));
        assert_eq!(
            html.matches("name=\"csrf_token\" value=\"&lt;csrf&gt;\"")
                .count(),
            1
        );
        assert!(!html.contains("action=\"/logout\""));
        assert!(html.contains("name=\"command_key\" value=\"&lt;command&gt;\""));
        assert!(!html.contains("<!--ACCOUNT_NAVIGATION-->"));
        assert!(html.contains("<option value=\"7\">&lt;script&gt;</option>"));
        assert!(!html.contains("<!--TEAM_OPTIONS-->"));
    }

    #[test]
    fn general_registration_enables_choice_but_defaults_to_open() {
        let html = new_book_with_guest_reading("csrf", "command", &[], true).0;
        assert!(html.contains("value=\"open\" selected"));
        assert!(html.contains("value=\"login_preview\">"));
        assert!(!html.contains("value=\"login_preview\" disabled"));
        assert!(html.contains("value=\"20\" selected"));
    }

    #[test]
    fn new_book_all_metadata_remains_in_one_native_form() {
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
            "guest_read_mode",
            "guest_open_through_chapter_no",
            "guest_preview_percent",
            "project_status",
            "project_vk_url",
            "project_telegram_url",
            "project_comment",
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
            "team_id",
            "related_book_ids",
        ] {
            let position = form.find(&format!("name=\"{name}\"")).unwrap();
            assert!(position > previous);
            previous = position;
        }
        let tabs = [
            ("main", "title"),
            ("origin", "source_url"),
            ("access", "guest_read_mode"),
            ("release", "schedule_time"),
            ("team", "team_id"),
            ("promo", "related_book_ids"),
        ];
        for (tab, name) in tabs {
            assert!(form.contains(&format!("aria-controls=\"new-book-pane-{tab}\"")));
            let pane = form
                .split_once(&format!("data-new-book-pane=\"{tab}\""))
                .unwrap()
                .1;
            let pane = pane.split("data-new-book-pane=").next().unwrap();
            assert!(pane.contains(&format!("name=\"{name}\"")));
        }
        assert_eq!(form.matches("data-new-book-tab=").count(), 6);
        assert_eq!(form.matches("data-new-book-pane=").count(), 6);
        assert!(!form.contains("<details"));
        assert!(!form.contains("book-optional-fields"));
        assert!(form.contains("value=\"login_preview\" disabled"));
        assert!(!form.contains("name=\"seo_index_owner\""));
        assert!(!form.contains("name=\"seo_enabled\""));
        assert_eq!(form.matches("type=\"submit\">Создать книгу").count(), 1);
    }

    #[test]
    fn author_index_preserves_hostile_titles_navigation_and_pagination() {
        let covers = HashSet::from([3_u64]);
        let empty = index(&OwnedBooksPage::default(), &covers, "<csrf>", true).0;
        assert!(empty.contains("У вас пока нет книг"));
        assert!(empty.contains(r#"href="/me/books" aria-current="page""#));
        assert!(!empty.contains("action=\"/logout\""));
        assert!(!empty.contains("method=\"post\""));
        assert!(!empty.contains(r#"class="author-workspace__book""#));
        let page = OwnedBooksPage {
            books: ["published", "moderation", "rejected", "unpublished"]
                .into_iter()
                .enumerate()
                .map(|(i, state)| OwnedBookListRow {
                    id: i as i64 + 1,
                    title: "Книга <script>alert(1)</script>".into(),
                    state: state.into(),
                    chapter_count: 12,
                    paid_count: 5,
                    last_release_date: (i == 0).then(|| "23.12.2026".to_owned()),
                })
                .collect(),
            search: "<search>".into(),
            filter: "all".into(),
            before: Some(31),
            next: Some(1),
        };
        let html = index(&page, &covers, "csrf", true).0;
        for id in 1..=4 {
            assert!(html.contains(&format!(r#"class="author-book-link" href="/books/{id}""#)));
            assert!(!html.contains(&format!(
                r#"class="author-book-link" href="/me/books/{id}""#
            )));
        }
        assert!(html.contains("/books/2#book-state"));
        assert!(html.contains("/books/3#book-state"));
        assert!(!html.contains("/me/books/2/registration-status"));
        assert!(html.contains("На модерации") && html.contains("Отказано"));
        assert!(!html.contains("Черновик") && !html.contains("Управлять книгой"));
        assert!(html.contains("12 глав"));
        assert!(html.contains("Платные главы: 5"));
        assert!(html.contains("owner-metric-rating"));
        assert!(html.contains("owner-book-income"));
        assert_eq!(html.matches("23.12.2026").count(), 1);
        assert!(html.contains(r#"name="before" value="1""#));
        assert!(html.contains(r#"value="&lt;search&gt;""#));
        assert!(html.contains("/me/books/3/cover/card.webp"));
        assert_eq!(html.matches("class=\"owner-cover-action\"").count(), 4);
        for id in 1..=4 {
            assert!(html.contains(&format!(
                r#"class="owner-cover-action" href="/me/books/{id}/settings#bp-cover""#
            )));
        }
        assert_eq!(html.matches("aria-label=\"Добавить обложку").count(), 3);
        assert_eq!(html.matches("aria-label=\"Изменить обложку").count(), 1);
        let disabled = index(&page, &HashSet::new(), "csrf", false).0;
        assert!(!disabled.contains("owner-cover-action"));
        assert!(!disabled.contains("/settings#bp-cover"));
        assert!(!html.contains("/me/books/3/settings/delete"));
        assert!(!html.contains("class=\"author-workspace__more\""));
        assert!(html.contains("/me/books/3/settings/delayed-publication"));
        assert!(html.contains("Свойства книги"));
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
        let visible = index_with_layers(
            &OwnedBooksPage::default(),
            &HashSet::new(),
            &layers,
            "csrf",
            false,
        )
        .0;
        assert!(visible.contains("/me/layers/91/books"));
        assert!(visible.contains("/me/layers/new"));
        assert!(visible.contains("href=\"/me/layers\""));
        assert!(visible.contains("Layer &lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!visible.contains("<script>alert(1)</script>"));
        assert!(!visible.contains("user_id"));
        let disabled = index(&OwnedBooksPage::default(), &HashSet::new(), "csrf", false).0;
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
