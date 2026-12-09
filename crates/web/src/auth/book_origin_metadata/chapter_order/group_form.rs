//! Native group selection and review, with the exact numeric plan in the POST.
use super::{layout, OrderForm};
use axum::response::Html;
use std::fmt::Write as _;
use tor_books::{
    repositories::postgres::{
        ChapterDisplayGroupCommand, ChapterDisplayGroupPreview, ChapterDisplayRankChange,
        ChapterGroupNumberSelection, ChapterOrderHistoryEntry, NumberedGroupPreview,
    },
    services::{authoring::AuthorError, chapter_display_order::MAX_MOVE_GROUP},
};

fn parse_number(value: &str) -> Result<i32, AuthorError> {
    let number: i32 = value.trim().parse().map_err(|_| AuthorError::Invalid)?;
    if number <= 0 {
        return Err(AuthorError::Invalid);
    }
    Ok(number)
}

pub(super) fn selection(
    input: &OrderForm,
) -> Result<(ChapterGroupNumberSelection, Option<i32>), AuthorError> {
    if input.chapter_no.is_some()
        || input.chapter_id.is_some()
        || input.before_id.is_some()
        || input.revision.is_some()
        || input.current_key.is_some()
        || input.next_key.is_some()
        || input.group_plan.is_some()
    {
        return Err(AuthorError::Invalid);
    }
    if input.action == "undo_preview" {
        if input.group_numbers.is_some() || input.before_no.is_some() {
            return Err(AuthorError::Invalid);
        }
        return Ok((ChapterGroupNumberSelection::UndoLatest, None));
    }
    let raw = input.group_numbers.as_deref().ok_or(AuthorError::Invalid)?;
    if raw.len() > 1200 {
        return Err(AuthorError::Invalid);
    }
    let selection = if let Some((first, last)) = raw.split_once('-') {
        ChapterGroupNumberSelection::Range {
            first: parse_number(first)?,
            last: parse_number(last)?,
        }
    } else {
        let numbers = raw
            .split(',')
            .take(MAX_MOVE_GROUP + 1)
            .map(parse_number)
            .collect::<Result<Vec<_>, _>>()?;
        if !(2..=MAX_MOVE_GROUP).contains(&numbers.len()) {
            return Err(AuthorError::Invalid);
        }
        ChapterGroupNumberSelection::Explicit(numbers)
    };
    let before = input
        .before_no
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .map(parse_number)
        .transpose()?;
    Ok((selection, before))
}

fn decode_changes(raw: &str) -> Result<Vec<ChapterDisplayRankChange>, AuthorError> {
    if raw.len() > 6200 {
        return Err(AuthorError::Invalid);
    }
    let mut changes = Vec::new();
    for row in raw.split(';') {
        let values = row
            .split(',')
            .take(4)
            .map(|part| part.parse::<i64>().map_err(|_| AuthorError::Invalid))
            .collect::<Result<Vec<_>, _>>()?;
        let [chapter_id, current_key, next_key] = values.as_slice() else {
            return Err(AuthorError::Invalid);
        };
        if *chapter_id <= 0 || *current_key <= 0 || *next_key <= 0 {
            return Err(AuthorError::Invalid);
        }
        if changes.len() >= MAX_MOVE_GROUP {
            return Err(AuthorError::Invalid);
        }
        changes.push(ChapterDisplayRankChange {
            chapter_id: *chapter_id,
            current_key: *current_key,
            next_key: *next_key,
        });
    }
    Ok(changes)
}

pub(super) fn reviewed(
    book: i64,
    input: &OrderForm,
) -> Result<ChapterDisplayGroupPreview, AuthorError> {
    if input.chapter_no.is_some()
        || input.before_no.is_some()
        || input.chapter_id.is_some()
        || input.current_key.is_some()
        || input.next_key.is_some()
        || input.group_numbers.is_some()
    {
        return Err(AuthorError::Invalid);
    }
    let changes = decode_changes(input.group_plan.as_deref().ok_or(AuthorError::Invalid)?)?;
    let command = if input.action == "undo_apply" {
        if input.before_id.is_some() {
            return Err(AuthorError::Invalid);
        }
        ChapterDisplayGroupCommand::UndoLatest
    } else {
        ChapterDisplayGroupCommand::Move {
            chapter_ids: changes.iter().map(|row| row.chapter_id).collect(),
            before_chapter_id: input.before_id,
        }
    };
    Ok(ChapterDisplayGroupPreview {
        book_id: book,
        revision: input.revision.ok_or(AuthorError::Invalid)?,
        command,
        changes,
    })
}

pub(super) fn history_panel(entries: &[ChapterOrderHistoryEntry]) -> String {
    use std::fmt::Write as _;
    if entries.is_empty() {
        return "<h2>Последние изменения порядка</h2><p>Переносов пока нет.</p>".to_owned();
    }
    let mut html = "<h2>Последние изменения порядка</h2><ol>".to_owned();
    for entry in entries {
        let action = entry.undo_of_revision.map_or_else(
            || "перенос".to_owned(),
            |revision| format!("отмена изменения №{revision}"),
        );
        let _ = write!(
            html,
            "<li>Изменение №{}: {action}. Глав: {}.",
            entry.revision, entry.chapter_count,
        );
        if !entry.chapter_numbers.is_empty() {
            let numbers = entry
                .chapter_numbers
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            let _ = write!(html, " Номера: {numbers}.");
        }
        html.push_str("</li>");
    }
    html.push_str("</ol>");
    html
}

pub(super) fn controls(book: i64, csrf: &str, selected: &str) -> String {
    let csrf = crate::pages::escape_html(csrf);
    format!(
        r#"<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<fieldset class="author-editor__panel"><legend>Переместить группу глав</legend>
<label for="group-numbers">Номера глав или диапазон</label>
<input id="group-numbers" class="ui-input" value="{selected}" name="group_numbers" type="text" maxlength="1200" required placeholder="1, 4, 8 или 20-30">
<p>От 2 до 100 существующих глав. Диапазон включает доступные главы, пропуски номеров не заполняются. Текущий порядок внутри группы сохранится.</p>
<label for="group-before">Перед главой с номером (группа)</label>
<input id="group-before" class="ui-input" name="before_no" type="number" min="1">
<p>Пустое поле — в конец оглавления.</p>
<input type="hidden" name="action" value="group_preview">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Проверить перемещение группы</button>
</fieldset></form>
<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<fieldset class="author-editor__panel"><legend>Отмена последней перестановки</legend>
<p>Можно отменить только последнюю перестановку, если оглавление не изменилось и старые позиции свободны.</p>
<input type="hidden" name="action" value="undo_preview">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Проверить отмену перестановки</button>
</fieldset></form>"#,
    )
}

fn neighbor(number: Option<i32>, fallback: &str) -> String {
    number.map_or_else(|| fallback.to_owned(), |no| format!("№{no}"))
}

fn encode_changes(changes: &[ChapterDisplayRankChange]) -> String {
    let mut encoded = String::new();
    for (index, row) in changes.iter().enumerate() {
        if index != 0 {
            encoded.push(';');
        }
        write!(
            encoded,
            "{},{},{}",
            row.chapter_id, row.current_key, row.next_key
        )
        .expect("String");
    }
    encoded
}

pub(super) fn review(book: i64, csrf: &str, preview: NumberedGroupPreview) -> Html<String> {
    let NumberedGroupPreview {
        plan,
        rows: preview_rows,
    } = preview;
    let count = preview_rows.len();
    let mut rows = String::new();
    for row in preview_rows {
        write!(
            rows,
            "<li>Глава №{}: было между {} и {}; станет между {} и {}.</li>",
            row.number,
            neighbor(row.previous_before, "началом"),
            neighbor(row.previous_after, "концом"),
            neighbor(row.next_before, "началом"),
            neighbor(row.next_after, "концом"),
        )
        .expect("String");
    }
    let encoded = encode_changes(&plan.changes);
    let (action, label, before) = match plan.command {
        ChapterDisplayGroupCommand::Move {
            before_chapter_id, ..
        } => (
            "group_apply",
            "Подтвердить перемещение группы",
            before_chapter_id.map_or_else(String::new, |id| {
                format!(r#"<input type="hidden" name="before_id" value="{id}">"#)
            }),
        ),
        ChapterDisplayGroupCommand::UndoLatest => (
            "undo_apply",
            "Подтвердить отмену перестановки",
            String::new(),
        ),
    };
    let csrf_escaped = crate::pages::escape_html(csrf);
    let status = if plan
        .changes
        .iter()
        .all(|row| row.current_key == row.next_key)
    {
        "Главы уже находятся на указанном месте."
    } else {
        "Будет изменено только место глав в оглавлении."
    };
    let html = format!(
        r#"<section class="book-section-card"><h2>Предварительный просмотр группы</h2>
<p>Выбрано глав: {count}. {status} Соседи указаны среди остальных видимых глав, вне выбранной группы.</p>
<ol>{rows}</ol><p>Номера, публикации, покупки, ссылки и права доступа сохраняются.</p>
<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<input type="hidden" name="action" value="{action}">
<input type="hidden" name="csrf_token" value="{csrf_escaped}">
<input type="hidden" name="revision" value="{revision}">
<input type="hidden" name="group_plan" value="{encoded}">
{before}
<button class="ui-button" type="submit">{label}</button>
<a href="/me/books/{book}/settings/chapter-order">Выбрать заново</a>
</form></section>"#,
        revision = plan.revision,
    );
    layout(book, csrf, &html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_overlong_or_malformed_group_review() {
        for value in ["", "1,2", "1,2,3,4", "1,0,3", "1,2,3;", "-1,2,3"] {
            assert!(decode_changes(value).is_err());
        }
        let decoded = decode_changes("1,2,3;4,5,6").unwrap();
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[1].next_key, 6);
        assert_eq!(encode_changes(&decoded), "1,2,3;4,5,6");
        assert_eq!(encode_changes(&decoded[..1]), "1,2,3");
        assert!(encode_changes(&[]).is_empty());
        assert!(decode_changes(&vec!["1,2,3"; 101].join(";")).is_err());
    }
}
