//! Private, read-only explanation of an already reserved opening paused by a draft.
use tor_books::repositories::postgres::PaidOpeningDraftPause;

pub(super) fn render(pause: PaidOpeningDraftPause) -> String {
    let scheduled = time::OffsetDateTime::from_unix_timestamp(pause.target_unix)
        .ok()
        .and_then(|date| {
            date.to_offset(time::macros::offset!(+3))
                .format(time::macros::format_description!(
                    "[day].[month].[year] [hour]:[minute]"
                ))
                .ok()
        });
    let time_label = scheduled.map_or_else(String::new, |date| {
        format!("<p>Время запланированного открытия: {date} (Москва).</p>")
    });
    format!(
        r#"<section class="book-section-card" id="paid-opening-draft-pause" aria-labelledby="paid-opening-pause-title">
<h2 id="paid-opening-pause-title">Автооткрытие приостановлено</h2>
<p>Глава №{}: есть несохранённая в публикации рабочая редакция.</p>
{time_label}
<p>Рабочий черновик сохраняется, лимит открытия не расходуется. Решите, что делать с черновиком, прежде чем продолжать открытие.</p>
<p>Это состояние уже запланированного открытия. Просмотр настроек не запускает обработчик и не публикует главы.</p>
</section>"#,
        pause.chapter_no
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_pause_is_read_only_and_uses_moscow_wall_time() {
        let html = render(PaidOpeningDraftPause {
            chapter_id: 713,
            chapter_no: 12,
            target_unix: 0,
        });
        assert!(html.contains("Глава №12:"));
        assert!(html.contains("01.01.1970 03:00 (Москва)"));
        assert!(html.contains("лимит открытия не расходуется"));
        assert!(!html.contains("<form"));
        assert!(!html.contains("<button"));
        assert!(!html.contains("713"));
    }
}
