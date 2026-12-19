//! Read only keyed rollups. Current book visibility is checked on every
//! request, even when the period row predates a moderation decision.
use super::{ExposureError, PgFlowEngine, PgRow};
use crate::repositories::exposure::report::limits;
use sqlx::Row;

mod book;
pub use book::BookReadingReport;

#[derive(Clone, Copy, Debug)]
pub enum DurationView {
    Ranked { before: Option<(i64, i64)> },
    Catalog { after: i64 },
    Chapters { book: i64, after: i64 },
}

/// Filter current public metadata, never a historical reader identity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadingPresence {
    #[default]
    All,
    Current,
    PreviousOnly,
    Unknown,
}

impl ReadingPresence {
    fn code(self) -> i16 {
        match self {
            Self::All => 0,
            Self::Current => 1,
            Self::PreviousOnly => 2,
            Self::Unknown => 3,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DurationFilter {
    pub book_id: Option<i64>,
    pub owner_id: Option<i64>,
    pub search: Option<String>,
    pub genre: Option<String>,
    pub tag: Option<String>,
    pub presence: ReadingPresence,
    pub ascending: bool,
}

impl DurationFilter {
    pub fn valid(&self, view: DurationView) -> bool {
        let text = |value: &Option<String>, max: usize| {
            value.as_ref().is_none_or(|s| {
                !s.trim().is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control)
            })
        };
        self.book_id.is_none_or(|id| id > 0)
            && self.owner_id.is_none_or(|id| id > 0)
            && text(&self.search, 128)
            && text(&self.genre, 40)
            && text(&self.tag, 40)
            && match view {
                DurationView::Catalog { .. } => !self.ascending,
                DurationView::Ranked { .. } => {
                    matches!(
                        self.presence,
                        ReadingPresence::All | ReadingPresence::Current
                    )
                }
                DurationView::Chapters { .. } => *self == Self::default(),
            }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DurationCounts {
    pub visible: i64,
    pub active: i64,
    pub guest_visible: i64,
    pub ambiguous: i64,
    pub updated_at: i64,
}

pub struct DurationItem {
    pub id: i64,
    pub title: String,
    pub counts: Option<DurationCounts>,
    pub previous_visible: Option<i64>,
}

pub struct DurationReport {
    pub site: Option<DurationCounts>,
    pub unverified: i64,
    pub pending: bool,
    pub items: Vec<DurationItem>,
    pub more: bool,
}

fn counts(row: &PgRow) -> Result<Option<DurationCounts>, ExposureError> {
    let Some(visible) = row.try_get("visible")? else {
        return Ok(None);
    };
    Ok(Some(DurationCounts {
        visible,
        active: row.try_get("active")?,
        guest_visible: row.try_get("guest_visible")?,
        ambiguous: row.try_get("ambiguous")?,
        updated_at: row.try_get("updated_at")?,
    }))
}

impl PgFlowEngine {
    pub async fn duration_report(
        &self,
        days: i32,
        view: DurationView,
    ) -> Result<DurationReport, ExposureError> {
        self.filtered_duration_report(days, view, &DurationFilter::default())
            .await
    }

    pub async fn filtered_duration_report(
        &self,
        days: i32,
        view: DurationView,
        filter: &DurationFilter,
    ) -> Result<DurationReport, ExposureError> {
        let valid = match view {
            DurationView::Ranked { before } => before.is_none_or(|(time, id)| time > 0 && id > 0),
            DurationView::Catalog { after } => after >= 0,
            DurationView::Chapters { book, after } => book > 0 && after >= 0,
        };
        if !matches!(days, 1 | 7 | 30 | 90) || !valid || !filter.valid(view) {
            return Err(ExposureError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        limits(&mut tx).await?;
        // Bound cumulative SQL time even when the caller's HTTP future is
        // cancelled between statements. Do not start parallel PG workers or
        // inherit an oversized memory budget from unrelated online queries.
        sqlx::query(
            "SELECT set_config('transaction_timeout','850ms',true),
                    set_config('work_mem','2MB',true),
                    set_config('max_parallel_workers_per_gather','0',true)",
        )
        .execute(&mut *tx)
        .await?;
        let until: i64 = sqlx::query_scalar(
            "SELECT floor(extract(epoch FROM transaction_timestamp())/86400)::bigint+1",
        )
        .fetch_one(&mut *tx)
        .await?;
        let summary = sqlx::query(include_str!("quality/summary.sql"))
            .bind(until - i64::from(days))
            .bind(until)
            .fetch_one(&mut *tx)
            .await?;
        let period = i16::try_from(days).map_err(|_| ExposureError::Invalid)?;
        let query = match view {
            DurationView::Ranked { before } if *filter != DurationFilter::default() => {
                let (visible, book) = before.unwrap_or(if filter.ascending {
                    (0, 0)
                } else {
                    (i64::MAX, i64::MAX)
                });
                let template = if filter.ascending {
                    include_str!("quality/ranked_filtered_asc.sql")
                } else {
                    include_str!("quality/ranked_filtered.sql")
                };
                sqlx::query(template)
                    .bind(period)
                    .bind(until)
                    .bind(visible)
                    .bind(book)
                    .bind(filter.book_id)
                    .bind(filter.owner_id)
                    .bind(filter.search.as_deref())
                    .bind(filter.genre.as_deref())
                    .bind(filter.tag.as_deref())
            }
            DurationView::Ranked { before } => {
                let (visible, book) = before.unwrap_or((i64::MAX, i64::MAX));
                sqlx::query(include_str!("quality/ranked.sql"))
                    .bind(period)
                    .bind(until)
                    .bind(visible)
                    .bind(book)
            }
            DurationView::Catalog { after } if *filter != DurationFilter::default() => {
                sqlx::query(include_str!("quality/catalog_filtered.sql"))
                    .bind(period)
                    .bind(until)
                    .bind(after)
                    .bind(filter.book_id)
                    .bind(filter.owner_id)
                    .bind(filter.search.as_deref())
                    .bind(filter.genre.as_deref())
                    .bind(filter.tag.as_deref())
                    .bind(filter.presence.code())
            }
            DurationView::Catalog { after } => sqlx::query(include_str!("quality/catalog.sql"))
                .bind(period)
                .bind(until)
                .bind(after),
            DurationView::Chapters { book, after } => {
                sqlx::query(include_str!("quality/chapters.sql"))
                    .bind(i64::from(days))
                    .bind(until)
                    .bind(book)
                    .bind(after)
            }
        };
        let rows = query.fetch_all(&mut *tx).await?;
        tx.commit().await?;
        let more = rows.len() > 20;
        let mut items = Vec::with_capacity(20);
        for row in rows.iter().take(20) {
            items.push(DurationItem {
                id: row.try_get("id")?,
                title: row.try_get("title")?,
                counts: counts(row)?,
                previous_visible: row.try_get("previous_visible")?,
            });
        }
        Ok(DurationReport {
            site: counts(&summary)?,
            unverified: summary.try_get("unverified")?,
            pending: summary.try_get("pending")?,
            items,
            more,
        })
    }
}
