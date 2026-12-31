//! Exact adjacent-period comparison; never compare incomplete buckets as totals.
use super::{date, History, DAY};
use std::fmt::Write;

#[derive(Default)]
struct Totals {
    requests: u64,
    external: u64,
    blocked: u64,
    errors: u64,
    peak: u64,
}

fn complete(history: &History, start: u64, end: u64, seconds: u64) -> Option<Totals> {
    let expected = end.checked_sub(start)? / seconds;
    if expected == 0 || !(end - start).is_multiple_of(seconds) {
        return None;
    }
    let mut total = Totals::default();
    let mut seen = 0;
    for (_, day) in history.days.range(start..end) {
        if day.partial || !day.matched {
            return None;
        }
        seen += 1;
        total.requests = total.requests.checked_add(day.requests)?;
        total.external = total.external.checked_add(day.external)?;
        total.blocked = total.blocked.checked_add(day.blocked)?;
        total.errors = total.errors.checked_add(day.http_5xx)?;
        total.peak = total.peak.max(day.peak_rpm);
    }
    (seen == expected).then_some(total)
}

fn change(current: u64, prior: u64) -> String {
    if prior == 0 {
        if current == 0 {
            "0%".into()
        } else {
            "Рост с нуля".into()
        }
    } else {
        format!("{:+.1}%", (current as f64 / prior as f64 - 1.0) * 100.0)
    }
}

pub(super) fn render(history: &History, start: u64, end: u64, seconds: u64) -> String {
    let Some(prior_start) = start.checked_sub(end - start) else {
        return unavailable();
    };
    let Some(current) = complete(history, start, end, seconds) else {
        return unavailable();
    };
    let Some(prior) = complete(history, prior_start, start, seconds) else {
        return unavailable();
    };
    let mut out = format!(
        "<section class=\"book-section-card\"><h2>Сравнение с предыдущим равным периодом</h2><p>{} — {} UTC / {} — {} UTC. Все интервалы сохранены и не помечены неполными. Совпадение наблюдаемых агрегатов не доказывает полноту журналов.</p><table><thead><tr><th>Показатель</th><th>Выбранный</th><th>Предыдущий</th><th>Изменение</th></tr></thead><tbody>",
        date(start), date(end), date(prior_start), date(start)
    );
    for (label, a, b) in [
        ("Все запросы", current.requests, prior.requests),
        ("Внешние запросы", current.external, prior.external),
        ("Отсечено EDGE", current.blocked, prior.blocked),
        ("Ответы 5xx", current.errors, prior.errors),
        ("Пиковый RPM", current.peak, prior.peak),
    ] {
        let _ = write!(
            out,
            "<tr><th scope=\"row\">{label}</th><td>{a}</td><td>{b}</td><td>{}</td></tr>",
            change(a, b)
        );
    }
    out.push_str("</tbody></table>");
    if seconds == DAY && end - start == DAY {
        out.push_str(&baseline(
            history,
            start,
            current.external,
            current.blocked,
            current.errors,
        ));
    }
    out.push_str("</section>");
    out
}

fn unavailable() -> String {
    "<section class=\"book-section-card\"><h2>Сравнение периодов</h2><p>Недоступно: недостаточно сопоставимых полных интервалов. Пропуски не подменяются нулями.</p></section>".into()
}

fn median(mut values: Vec<u64>) -> u64 {
    values.sort_unstable();
    values[values.len() / 2]
}

fn elevated(current: u64, median: u64, floor: u64) -> bool {
    current >= median.saturating_mul(3) && current.saturating_sub(median) >= floor
}

fn baseline(history: &History, start: u64, external: u64, blocked: u64, errors: u64) -> String {
    let rows = history
        .days
        .range(start.saturating_sub(14 * DAY)..start)
        .filter(|(_, row)| row.matched && !row.partial)
        .map(|(_, row)| row)
        .collect::<Vec<_>>();
    if rows.len() < 7 {
        return "<p>Для оценки отклонений требуется минимум семь полных предыдущих суток.</p>"
            .into();
    }
    let mut out = format!("<h3>Отклонения от медианы предыдущих суток ({}/14)</h3><p>Диагностические пороги: рост не менее 3 раз, с минимальным абсолютным приростом 50 внешних запросов, 20 отсечений или 5 ответов 5xx. Это не доказательство атаки и не основание для автоматического бана.</p>", rows.len());
    for (label, current, base, floor) in [
        (
            "Внешние запросы",
            external,
            median(rows.iter().map(|r| r.external).collect()),
            50,
        ),
        (
            "Отсечения EDGE",
            blocked,
            median(rows.iter().map(|r| r.blocked).collect()),
            20,
        ),
        (
            "Ответы 5xx",
            errors,
            median(rows.iter().map(|r| r.http_5xx).collect()),
            5,
        ),
    ] {
        if elevated(current, base, floor) {
            let _ = write!(
                out,
                "<p role=\"alert\">{label}: {current}, медиана {base}.</p>"
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentage_handles_zero_and_anomalies_need_absolute_growth() {
        assert_eq!(change(0, 0), "0%");
        assert_eq!(change(3, 0), "Рост с нуля");
        assert_eq!(change(50, 100), "-50.0%");
        assert!(!elevated(3, 1, 50));
        assert!(elevated(50, 0, 50));
        assert!(elevated(150, 50, 50));
        assert!(!elevated(149, 50, 50));
    }
}
