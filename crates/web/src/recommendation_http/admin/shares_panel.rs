//! MATCH-03 presentation only: no policy, authorization or storage changes.
use crate::pages as html;
use axum::response::Html;
use std::fmt::Write;
use tor_recommendations::repositories::feedback::{ShelfShareAuditRow, ShelfShareSnapshot};

const WITH_TEAM: [(&str, &str); 3] = [
    ("author_pct", "Другие книги владельца"),
    ("teammate_pct", "Книги команды"),
    ("other_authors_pct", "Книги других авторов"),
];
const WITHOUT_TEAM: [(&str, &str); 2] = [
    ("no_team_author_pct", "Другие книги владельца"),
    ("no_team_other_authors_pct", "Книги других авторов"),
];

fn shares<const N: usize>(
    out: &mut String,
    key: &str,
    title: &str,
    fields: [(&str, &str); N],
    values: [u8; N],
) {
    let sum: u16 = values.iter().map(|value| u16::from(*value)).sum();
    write!(
        out,
        r#"<fieldset class="rec-share-group" data-share-group="{key}"><legend>{title}</legend><div class="rec-share-fields">"#
    )
    .expect("share group");
    for ((name, label), value) in fields.into_iter().zip(values) {
        write!(
            out,
            r#"<label class="rec-share-field"><span>{label}, %</span><input name="{name}" type="number" min="0" max="100" value="{value}" required class="ui-input" inputmode="numeric"></label>"#
        )
        .expect("share field");
    }
    write!(
        out,
        r#"</div><p class="rec-share-total">Сумма: <output data-share-sum>{sum}%</output> / 100%. <span data-share-warning role="status">{}</span></p></fieldset>"#,
        if sum == 100 {
            ""
        } else {
            "Сумма должна равняться 100%."
        }
    )
    .expect("share total");
}

pub(super) fn share_markup(
    policy: ShelfShareSnapshot,
    history: &[ShelfShareAuditRow],
    csrf: &str,
    enabled: bool,
) -> String {
    let mut out = String::from(
        r#"<section class="section"><div class="container rec-admin"><header class="ui-page-header"><div><h1 class="ui-page-header__title">Управление рекомендациями</h1><p>Органическая выдача, модель подбора и редакционные назначения. Права на книги проверяются отдельно.</p></div></header><section class="book-section-card" aria-label="Состояние рекомендаций"><h2>Состояние системы</h2>"#,
    );
    if enabled {
        out.push_str(r#"<p data-testid="rec-policy-on"><strong>Публичная выдача разрешена.</strong> Контекстная модель и её версия настраиваются отдельно.</p>"#);
    } else {
        out.push_str(r#"<p role="status" data-testid="rec-policy-off"><strong>Публичные рекомендации выключены.</strong> Доли можно подготовить без включения выдачи.</p>"#);
    }
    write!(
        out,
        r#"<p>Текущая ревизия долей: <strong>{}</strong>. Изменение процентов не включает публикацию рекомендаций.</p></section><section class="book-section-card" data-testid="rec-share-policy" data-revision="{}"><h2>Органические доли</h2><p>Целевые доли для множества выдач, а не для каждой отдельной полки из пяти книг.</p><form method="post" action="/odmen/recommendations" class="rec-share-form" data-testid="rec-shares-form"><input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="expected_revision" value="{}">"#,
        policy.revision,
        policy.revision,
        html::escape_html(csrf),
        policy.revision
    )
    .expect("share form");
    shares(
        &mut out,
        "with-team",
        "Есть доступные книги команды",
        WITH_TEAM,
        policy.policy.with_team(),
    );
    shares(
        &mut out,
        "without-team",
        "Нет доступных книг команды",
        WITHOUT_TEAM,
        policy.policy.without_team(),
    );
    write!(
        out,
        r#"<fieldset class="rec-share-group"><legend>Редакционные места после бесплатной главы</legend><label>Максимум из пяти карточек<input name="editorial_limit" type="number" min="0" max="4" value="{}" required class="ui-input" inputmode="numeric"></label><p>0 — редакционные назначения здесь выключены. Незанятые места остаются органическими, если есть подходящие книги. Проценты выше относятся только к органическим местам.</p></fieldset>"#,
        policy.policy.editorial_limit(),
    ).expect("editorial limit field");
    out.push_str(r#"<p>Суммы каждой группы должны равняться 100%. Без JavaScript здесь показаны суммы сохранённых долей до изменения полей; сервер проверяет ввод при сохранении. Ноль запрещает категорию, отсутствующие книги не заменяются фиктивными.</p><div class="rec-share-actions"><button class="ui-button ui-button--primary" type="submit" name="action" value="save">Сохранить доли</button></div><details class="rec-restore"><summary>Восстановить исходные доли</summary><p>Будет сохранена новая ревизия: с командой 50/40/10, без команды 70/30, максимум 1 редакционная карточка.</p><button class="ui-button ui-button--ghost" type="submit" name="action" value="defaults" formnovalidate>Восстановить 50/40/10 и 70/30</button></details></form></section>"#);
    out.push_str(r#"<div class="rec-admin-grid"><section class="book-section-card"><h2>Предпросмотр</h2><p>Проверьте полку после бесплатной главы. Предпросмотр не создаёт показов и не меняет доли.</p><a class="ui-button" href="/odmen/recommendations/shelf-preview">Предпросмотр органической полки</a></section><section class="book-section-card"><h2>Модель и версии</h2><p>Жанры, теги и ручные связи книг. Сборка и включение версии выполняются отдельно.</p><a class="ui-button" href="/odmen/recommendations/contextual">Контекстная модель и версии</a><p><a href="/odmen/recommendations/manage">Ручные связи книг</a></p></section><section class="book-section-card"><h2>Редакционное продвижение</h2><p>Ограничение мест задаётся общей политикой выше; кампании и их расписание управляются отдельно.</p><a class="ui-button" href="/odmen/promotion/editorial">Управление редакционными кампаниями</a><p><a href="/odmen/audience/exposure">Показы и переходы</a></p></section></div>"#);
    history_markup(&mut out, &policy, history, csrf);
    out.push_str(r#"</div></section><script src="/assets/recommendations.js" defer></script>"#);
    out
}

fn history_markup(
    out: &mut String,
    policy: &ShelfShareSnapshot,
    history: &[ShelfShareAuditRow],
    csrf: &str,
) {
    out.push_str(r#"<section class="book-section-card" data-testid="rec-policy-history"><h2>История изменений</h2><p>Восстановление создаёт новую ревизию, а не удаляет записи аудита.</p>"#);
    if history.is_empty() {
        out.push_str("<p>Записей пока нет.</p>");
    }
    out.push_str(r#"<ol class="rec-share-history">"#);
    for entry in history {
        let [author, team, other] = entry.with_team;
        let [alone_author, alone_other] = entry.without_team;
        let action = match entry.action.as_str() {
            "set" => "Сохранение долей",
            "restore" => "Восстановление",
            "defaults" => "Исходные значения",
            _ => "Изменение настройки",
        };
        write!(
            out,
            r#"<li data-revision="{}"><div><h3>Ревизия {} · {action}</h3><time>{}</time><p>С командой: <strong>{author}/{team}/{other}</strong> · Без команды: <strong>{alone_author}/{alone_other}</strong></p><p>Редакционных мест: {}</p><details><summary>Служебные сведения</summary><p>Идентификатор администратора: {}. Операция: {}.</p></details></div>"#,
            entry.revision,
            entry.revision,
            html::escape_html(&entry.changed_at),
            entry.editorial_limit,
            entry
                .actor_user_id
                .map_or_else(|| "система".to_owned(), |id| id.to_string()),
            html::escape_html(&entry.action)
        )
        .expect("share history row");
        if entry.revision == policy.revision {
            out.push_str("<p>Текущая ревизия</p>");
        } else {
            write!(
                out,
                r#"<form method="post" action="/odmen/recommendations"><input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="expected_revision" value="{}"><input type="hidden" name="target_revision" value="{}"><button type="submit" class="ui-button ui-button--ghost" name="action" value="restore">Вернуть ревизию {}</button></form>"#,
                html::escape_html(csrf),
                policy.revision,
                entry.revision,
                entry.revision
            )
            .expect("share history restore");
        }
        out.push_str("</li>");
    }
    out.push_str("</ol></section>");
}

pub(super) fn invalid_shares() -> Html<String> {
    html::layout(
        "Не удалось сохранить доли",
        "Проверьте введённые проценты.",
        &html::admin_shell::render(
            "/odmen/recommendations",
            r#"<section class="section"><div class="container"><h1>Не удалось сохранить доли</h1><p role="alert" data-testid="rec-share-invalid">В каждой группе сумма должна равняться 100%, каждое значение доли — целое число от 0 до 100, число редакционных мест — от 0 до 4. Настройки не изменены.</p><p><a class="ui-button" href="/odmen/recommendations">Вернуться к сохранённым долям</a></p></div></section>"#,
        ),
    )
}
