use super::{account::settings::{self, SettingsTab}, escape_html};
use axum::response::Html;
use tor_accounts::services::profile::{Profile, ProfileUpdate};

pub fn profile_settings(
    p: &Profile,
    csrf: &str,
    error: Option<&str>,
    draft: Option<&ProfileUpdate>,
) -> Html<String> {
    let draft = draft.filter(|form| form.expected_revision == p.revision);
    let options = |enabled: bool| {
        format!(
            "<option value=\"false\"{}>Нет</option><option value=\"true\"{}>Да</option>",
            if enabled { "" } else { " selected" },
            if enabled { " selected" } else { "" }
        )
    };
    let banner = error
        .map(|m| format!("<p role=\"alert\">{}</p>", escape_html(m)))
        .unwrap_or_default();
    let handle_section = match p.handle.as_deref() {
        Some(handle) => format!(
            r#"<h2>Уникальный логин</h2><p><strong>@{0}</strong></p><p>Логин закреплён. Бесплатное изменение или удаление недоступно.</p><p><a href="/users/by-handle/{0}">Открыть публичный профиль</a></p>"#,
            escape_html(handle)
        ),
        None => format!(
            r#"<h2>Уникальный логин</h2>
<form class="auth-form" action="/me/settings" method="post" data-settings-save-form>
<input type="hidden" name="csrf_token" value="{}">
<input type="hidden" name="expected_revision" value="{}">
<label for="profile-handle">Логин</label><input class="ui-input" id="profile-handle" name="handle" value="{}" minlength="3" maxlength="32" required autocomplete="off" autocapitalize="none" spellcheck="false">
<p>От 3 до 32 латинских букв, цифр, точек или подчёркиваний. Первый выбор бесплатный. Проверьте написание: бесплатно изменить или удалить логин после сохранения нельзя.</p>
<button class="ui-button" type="submit">Закрепить логин</button></form>"#,
            escape_html(csrf),
            p.revision,
            escape_html(draft.and_then(|form| form.handle.as_deref()).unwrap_or(""))
        ),
    };
    let body = format!(
        r#"{banner}
<div class="me-block-grid"><section class="book-section-card"><h2>Профиль и доступ</h2>
<form class="auth-form" action="/me/settings" method="post" data-settings-save-form>
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="expected_revision" value="{revision}">
<label for="profile-name">Отображаемое имя</label><input class="ui-input" id="profile-name" name="display_name" maxlength="80" value="{name}" required>
<p>Имя видно другим участникам. Не указывайте электронную почту.</p>
<label for="profile-adult">Мне исполнилось 18 лет</label><select class="ui-select" id="profile-adult" name="adult_enabled">{adult}</select>
<button class="ui-button" type="submit">Сохранить настройки</button></form></section>
<section class="book-section-card">{handle_section}</section>
<section class="book-section-card"><h2>Электронная почта</h2><!--PROFILE_EMAIL_STATUS--></section>
<!--AUTHOR_CHAPTER_PRICE_FORM--></div>"#,
        csrf = escape_html(csrf),
        revision = p.revision,
        name = escape_html(
            draft
                .and_then(|form| form.display_name.as_deref())
                .unwrap_or(&p.display_name)
        ),
        handle_section = handle_section,
        adult = options(
            draft
                .and_then(|form| form.adult_enabled)
                .unwrap_or(p.adult_enabled)
        ),
    );
    let body = if error.is_some() {
        body.replace("data-settings-save-form>", "data-settings-save-form data-settings-draft>")
    } else {
        body
    };
    settings::render(SettingsTab::Profile, csrf, &body)
}
