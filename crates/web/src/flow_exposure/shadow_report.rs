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
    // One extra closed hour avoids claiming that the 30s receipt grace elapsed
    // merely because the existing report's 15-minute TTL boundary elapsed.
    let bucket = report
        .until_epoch
        .checked_mul(1000)?
        .checked_sub(7_200_000)?;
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
