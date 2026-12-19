//! Numeric catalogue snapshots only. No raw evidence or reader identity.
use std::fmt::Write;
use tor_recommendations::repositories::exposure::ReadingCatalogueSnapshot;

fn count(value: Option<i64>) -> String {
    value.map_or_else(|| "—".into(), |n| n.to_string())
}

fn duration(slots: Option<i64>) -> String {
    slots.map_or_else(
        || "—".into(),
        |n| format!("{} ч {:02} мин {:02} с", n / 120, n / 2 % 60, n % 2 * 30),
    )
}

fn metric(body: &mut String, key: &str, label: &str, value: &str) {
    write!(
        body,
        r#"<div class="admin-report-metric"><dt>{label}</dt><dd data-catalog-metric="{key}">{value}</dd></div>"#
    )
    .expect("String");
}

pub(in crate::auth::audience_http) fn section(
    body: &mut String,
    days: i32,
    snapshot: Option<&ReadingCatalogueSnapshot>,
    with_time: bool,
) {
    body.push_str(r#"<section class="book-section-card" data-testid="flow-catalog-snapshot"><h2>Чтение в каталоге</h2>"#);
    if let Some(s) = snapshot {
        let at = time::OffsetDateTime::from_unix_timestamp(s.captured_at)
            .map(|t| {
                format!(
                    "{} {:02}:{:02}:{:02}",
                    t.date(),
                    t.hour(),
                    t.minute(),
                    t.second()
                )
            })
            .unwrap_or_else(|_| "—".into());
        write!(body, "<p>Снимок на {at} UTC · {days} дн.</p>").expect("String");
        let age = time::OffsetDateTime::now_utc()
            .unix_timestamp()
            .saturating_sub(s.captured_at);
        if s.pending || age > 60 {
            body.push_str("<p role=\"status\">Обновление продолжается; часть завершённых сессий или периодов может ещё не попасть в сводку.</p>");
        }
        body.push_str(r#"<dl class="audience-overview__metrics">"#);
        for (key, label, value) in [
            (
                "eligible",
                "Доступные книги (BASIC, general)",
                s.eligible_books,
            ),
            (
                "current",
                "С измерениями в текущем периоде",
                s.current_books,
            ),
            (
                "previous-only",
                "Только в предыдущем периоде",
                s.previous_only_books,
            ),
            (
                "unknown",
                "Без сохранённых измерений в обоих периодах",
                s.unknown_books,
            ),
        ] {
            metric(body, key, label, &count(value));
        }
        if with_time {
            for (key, label, value) in [
                ("visible", "Видимое время по закрытым сессиям", s.visible),
                ("active", "Оценка активности", s.active),
                (
                    "guest-visible",
                    "Из видимого времени у гостей",
                    s.guest_visible,
                ),
                ("ambiguous", "Без однозначной книги", s.ambiguous),
                (
                    "previous-time",
                    "Видимое время в предыдущем периоде",
                    s.previous_visible,
                ),
            ] {
                metric(body, key, label, &duration(value));
            }
        }
        body.push_str("</dl>");
        if s.eligible_books.is_none() || s.current_books.is_none() || s.unknown_books.is_none() {
            body.push_str(
                "<p>Часть итогов не рассчитана в допустимом бюджете. Прочерк не означает ноль.</p>",
            );
        }
    } else {
        body.push_str("<p role=\"status\">Готового снимка пока нет или он старше пяти минут. Отчёт не запускает пересчёт.</p>");
    }
    write!(
        body,
        r#"<p>Число книг относится ко всему доступному каталогу, независимо от фильтров. Суммарное время включает и другие разрешённые маршруты. День UTC относится к измерению, только после закрытия сессии. Отсутствие наблюдений не доказывает отсутствие читателей.</p>
        <p><a href="/odmen/audience/books?view=catalog&amp;days={days}">Весь каталог</a> ·
        <a href="/odmen/audience/books?view=catalog&amp;days={days}&amp;presence=current">С измерениями</a> ·
        <a href="/odmen/audience/books?view=catalog&amp;days={days}&amp;presence=previous">Только предыдущий период</a> ·
        <a href="/odmen/audience/books?view=catalog&amp;days={days}&amp;presence=unknown">Без измерений</a></p></section>"#
    )
    .expect("String");
}
