//! Presentation of existing owner-scoped facts, with explicit missing values.
use crate::pages::escape_html;
use std::collections::HashMap;
use time::{macros::format_description, Date, OffsetDateTime};
use tor_books::repositories::postgres::book_delayed_schedule::OwnerBookCardFacts;
use tor_commerce::repositories::creator_finance::OwnerCardIncome;
use tor_reading::repositories::book_stats::{OwnerCardReading, RatingStat};

#[derive(Default)]
pub(crate) struct OwnerCardMetrics {
    pub(crate) facts: HashMap<i64, OwnerBookCardFacts>,
    pub(crate) reading: HashMap<i64, OwnerCardReading>,
    pub(crate) income: HashMap<i64, OwnerCardIncome>,
}

const BOOK: &str =
    r#"<path d="M12 5v15M3 4c4 0 7 1 9 3 2-2 5-3 9-3v14c-4 0-7 1-9 3-2-2-5-3-9-3z"/>"#;
const LOCK: &str =
    r#"<rect x="5" y="10" width="14" height="11" rx="2"/><path d="M8 10V7a4 4 0 0 1 8 0v3"/>"#;
const STAR: &str =
    r#"<path d="m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-2.9-5.6 2.9 1.1-6.2L3 9.6l6.2-.9z"/>"#;
const THANKS: &str = r#"<path d="M7 21H3V10h4m0 11h10a3 3 0 0 0 3-2.5l1-6A2 2 0 0 0 19 10h-5V5c0-2-2-3-3-1L7 10z"/>"#;
const QUALITY: &str =
    r#"<path d="m12 3 2.5 6.5L21 12l-6.5 2.5L12 21l-2.5-6.5L3 12l6.5-2.5zM20 2v4m-2-2h4"/>"#;

fn metric(kind: &str, icon: &str, title: &str, value: &str) -> String {
    let title = escape_html(title);
    let value = escape_html(value);
    format!(
        r#"<span class="owner-metric {kind}" title="{title}" aria-label="{title}: {value}"><svg aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">{icon}</svg>{value}</span>"#
    )
}

pub(super) fn chapter_counts(total: i64, paid: i64) -> String {
    metric(
        "owner-metric-chapters",
        BOOK,
        "Главы",
        &format!("{total} глав"),
    ) + &metric(
        "owner-metric-paid",
        LOCK,
        "Платные главы",
        &paid.to_string(),
    )
}

fn rating(value: Option<RatingStat>) -> String {
    let Some(value) = value else {
        return "—".into();
    };
    if value.average().is_none() {
        return "—".into();
    }
    let Some(tenths) = value
        .sum
        .checked_mul(10)
        .and_then(|sum| sum.checked_add(value.votes / 2))
        .map(|sum| sum / value.votes)
    else {
        return "—".into();
    };
    format!("{},{} ({})", tenths / 10, tenths % 10, value.votes)
}

pub(super) fn reading_metrics(reading: Option<&OwnerCardReading>) -> String {
    let work = rating(reading.map(|v| v.work));
    let thanks = reading.map_or_else(|| "—".into(), |v| v.thanks.to_string());
    let quality = rating(reading.map(|v| v.translation));
    metric(
        "owner-metric-rating",
        STAR,
        "Оценка произведения (голоса)",
        &work,
    ) + &metric(
        "owner-metric-thanks",
        THANKS,
        "Благодарности главам",
        &thanks,
    ) + &metric(
        "owner-metric-quality",
        QUALITY,
        "Оценка качества перевода (голоса)",
        &quality,
    )
}

pub(super) fn bottom_metrics(
    reading: Option<&OwnerCardReading>,
    income: Option<&OwnerCardIncome>,
    show_income: bool,
) -> String {
    let views = reading.map_or_else(|| "—".into(), |v| v.opens_today.to_string());
    let today = income.map_or_else(|| "—".into(), |v| crate::pc_amount::amount(v.today_minor));
    let month = income.map_or_else(|| "—".into(), |v| crate::pc_amount::amount(v.month_minor));
    let views_html = format!(
        r#"<span class="owner-book-daily-views" title="За текущие сутки UTC: зафиксированные открытия глав, не уникальные читатели">Просм./день: {views}</span>"#
    );
    if !show_income {
        return views_html;
    }
    views_html
        + &format!(
            r#"<span class="owner-book-income" title="Ваши начисления за продажи глав за календарные сутки и месяц UTC, за вычетом возвратов и обменов по этим продажам; не остаток кошелька и не доступно к выплате">Доход: {today} PC/день · {month} PC/мес.</span>"#
        )
}

pub(super) fn relative_update(date: Option<&str>) -> String {
    relative_update_at(date, OffsetDateTime::now_utc().date())
}

fn relative_update_at(date: Option<&str>, today: Date) -> String {
    let Some(raw) = date else {
        return String::new();
    };
    let Ok(day) = Date::parse(raw, format_description!("[day].[month].[year]")) else {
        return String::new();
    };
    let days = (today - day).whole_days();
    let label = match days {
        0 => "сегодня".into(),
        1 => "вчера".into(),
        2.. => format!("{days} дн. назад"),
        _ => return String::new(),
    };
    format!(
        r#"<span class="owner-book-date" title="Последний первый выпуск главы (UTC): {}">Обновление: {label}</span>"#,
        escape_html(raw)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn actual_ratings_and_unknown_values_are_distinct() {
        let v = OwnerCardReading {
            opens_today: 4,
            thanks: 57,
            work: RatingStat { sum: 18, votes: 5 },
            translation: RatingStat { sum: 19, votes: 4 },
        };
        let html = reading_metrics(Some(&v));
        assert!(html.contains("3,6 (5)"));
        assert!(html.contains("4,8 (4)"));
        assert!(html.contains("57"));
        assert!(!html.contains("owner-metric-volume"));
        assert!(reading_metrics(None).contains("—"));
        let income = OwnerCardIncome {
            today_minor: 0,
            month_minor: 19_700,
        };
        let bottom = bottom_metrics(Some(&v), Some(&income), true);
        assert!(bottom.contains("Просм./день: 4"));
        assert!(bottom.contains("0 PC/день · 197 PC/мес."));
        assert!(bottom_metrics(None, None, true).contains("— PC/день"));
    }

    #[test]
    fn relative_update_uses_real_release_date() {
        let today = date!(2027 - 01 - 02);
        assert!(relative_update_at(Some("01.01.2027"), today).contains("вчера"));
        assert!(relative_update_at(Some("02.01.2027"), today).contains("сегодня"));
        assert!(relative_update_at(Some("31.12.2026"), today).contains("2 дн. назад"));
        assert!(relative_update_at(Some("03.01.2027"), today).is_empty());
        assert!(relative_update_at(None, today).is_empty());
    }
}
