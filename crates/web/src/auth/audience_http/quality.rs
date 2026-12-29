//! Explicit, administrator-only comparison. Only the aggregate evidence
//! for up to four pages is reusable. The actual reader order stays live.
use super::{secure, AudienceState};
use crate::pages::{admin_shell::audience_layout, escape_html};
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
};
use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};
use tor_accounts::services::security::session_token_digest;
use tor_reading::repositories::audience::CompletionReturnReport;
use tor_recommendations::repositories::{
    exposure::{DurationReport, DurationView, HomeDiscoverySnapshot, PgExposure, PgFlowEngine},
    feedback::{Comparison, ReturnSample},
    PgRecommendations,
};

type Signals = BTreeMap<i64, [Option<ReturnSample>; 2]>;

struct Evidence {
    captured: Instant,
    ids: Vec<i64>,
    returns: CompletionReturnReport,
    exposure: Option<HomeDiscoverySnapshot>,
}

#[derive(Clone, Default)]
pub(super) struct Cache(Arc<Mutex<VecDeque<Arc<Evidence>>>>);

impl Cache {
    fn get(&self, days: i32, ids: &[i64]) -> Option<Arc<Evidence>> {
        let pages = self.0.lock().ok()?;
        pages
            .iter()
            .find(|p| {
                p.returns.days == days
                    && p.ids == ids
                    && p.captured.elapsed() < Duration::from_secs(60)
            })
            .cloned()
    }

    fn put(&self, page: Arc<Evidence>) {
        if let Ok(mut pages) = self.0.lock() {
            pages.truncate(3);
            pages.push_front(page);
        }
    }
}

async fn evidence(state: &AudienceState, days: i32, ids: Vec<i64>) -> Option<Arc<Evidence>> {
    if let Some(page) = state.quality.get(days, &ids) {
        return Some(page);
    }
    // C owns its indexed mature cohorts and proof validation. Never read
    // raw FLOW frames, compute global cohorts or store actor identifiers.
    let captured = Instant::now();
    let returns = state
        .store
        .same_book_completion_returns(days, &ids)
        .await
        .ok()?;
    let pool = state.accounts.pool().clone();
    let store = crate::flow_exposure::configured_read_store(PgExposure::new(pool));
    let exposure = store.home_discovery_snapshot(&ids).await.ok();
    let page = Arc::new(Evidence {
        captured,
        ids,
        returns,
        exposure,
    });
    state.quality.put(page.clone());
    Some(page)
}

fn signals(report: &CompletionReturnReport) -> Signals {
    let mut result = Signals::new();
    for row in &report.cohorts {
        let horizon = match row.horizon {
            7 => 0,
            30 => 1,
            _ => continue,
        };
        result.entry(row.book_id).or_default()[horizon] = row.counts.map(|c| ReturnSample {
            eligible: c.enrolled_pairs,
            returned: c.returned_pairs,
        });
    }
    result
}

// Recheck the live actor immediately before personalizing. No user ID
// comes from the request or the shared aggregate cache.
async fn preview(
    state: &AudienceState,
    headers: &HeaderMap,
    snapshot: &HomeDiscoverySnapshot,
    samples: &Signals,
) -> Option<Vec<Comparison>> {
    let digest = session_token_digest(&state.cookies.session_token(headers)?);
    let actor = state.accounts.session_actor(&digest).await.ok()??;
    if !actor.administrator {
        return None;
    }
    PgRecommendations::new(state.accounts.pool().clone())
        .compare_discovery(actor.actor.user_id.get(), &digest, snapshot, samples)
        .await
        .ok()
}

pub(super) async fn page(
    state: &AudienceState,
    headers: &HeaderMap,
    days: i32,
    after: i64,
    deadline: Instant,
) -> Response {
    if after < 0 || !matches!(days, 1 | 7 | 30 | 90) {
        return secure(StatusCode::BAD_REQUEST);
    }
    let store = PgFlowEngine::new(state.accounts.pool().clone());
    let request = store.duration_report(days, DurationView::Catalog { after });
    let Ok(Ok(report)) = timeout_at(deadline, request).await else {
        return secure(StatusCode::SERVICE_UNAVAILABLE);
    };
    let ids = report.items.iter().map(|row| row.id).collect::<Vec<_>>();
    let page = if ids.is_empty() {
        None
    } else {
        timeout_at(deadline, evidence(state, days, ids))
            .await
            .ok()
            .flatten()
    };
    let samples = page
        .as_ref()
        .map(|p| signals(&p.returns))
        .unwrap_or_default();
    let exposure = page.as_ref().and_then(|p| p.exposure.as_ref());
    let comparison = if let Some(snapshot) = exposure.filter(|s| s.healthy) {
        timeout_at(deadline, preview(state, headers, snapshot, &samples))
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let status = if page.is_some() || report.items.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let body = render(
        days,
        &report,
        page.as_deref(),
        &samples,
        comparison.as_deref(),
    );
    secure((
        status,
        audience_layout("Возвраты к книгам", "Проверка рекомендаций", &body),
    ))
}

fn sample(value: Option<ReturnSample>) -> String {
    match value {
        Some(s) if s.eligible >= 20 => format!("{} из {}", s.returned, s.eligible),
        Some(_) => "Малая выборка".into(),
        None => "—".into(),
    }
}

fn render(
    days: i32,
    report: &DurationReport,
    page: Option<&Evidence>,
    samples: &Signals,
    comparison: Option<&[Comparison]>,
) -> String {
    let mut out = format!(
        r#"<section class="section"><div class="container audience-books-width">
        <h1>Возвраты к книгам</h1>{}<nav aria-label="Длина периода набора">"#,
        crate::flow_navigation::links(days)
    );
    for period in [1, 7, 30, 90] {
        write!(
            out,
            r#"<a class="button button--quiet" href="?view=quality&amp;days={period}">{period} дн.</a> "#
        )
        .expect("String");
    }
    out.push_str("</nav><p>Для каждой книги считаем аккаунты с первым сохранённым подтверждённым завершением главы. Числитель показывает, сколько из них завершили другую главу той же книги ровно через 7 или 30 дней. Даты в UTC. Для каждого срока берём свою группу с полным временем наблюдения. Гости не входят.</p>");
    if let Some(page) = page {
        for row in page.returns.cohorts.iter().take(2) {
            write!(
                out,
                "<p>D{} · набор с {} до {} без последнего дня.</p>",
                row.horizon,
                escape_html(&row.from_day),
                escape_html(&row.until_day)
            )
            .expect("String");
        }
    } else if !report.items.is_empty() {
        out.push_str(r#"<p role="alert">Данные о возвратах временно недоступны.</p>"#);
    }
    out.push_str("<h2>Проверка рекомендаций</h2><p>Только для ваших интересов и книг этой страницы. Сравниваем места до и после поправки на возвраты среди максимум 12 подходящих книг с малым числом показов на главной. При равной релевантности проверяем соседние позиции. Для перестановки нужны минимум 20 аккаунтов в каждой группе и перевес от 10 процентных пунктов на обоих сроках. Порядок на сайте сохраняется.</p>");
    if comparison.is_none() {
        out.push_str("<p>Нет доступного снимка для сравнения.</p>");
    } else if comparison.is_some_and(|rows| rows.is_empty()) {
        out.push_str("<p>Для вашего профиля подходящих книг на этой странице нет.</p>");
    }
    out.push_str(r#"<p>Прочерк означает отсутствие подтверждённых данных или места в выборке. Показы карточек на главной без рекламных размещений за последние 24 закрытых часа при достаточном охвате. Снимок хранится до минуты.</p><div class="admin-table-scroll" role="region" aria-label="Возвраты к книгам" tabindex="0"><table data-testid="flow-quality"><thead><tr><th>Книга</th><th>D7</th><th>D30</th><th>Показы</th><th>Базовое место → пробное</th></tr></thead><tbody>"#);
    for row in &report.items {
        let id = row.id;
        let [d7, d30] = samples.get(&id).copied().unwrap_or_default();
        let rank = comparison
            .and_then(|rows| rows.iter().find(|r| r.book_id == id))
            .map_or_else(|| "—".into(), |r| format!("{} → {}", r.baseline, r.shadow));
        let views = page
            .and_then(|p| p.exposure.as_ref())
            .filter(|s| s.healthy)
            .and_then(|s| s.rows.iter().find(|r| r.book_id == id))
            .and_then(|r| r.observed_views)
            .map_or_else(|| "—".into(), |n| n.to_string());
        write!(
            out,
            r#"<tr><th scope="row"><a href="?view=chapters&amp;days={days}&amp;book_id={id}">{}</a></th><td>{}</td><td>{}</td><td>{views}</td><td>{rank}</td></tr>"#,
            escape_html(&row.title),
            sample(d7),
            sample(d30)
        )
        .expect("String");
    }
    out.push_str("</tbody></table></div>");
    if report.more
        && let Some(last) = report.items.last()
    {
        write!(
            out,
            r#"<a rel="next" href="?view=quality&amp;days={days}&amp;after_id={}">Следующие 20</a>"#,
            last.id
        )
        .expect("String");
    }
    out.push_str("</div></section>");
    out
}
