//! Private HTML for the independently moderated deletion queue.
//! Kept separate from the privileged decision handlers to enforce a bounded
//! module size as filtering and accessible UI grow.
use crate::pages;
use crate::pages::admin_shell::queue_card::{self, QueueDecision};
use std::fmt::Write as _;
use tor_accounts::repositories::{
    moderation_books::ModerationDeletionRequest, moderation_card_info::ModerationCardInfos,
};

pub(super) struct DeletionQueueFilters<'a> {
    pub administrator: bool,
    pub infos: &'a ModerationCardInfos,
    pub preview_available: bool,
    pub search: Option<&'a str>,
    pub level: Option<&'a str>,
    pub wait: Option<&'a str>,
}

pub(super) fn render_deletion_queue(
    rows: &[ModerationDeletionRequest],
    csrf: &str,
    registration_count: i64,
    cover_count: i64,
    deletion_count: i64,
    filters: DeletionQueueFilters<'_>,
) -> String {
    let token = pages::escape_html(csrf);
    let legacy_note = if filters.administrator {
        ""
    } else {
        "<p>Это решение не удаляет главы и не предоставляет платные права.\n                  После одобрения книга удаляется из публичного доступа сразу.\n                  Купленные и сохранённые главы остаются в личных библиотеках.</p>"
    };
    let legacy_control = if filters.administrator {
        ""
    } else {
        r#"<p><a href="/moderation/books/control">Контроль и удержания книг</a></p>"#
    };
    let search = pages::escape_html(filters.search.unwrap_or(""));
    let level = filters.level.unwrap_or("");
    let selected = |tier: &str| if level == tier { " selected" } else { "" };
    let level_all = selected("");
    let level_basic = selected("basic");
    let level_adult = selected("adult");
    let level_pro = selected("pro_adult");
    let level_legacy = selected("legacy");
    let wait = filters.wait.unwrap_or("");
    let waiting_selected = |age: &str| if wait == age { " selected" } else { "" };
    let wait_any = waiting_selected("");
    let wait_new = waiting_selected("lt24");
    let wait_day = waiting_selected("gte24");
    let wait_three = waiting_selected("gte72");
    let mut cards = String::new();
    for item in rows {
        let title = pages::escape_html(&item.title);
        if filters.administrator {
            let meta = queue_card::metadata(
                filters
                    .infos
                    .get(&(item.book_id, item.request_revision))
                    .map(Into::into),
                Some(item.owner_user_id),
                "Владелец",
            );
            let src = filters
                .infos
                .get(&(item.book_id, item.request_revision))
                .filter(|info| {
                    filters.preview_available && info.actor_id == Some(item.owner_user_id)
                })
                .and_then(|info| info.approved_cover_revision)
                .map(|slot| {
                    format!(
                        "/odmen/moderation/cover-preview/deletion/{}/{}/{slot}",
                        item.book_id, item.request_revision
                    )
                });
            let cover = queue_card::cover_preview(src.as_deref(), "Обложка книги");
            let body = format!(
                r#"<div class="admin-queue-card__media">{cover}<div><h2><a href="/books/{book}">{title}</a></h2>
                <p>Книга #{book} · Заявка #{revision}</p>{meta}
                <p><a href="/moderation/books/{book}/history">История решений</a></p></div></div>"#,
                book = item.book_id,
                revision = item.request_revision,
            );
            cards.push_str(&queue_card::render(
                &body,
                Some(QueueDecision::Deletion {
                    book: item.book_id,
                    revision: item.request_revision,
                }),
                csrf,
            ));
            continue;
        }
        write!(
            cards,
            r#"<article class="admin-record"><h2>{title}</h2>
               <p>Книга #{book} · Владелец #{owner} · Заявка #{revision}</p>
               <p><a href="/moderation/books/{book}/history">История решений по книге</a></p>
               <details class="moderation-review-confirm">
                 <summary>Рассмотреть удаление книги #{book}</summary>
                 <p>Проверьте книгу и ревизию. Одобрение окончательно удалит
                    её из публичного каталога; сохранённые главы читателей останутся доступны.</p>
               <form method="post" action="/moderation/books/{book}/deletion" class="admin-form">
                 <input type="hidden" name="csrf_token" value="{token}">
                 <input type="hidden" name="request_revision" value="{revision}">
                 <label for="deletion-reason-{book}">Причина отказа (обязательна для отказа)</label>
                 <input class="ui-input" id="deletion-reason-{book}" name="reason" maxlength="2000">
                 <label><input type="checkbox" name="confirmed" value="yes" required> Подтверждаю решение по этой заявке на удаление</label>
                 <div class="moderation-review-actions"><button class="ui-button ui-button--ghost" type="submit" name="decision" value="approve">Подтвердить удаление</button>
                 <button class="ui-button ui-button--ghost" type="submit" name="decision" value="reject">Отклонить удаление</button>
               </div></form></details></article>"#,
            book = item.book_id,
            owner = item.owner_user_id,
            revision = item.request_revision
        )
        .expect("String");
    }
    if cards.is_empty() {
        cards.push_str(r#"<p class="admin-report-empty">Ожидающих решения заявок нет.</p>"#);
    }
    if rows.len() == 40
        && let Some(last) = rows.last()
    {
        write!(
            cards,
            "<form method=\"get\" action=\"/moderation/books/deletions\">
                 <input type=\"hidden\" name=\"before\" value=\"{}\">
                 <input type=\"hidden\" name=\"q\" value=\"{search}\">
                 <input type=\"hidden\" name=\"level\" value=\"{level}\">
                 <input type=\"hidden\" name=\"wait\" value=\"{wait}\">
                 <button type=\"submit\">Следующая страница</button></form>",
            last.book_id
        )
        .expect("String");
    }
    let nav = pages::admin_shell::moderation_navigation(
        "/moderation/books/deletions",
        &pages::admin_shell::AttentionCounts {
            registrations: Some(registration_count),
            covers: Some(cover_count),
            deletions: Some(deletion_count),
        },
        false,
    );
    format!(
        r#"<section class="me-page moderation-workspace"><div class="container">
               <h1>Заявки на удаление книг</h1>
               {nav}
               <form method="get" action="/moderation/books/deletions" class="admin-report-filters">
                 <div class="admin-report-field"><label for="deletion-search">Поиск по названию или ID книги</label>
                 <input class="ui-input" id="deletion-search" name="q" maxlength="120" value="{search}">
                 </div><div class="admin-report-field"><label for="deletion-level">Возрастная категория книги</label>
                 <select class="ui-select" id="deletion-level" name="level">
                   <option value=""{level_all}>Все уровни</option>
                   <option value="basic"{level_basic}>Без ограничений</option>
                   <option value="adult"{level_adult}>18+</option>
                   <option value="pro_adult"{level_pro}>21+</option>
                   <option value="legacy"{level_legacy}>Не указан</option>
                 </select>
                 </div><div class="admin-report-field"><label for="deletion-wait">Время ожидания заявки</label>
                 <select class="ui-select" id="deletion-wait" name="wait">
                   <option value=""{wait_any}>Любое время</option>
                   <option value="lt24"{wait_new}>До 24 часов</option>
                   <option value="gte24"{wait_day}>От 24 часов</option>
                   <option value="gte72"{wait_three}>От 72 часов</option>
                 </select>
                 </div><button class="ui-button" type="submit">Найти</button>
                 <a class="ui-button ui-button--ghost" href="/moderation/books/deletions">Сбросить</a>
               </form>
               {legacy_note}
               {cards}{legacy_control}
               </div></section>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn administrator_deletion_uses_explicit_independent_decisions() {
        let rows = [ModerationDeletionRequest {
            book_id: 42,
            title: "<script>private</script>".into(),
            owner_user_id: 7,
            request_revision: 2,
        }];
        let html = render_deletion_queue(
            &rows,
            "token",
            1,
            2,
            3,
            DeletionQueueFilters {
                administrator: true,
                infos: &ModerationCardInfos::new(),
                preview_available: false,
                search: None,
                level: None,
                wait: None,
            },
        );
        assert!(html.contains("admin-queue-card__body"));
        assert!(html.contains("&lt;script&gt;private&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
        assert_eq!(
            html.matches(r#"action="/moderation/books/42/deletion""#)
                .count(),
            2
        );
        assert_eq!(
            html.matches(r#"type="checkbox" name="confirmed" value="yes" required"#)
                .count(),
            2
        );
        assert!(html.contains(r#"name="decision" value="approve""#));
        assert!(html.contains(r#"name="decision" value="reject""#));
        assert!(!html.contains("Рассмотреть удаление книги #42"));
    }

    #[test]
    fn deletion_cover_is_bound_to_both_revisions() {
        use tor_accounts::repositories::moderation_card_info::ModerationCardInfo;

        let rows = [ModerationDeletionRequest {
            book_id: 42,
            title: "Test".into(),
            owner_user_id: 7,
            request_revision: 2,
        }];
        let infos = ModerationCardInfos::from([(
            (42, 2),
            ModerationCardInfo {
                actor_id: Some(7),
                actor_exists: true,
                actor_label: Some("Owner".into()),
                access_level: Some("adult".into()),
                waiting_seconds: 61,
                approved_cover_revision: Some(5),
            },
        )]);
        let html = render_deletion_queue(
            &rows,
            "token",
            1,
            2,
            3,
            DeletionQueueFilters {
                administrator: true,
                infos: &infos,
                preview_available: true,
                search: None,
                level: None,
                wait: None,
            },
        );
        assert!(html.contains("/odmen/moderation/cover-preview/deletion/42/2/5"));
        assert!(!html.contains("/covers/42/card.webp"));
        assert!(!html.contains("staging/covers/"));
    }
}
