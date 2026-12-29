//! Bounded display-only SQLx interval evidence. Not database execution timing.
use std::fmt::Write;
use tor_observability::services::trace::{RequestTrace, SqlSpan, MAX_SQL_SPANS};

#[derive(Debug, Default, PartialEq, Eq)]
struct Timeline {
    intervals: Vec<(u64, u64)>,
    covered_us: u64,
    rejected: usize,
}

fn summarize(duration_us: u64, spans: &[SqlSpan]) -> Timeline {
    let mut timeline = Timeline {
        rejected: spans.len().saturating_sub(MAX_SQL_SPANS),
        ..Timeline::default()
    };
    for span in spans.iter().take(MAX_SQL_SPANS) {
        let Some(start) = span.completed_at_us.checked_sub(span.elapsed_us) else {
            timeline.rejected += 1;
            continue;
        };
        if span.completed_at_us > duration_us {
            timeline.rejected += 1;
            continue;
        }
        timeline.intervals.push((start, span.completed_at_us));
    }
    timeline.intervals.sort_unstable();
    let mut end = 0;
    for &(start, stop) in &timeline.intervals {
        timeline.covered_us += stop.saturating_sub(start.max(end));
        end = end.max(stop);
    }
    timeline
}

fn half_or_more(value: u64, total: u64) -> bool {
    total > 0 && value >= total.div_ceil(2)
}

pub(super) fn render(trace: &RequestTrace) -> String {
    let Some(sql) = &trace.sqlx else {
        return String::new();
    };
    let timeline = summarize(trace.duration_us, &sql.spans);
    let mut html = format!(
        "<h4>Временная шкала SQLx</h4><p>Покрытие HTTP наблюдаемыми интервалами без повторного учёта перекрытий: {:.2} мс из {:.2} мс. Это нижняя граница времени наблюдаемых клиентских операций, не время выполнения SQL внутри PostgreSQL.</p>",
        timeline.covered_us as f64 / 1000.0,
        trace.duration_us as f64 / 1000.0,
    );
    let scale = 1000.0 / trace.duration_us.max(1) as f64;
    if !timeline.intervals.is_empty() {
        html.push_str("<ol class=\"trace-timeline\" aria-label=\"Числовые SQLx-операции\">");
        for (start, end) in timeline.intervals {
            let elapsed = end - start;
            write!(
                html,
                "<li>Начало {:.2} мс; завершение {:.2} мс; длительность {:.2} мс.<svg class=\"trace-axis\" viewBox=\"0 0 1000 16\" preserveAspectRatio=\"none\" aria-hidden=\"true\"><rect class=\"trace-track\" width=\"1000\" height=\"16\"/><rect class=\"trace-interval\" x=\"{:.3}\" width=\"{:.3}\" height=\"16\"/></svg></li>",
                start as f64 / 1000.0,
                end as f64 / 1000.0,
                elapsed as f64 / 1000.0,
                start as f64 * scale,
                elapsed as f64 * scale,
            )
            .expect("write String");
        }
        html.push_str("</ol>");
    }
    if timeline.rejected > 0 {
        write!(
            html,
            "<p>Не удалось поместить на шкалу {} операций: границы не согласованы с HTTP или превышен лимит записи.</p>",
            timeline.rejected,
        )
        .expect("write String");
    }
    if sql.uncaptured_spans > 0 {
        html.push_str("<p>Часть операций не вошла в подробную запись; покрытие не является полной оценкой.</p>");
    }
    if half_or_more(timeline.covered_us, trace.duration_us) {
        html.push_str("<p><strong>Возможное узкое место:</strong> измеренные интервалы SQLx покрывают не менее половины HTTP. В них могут входить ожидание пула и сети, а не только выполнение запросов.</p>");
    } else if half_or_more(sql.observed_elapsed_us, trace.duration_us) {
        html.push_str("<p>Сумма длительностей SQLx велика, но покрытие по шкале не подтверждает, что SQLx заняла половину HTTP: возможны перекрытия или неполные измерения.</p>");
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: u64, end: u64) -> SqlSpan {
        SqlSpan {
            completed_at_us: end,
            elapsed_us: end - start,
        }
    }

    #[test]
    fn unsorted_overlapping_spans_are_counted_once() {
        let timeline = summarize(
            100,
            &[span(60, 80), span(10, 40), span(20, 50), span(45, 70)],
        );
        assert_eq!(
            timeline.intervals,
            vec![(10, 40), (20, 50), (45, 70), (60, 80)]
        );
        assert_eq!(timeline.covered_us, 70);
        assert_eq!(timeline.rejected, 0);
    }

    #[test]
    fn gaps_remain_gaps_and_empty_is_not_synthetic_work() {
        assert_eq!(summarize(100, &[span(0, 20), span(40, 50)]).covered_us, 30);
        assert_eq!(summarize(100, &[]), Timeline::default());
        assert_eq!(summarize(0, &[span(0, 0)]).covered_us, 0);
        assert!(!half_or_more(0, 0));
        assert!(!half_or_more(49, 99));
        assert!(half_or_more(50, 99));
    }

    #[test]
    fn invalid_or_out_of_root_intervals_are_not_clipped_into_evidence() {
        let timeline = summarize(
            100,
            &[
                SqlSpan {
                    completed_at_us: 4,
                    elapsed_us: 5,
                },
                span(80, 120),
                span(10, 25),
            ],
        );
        assert_eq!(timeline.covered_us, 15);
        assert_eq!(timeline.rejected, 2);
    }

    #[test]
    fn bounded_intervals_and_large_values_are_safe() {
        let spans = vec![span(0, u64::MAX); MAX_SQL_SPANS + 1];
        let timeline = summarize(u64::MAX, &spans);
        assert_eq!(timeline.intervals.len(), MAX_SQL_SPANS);
        assert_eq!(timeline.covered_us, u64::MAX);
        assert_eq!(timeline.rejected, 1);
    }
}
