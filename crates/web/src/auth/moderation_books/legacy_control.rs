//! Unchanged standalone moderator control view.
use crate::pages;
use std::fmt::Write as _;
use tor_accounts::repositories::moderation_books::ModerationBook;

pub(super) fn render(rows: &[ModerationBook], csrf: &str) -> String {
    let mut list = String::new();
    for row in rows {
        let title = pages::escape_html(&row.title);
        let visibility = match row.visibility.as_str() {
            "public" => "Публикация включена",
            "draft" => "Черновик",
            _ => "Состояние публикации неизвестно",
        };
        let current = if row.admin_hold {
            "Удерживается модерацией"
        } else {
            "Без удержания"
        };
        let action = if row.admin_hold {
            "Снять удержание"
        } else {
            "Удержать"
        };
        let next = !row.admin_hold;
        let owner = row
            .owner_user_id
            .map_or_else(|| "—".to_owned(), |id| id.to_string());
        let registration_reviewer = match (row.approved_by_user_id, row.approved_by_name.as_deref())
        {
            (Some(id), Some(name)) => format!(
                "Первичную регистрацию одобрил {} (#{id})",
                pages::escape_html(name)
            ),
            _ => "Первоначальное решение не установлено".to_owned(),
        };
        write!(
            list,
            r#"<article class="admin-record moderation-control__record">
               <h2>{title}</h2><div class="admin-record__meta">
               <p>{visibility} · {current}</p><p>Книга #{id} · Владелец #{owner}</p></div>
               <p class="moderation-control__reviewer">{registration_reviewer}</p>
               <nav class="moderation-control__links" aria-label="История и обложка книги">
                 <a class="ui-button ui-button--ghost ui-button--small" href="/moderation/books/{id}/registration-history">История регистрации</a>
                 <a class="ui-button ui-button--ghost ui-button--small" href="/moderation/books/{id}/history">Все решения</a>
                 <a class="ui-button ui-button--ghost ui-button--small" href="/moderation/books/{id}/cover-history">Обложка / история</a></nav>
               <form method="post" action="/moderation/books/{id}/hold" class="admin-form moderation-control__hold">
               <input type="hidden" name="csrf_token" value="{csrf}">
               <input type="hidden" name="expected_hold" value="{held}">
               <input type="hidden" name="new_hold" value="{next}">
               <button class="ui-button ui-button--ghost" type="submit">{action}</button>
               </form>"#,
            id = row.id,
            held = row.admin_hold,
        )
        .expect("String");
        let mut choices = String::new();
        for (value, label) in [
            ("active", "Активна"),
            ("hidden", "Скрыта"),
            ("pending_moderation", "На модерации"),
            ("blocked", "Заблокирована"),
        ] {
            let selected = if row.visibility_status == value {
                " selected"
            } else {
                ""
            };
            write!(
                choices,
                r#"<option value="{value}"{selected}>{label}</option>"#
            )
            .expect("String");
        }
        write!(
            list,
            r#"<form method="post" action="/moderation/books/{id}/visibility" class="admin-form moderation-control__visibility">
               <input type="hidden" name="csrf_token" value="{csrf}">
               <input type="hidden" name="expected_status" value="{current}">
               <input type="hidden" name="expected_revision" value="{revision}">
               <label for="visibility-status-{id}">Видимость на сайте</label>
               <select class="ui-select" id="visibility-status-{id}" name="new_status">{choices}</select>
               <label class="moderation-control__confirm"><input type="checkbox" name="confirmed" value="yes"><span>Подтверждаю блокировку книги (только при выборе блокировки)</span></label>
               <button class="ui-button" type="submit">Сохранить видимость</button></form></article>"#,
            id = row.id,
            current = pages::escape_html(&row.visibility_status),
            revision = row.visibility_status_revision,
        )
        .expect("String");
    }
    if rows.is_empty() {
        list.push_str(r#"<p class="admin-report-empty">Книги отсутствуют.</p>"#);
    }
    if rows.len() == 40
        && let Some(last) = rows.last()
    {
        write!(
            list,
            r#"<a class="ui-button ui-button--ghost" href="/moderation/books/control?before={}">Следующая страница</a>"#,
            last.id
        )
        .expect("String");
    }
    let nav = pages::admin_shell::moderation_navigation(
        "/moderation/books/control",
        &pages::admin_shell::AttentionCounts::default(),
        false,
    );
    format!(
        r#"<section class="me-page moderation-workspace moderation-control"><div class="container">
              <h1>Контроль книг модератором</h1>
              {nav}
              <p class="moderation-control__help">Контроль видимости и удержаний — не подтверждение заявки.
              Удержание не меняет авторскую публикацию и не создаёт
              административное право на платные главы.</p>
              {list}</div></section>"#
    )
}
