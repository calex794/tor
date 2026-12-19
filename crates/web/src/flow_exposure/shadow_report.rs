//! Optional bounded operator diagnostic. The legacy report is never replaced.
use super::Runtime;
use std::fmt::Write as _;
use tokio::time::{timeout_at, Instant};
use tor_recommendations::{
    domain::exposure::{ExposureFilter, ExposureReport},
    repositories::exposure::ShadowCohortSummary,
};

pub(super) struct Panel {
    bucket: i64,
    books: usize,
    evidence: Option<ShadowCohortSummary>,
}

pub(super) async fn load(
    state: &Runtime,
    filter: &ExposureFilter,
    report: &ExposureReport,
    deadline: Instant,
) -> Option<Panel> {
    // All placement types for precisely the books on the current report page.
    if filter.campaign.is_some() || filter.surface.is_some() || filter.editorial.is_some() {
        return None;
    }
    let source = state.compact.as_ref()?.store();
    let ids: Vec<_> = report.rows.iter().map(|row| row.id).collect();
    if ids.is_empty() {
        return None;
    }
    let bucket = shadow_bucket(report.until_epoch, report.checked_at_epoch)?;
    let evidence = timeout_at(deadline, source.cohort_closed_hour(bucket, &ids))
        .await
        .ok()
        .and_then(Result::ok);
    Some(Panel {
        bucket,
        books: ids.len(),
        evidence,
    })
}

fn shadow_bucket(report_until: i64, checked_at: i64) -> Option<i64> {
    const HOUR: i64 = 3600;
    // The main report's rounded second can be slightly ahead of DB clock.
    // Wait the 15-minute TTL, 30-second grace and one rounding-safe second.
    let compact_until = checked_at
        .checked_sub(931)?
        .div_euclid(HOUR)
        .checked_mul(HOUR)?;
    let bucket = report_until.min(compact_until).checked_sub(HOUR)?;
    (bucket >= 0 && bucket % HOUR == 0)
        .then_some(bucket)?
        .checked_mul(1000)
}

impl Panel {
    pub(super) fn render(&self, out: &mut String) {
        write!(
            out,
            r#"<section class="book-section-card" data-testid="flow-shadow-comparison"><h2>Проверка нового сборщика</h2><p>Один завершённый UTC-час с {} Unix UTC, книг на текущей странице: {}. Не итог сайта и не замена основного отчёта.</p>"#,
            self.bucket / 1000,
            self.books
        )
        .expect("String");
        match self.evidence {
            None => out.push_str("<p>Данные сверки недоступны; нули не подставляются.</p>"),
            Some(evidence) => {
                if !evidence.settled {
                    out.push_str("<p>Обработка часа ещё не завершена.</p>");
                }
                write!(
                    out,
                    "<p>Старых зарегистрированных карточек: {}. Завершённых новых: {}; сопоставлено в том же часе: {}; без окончательных данных старого сборщика: {}; в другом часе: {}.</p>",
                    evidence.legacy_opportunities,
                    evidence.selected,
                    evidence.matched,
                    evidence.missing,
                    evidence.boundary
                )
                .expect("String");
                if evidence.matched == 0 {
                    out.push_str("<p>Нет сопоставленных карточек; совпадение не доказано.</p>");
                } else {
                    write!(
                        out,
                        "<p>Карточек с различием хотя бы одного признака: {}. Только среди сопоставленных: DOM {} / {}, показы {} / {}, переходы {} / {} (старый / новый).</p>",
                        evidence.mismatched,
                        evidence.legacy_rendered,
                        evidence.compact_rendered,
                        evidence.legacy_views,
                        evidence.compact_views,
                        evidence.legacy_clicks,
                        evidence.compact_clicks
                    )
                    .expect("String");
                }
            }
        }
        out.push_str("<p>Совпадение выборки не доказывает полноту браузерных сигналов или всего трафика. Повторные запросы имеют разные метрики и не сравниваются как равные.</p></section>");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_latest_safe_hour_for_closed_and_calendar_reports() {
        let until = 18 * 3600;
        let preceding = 16 * 3_600_000;
        let just_closed = 17 * 3_600_000;
        assert_eq!(shadow_bucket(until, until + 900), Some(preceding));
        assert_eq!(shadow_bucket(until, until + 930), Some(preceding));
        assert_eq!(shadow_bucket(until, until + 931), Some(just_closed));
        assert_eq!(shadow_bucket(24 * 3600, until + 931), Some(just_closed));
        assert_eq!(shadow_bucket(17 * 3600, until + 931), Some(preceding));
        assert_eq!(shadow_bucket(i64::MAX, i64::MIN), None);
    }
}
