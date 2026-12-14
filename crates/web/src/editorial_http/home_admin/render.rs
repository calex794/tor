//! Native, script-free administrative policy forms and history.
use super::HOME_POLICY_PATH;
use crate::pages::{admin_shell, escape_html, layout};
use axum::{http::StatusCode, response::Html};
use std::fmt::Write;
use tor_accounts::services::security::generate_session_token;
use tor_ads::{domain::home_policy::HomePolicyRevision, services::home_policy::HomePolicyPage};

fn hidden(name: &str, value: &str) -> String {
    format!(
        "<input type=\"hidden\" name=\"{name}\" value=\"{}\">",
        escape_html(value)
    )
}

fn security(csrf: &str, expected: i64, action: &str) -> String {
    format!(
        "{}{}{}{}",
        hidden("csrf_token", csrf),
        hidden("command_key", &generate_session_token()),
        hidden("expected_revision", &expected.to_string()),
        hidden("action", action)
    )
}

fn revision_description(row: &HomePolicyRevision) -> String {
    let actor = row.actor_id.map_or_else(
        || "Исходная миграция".to_owned(),
        |id| format!("Администратор №{id}"),
    );
    let restored = row.restored_from.map_or_else(String::new, |revision| {
        format!(" · Восстановление ревизии №{revision}")
    });
    let config = row.policy;
    format!(
        "<p>{actor} · {}{restored}</p><p>Книг: {} · Продвижение: {} · Персонализация: {}% · Доля владельца: {}% · Органический резерв: {}</p>",
        escape_html(&row.created_at),
        config.slots(),
        config.editorial_limit(),
        config.personalization_percent(),
        config.owner_percent(),
        config.minimum_organic_slots()
    )
}

fn numeric(name: &str, label: &str, value: u32, min: u32, max: u32, step: u32) -> String {
    format!(
        r#"<label>{label}<input class="ui-input" name="{name}" type="number" value="{value}" min="{min}" max="{max}" step="{step}" required></label>"#
    )
}

fn layout_page(content: &str) -> Html<String> {
    layout(
        "Настройки книжной витрины",
        "Управление версиями параметров главной страницы.",
        &admin_shell::render(HOME_POLICY_PATH, content),
    )
}

pub(super) fn page(
    report: &HomePolicyPage,
    csrf: &str,
    live_policy: bool,
    promotion_enabled: bool,
) -> Html<String> {
    let current = &report.current;
    let config = current.policy;
    let runtime_notice = if !promotion_enabled {
        "Публичная витрина отключена."
    } else if live_policy {
        "Каждый новый запрос витрины читает сохранённую ревизию. При ошибке чтения витрина скрывается."
    } else {
        "Настройки сохранены. Применение ревизий отключено; публичная витрина использует значения по умолчанию."
    };
    let mut content = format!(
        r#"<section class="section"><div class="container promotion-workspace">
<header class="ui-page-header"><div><h1 class="ui-page-header__title">Настройки книжной витрины</h1>
<p>Редакционное продвижение не связано с оплатой. Платные позиции отключены.</p></div></header>
<section class="book-section-card" data-home-policy-current="{}">
<h2>Сохранённая ревизия №{}</h2>{}
<p role="status">{runtime_notice}</p>
</section>
<section class="book-section-card"><h2>Изменить настройки</h2>
<p>Лимит продвижения не должен превышать 10, половину мест с округлением вверх или остаток после органического резерва. Целевая доля владельца может быть ослаблена при нехватке кандидатов.</p>
<form class="admin-form promotion-form" method="post" action="{HOME_POLICY_PATH}" data-home-policy-edit>{}"#,
        current.revision,
        current.revision,
        revision_description(current),
        security(csrf, current.revision, "replace")
    );
    for field in [
        numeric("slots", "Размер витрины", config.slots(), 10, 40, 1),
        numeric(
            "editorial_limit",
            "Лимит продвижения",
            config.editorial_limit(),
            0,
            10,
            1,
        ),
        numeric(
            "personalization_percent",
            "Персонализация (%)",
            config.personalization_percent(),
            0,
            100,
            5,
        ),
        numeric(
            "owner_percent",
            "Целевая доля владельца (%)",
            config.owner_percent(),
            10,
            100,
            5,
        ),
        numeric(
            "minimum_organic_slots",
            "Органический резерв",
            config.minimum_organic_slots(),
            0,
            40,
            1,
        ),
    ] {
        content.push_str(&field);
    }
    content.push_str(r#"<button class="ui-button ui-button--primary" type="submit">Сохранить новую ревизию</button></form></section>
<section class="promotion-records" aria-label="История ревизий"><h2>История ревизий</h2>
<p>Восстановление создаёт новую ревизию. Старые записи сохраняются.</p>"#);
    if report.history.is_empty() {
        content.push_str("<p>Предыдущих ревизий на этой странице нет.</p>");
    }
    for row in &report.history {
        write!(
            content,
            r#"<article class="book-section-card" data-home-policy-revision="{}"><h3>Ревизия №{}</h3>{}<form class="admin-form promotion-form" method="post" action="{HOME_POLICY_PATH}" data-home-policy-restore>{}{}<button class="ui-button" type="submit">Восстановить ревизию №{}</button></form></article>"#,
            row.revision,
            row.revision,
            revision_description(row),
            security(csrf, current.revision, "restore"),
            hidden("restore_revision", &row.revision.to_string()),
            row.revision
        )
        .expect("String");
    }
    if let Some(before) = report.next_before {
        write!(
            content,
            r#"<p><a href="{HOME_POLICY_PATH}?before={before}">Более ранние ревизии</a></p>"#
        )
        .expect("String");
    }
    content.push_str("</section></div></section>");
    layout_page(&content)
}

pub(super) fn problem(code: StatusCode) -> Html<String> {
    let message = if code == StatusCode::CONFLICT {
        "Настройки изменились или команда уже использована. Откройте актуальную ревизию и повторите осознанное изменение."
    } else {
        "Недопустимые параметры. Проверьте диапазоны, лимит продвижения и органический резерв."
    };
    layout_page(&format!(
        r#"<section class="book-section-card"><h1>Настройки не сохранены</h1><p role="alert">{message}</p><a class="ui-button" href="{HOME_POLICY_PATH}">Вернуться к текущим настройкам</a></section>"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_ads::domain::home_policy::HomePolicy;

    #[test]
    fn native_forms_expose_revision_bounds_and_escape_history() {
        let first = HomePolicyRevision {
            revision: 1,
            previous_revision: None,
            restored_from: None,
            actor_id: None,
            created_at: "<unsafe>".into(),
            policy: HomePolicy::default(),
        };
        let report = HomePolicyPage {
            current: HomePolicyRevision {
                revision: 2,
                previous_revision: Some(1),
                actor_id: Some(3),
                ..first.clone()
            },
            history: vec![first],
            next_before: Some(1),
        };
        let html = page(&report, "safe-csrf", true, true).0;
        assert!(html.contains("data-home-policy-current=\"2\""));
        assert_eq!(
            html.matches("name=\"expected_revision\" value=\"2\"")
                .count(),
            2
        );
        assert!(html.contains("name=\"restore_revision\" value=\"1\""));
        let limit = "name=\"editorial_limit\" type=\"number\" value=\"10\" min=\"0\" max=\"10\"";
        assert!(html.contains(limit));
        assert!(html.contains("&lt;unsafe&gt;"));
        assert!(!html.contains("<unsafe>"));
        assert!(html.contains("?before=1"));
    }
}
