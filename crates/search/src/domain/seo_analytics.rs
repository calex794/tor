//! Provider-reported search aggregates, never visits, identities or reading attribution.
use super::seo_urls::{CatalogTopic, TrustedSeoOrigin};
use serde::{Deserialize, Serialize};

pub const MAX_PAGES: usize = 50_000;
pub const MAX_COUNT: u64 = 1_000_000_000_000;
pub const MAX_INSPECTION_SAMPLE: u32 = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InspectionVerdict {
    IndexedCanonical,
    AlternateCanonical,
    ExcludedOrError,
    Unknown,
}

/// Separate scopes: a whole Yandex host count and a deliberately bounded
/// Google sample. Neither can replace chapter-sitemap coverage.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case", deny_unknown_fields)]
pub enum IndexObservation {
    YandexHost {
        provider_day: String,
        in_search: u64,
    },
    GoogleSample {
        generation: i64,
        revision: i64,
        selected: u32,
        indexed: u32,
        alternate: u32,
        excluded: u32,
        unknown: u32,
        skipped: u32,
    },
}

impl IndexObservation {
    pub fn valid(&self, provider: Provider, from: &str, until: &str) -> bool {
        if !valid_day(from) || !valid_day(until) || from > until {
            return false;
        }
        match self {
            Self::YandexHost {
                provider_day,
                in_search,
            } => {
                provider == Provider::Yandex
                    && valid_day(provider_day)
                    && (from..=until).contains(&provider_day.as_str())
                    && *in_search <= MAX_COUNT
            }
            Self::GoogleSample {
                generation,
                revision,
                selected,
                indexed,
                alternate,
                excluded,
                unknown,
                skipped,
            } => {
                provider == Provider::Google
                    && *generation > 0
                    && *revision >= 0
                    && (1..=MAX_INSPECTION_SAMPLE).contains(selected)
                    && skipped < selected
                    && [indexed, alternate, excluded, unknown, skipped]
                        .into_iter()
                        .map(|n| u64::from(*n))
                        .sum::<u64>()
                        == u64::from(*selected)
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct IndexClaim {
    pub source: Source,
    pub day: String,
    pub from: String,
}

#[derive(Clone, Debug)]
pub struct IndexRecord {
    pub origin: String,
    pub day: String,
    pub measured: String,
    pub age_seconds: i64,
    pub state: String,
    pub last_error: Option<String>,
    pub observation: Option<IndexObservation>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Google,
    Yandex,
}
impl Provider {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "google" => Some(Self::Google),
            "yandex" => Some(Self::Yandex),
            _ => None,
        }
    }
    pub const fn key(self) -> &'static str {
        match self {
            Self::Google => "google",
            Self::Yandex => "yandex",
        }
    }
    pub fn calendar(self) -> &'static str {
        match self {
            Self::Google => "America/Los_Angeles",
            Self::Yandex => "provider_date",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SeoAnalyticsError {
    Invalid,
    Unavailable,
    Unauthorized,
    RateLimited,
    Stale,
    InvalidResponse,
}
impl SeoAnalyticsError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::Unavailable => "unavailable",
            Self::Unauthorized => "authorization",
            Self::RateLimited => "rate_limited",
            Self::Stale => "stale",
            Self::InvalidResponse => "invalid_response",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    pub clicks: u64,
    pub impressions: u64,
    pub position: Option<f64>,
}
impl Metrics {
    pub fn valid(&self) -> bool {
        self.clicks <= self.impressions
            && self.impressions <= MAX_COUNT
            && self
                .position
                .is_none_or(|p| p.is_finite() && (0.0..=1e9).contains(&p))
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageMetrics {
    pub path: String,
    pub metrics: Metrics,
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub totals: Option<Metrics>,
    pub pages: Vec<PageMetrics>,
    pub provider_rows: u64,
    pub omitted_rows: u64,
    pub limit_reached: bool,
}
impl Snapshot {
    pub fn validate(&self, origin: &str) -> Result<(), SeoAnalyticsError> {
        let page_count =
            u64::try_from(self.pages.len()).map_err(|_| SeoAnalyticsError::InvalidResponse)?;
        if self.pages.len() > MAX_PAGES
            || self.totals.as_ref().is_some_and(|m| !m.valid())
            || self.provider_rows > MAX_PAGES as u64
            || self.omitted_rows > self.provider_rows
            || page_count > self.provider_rows - self.omitted_rows
        {
            return Err(SeoAnalyticsError::InvalidResponse);
        }
        let mut seen = std::collections::BTreeSet::new();
        for page in &self.pages {
            if !page.metrics.valid()
                || canonical_path(origin, &format!("{origin}{}", page.path)).as_deref()
                    != Some(page.path.as_str())
                || !seen.insert(&page.path)
            {
                return Err(SeoAnalyticsError::InvalidResponse);
            }
        }
        Ok(())
    }
    pub fn available(&self) -> bool {
        self.totals.is_some() || !self.pages.is_empty()
    }
}
#[derive(Clone, Debug)]
pub struct SourceKey {
    pub provider: Provider,
    pub property: String,
    pub origin: String,
}
impl SourceKey {
    pub fn validate(&self) -> Result<(), SeoAnalyticsError> {
        if TrustedSeoOrigin::from_config(&self.origin).is_none() || self.origin.ends_with('/') {
            return Err(SeoAnalyticsError::Invalid);
        }
        let host = &self.origin[8..];
        let valid = match self.provider {
            Provider::Google => {
                self.property == format!("{}/", self.origin)
                    || self.property == format!("sc-domain:{host}")
            }
            // Store the explicit verified host identifier, not a caller-controlled URL.
            Provider::Yandex => self.property == format!("https:{host}:443"),
        };
        if !valid {
            return Err(SeoAnalyticsError::Invalid);
        }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct Source {
    pub id: i64,
    pub key: SourceKey,
}
#[derive(Clone, Debug)]
pub struct Job {
    pub id: i64,
    pub epoch: i64,
    pub source: Source,
    pub day: String,
}
#[derive(Clone, Debug)]
pub struct SourceStatus {
    pub source: Source,
    pub last_success: Option<String>,
    pub last_error: Option<String>,
    pub pending: i64,
    pub running: i64,
}
#[derive(Clone, Debug)]
pub struct PeriodTotals {
    pub from: String,
    pub until: String,
    pub measured_days: i64,
    pub total_days: i64,
    pub clicks: Option<i64>,
    pub impressions: Option<i64>,
    pub position: Option<f64>,
    pub limited_days: i64,
    pub omitted_rows: i64,
}
#[derive(Clone, Debug)]
pub struct ReportPage {
    pub path: String,
    pub title: String,
    pub clicks: i64,
    pub impressions: i64,
    pub position: Option<f64>,
    pub measured_days: i64,
}
#[derive(Clone, Debug)]
pub struct SeoReport {
    pub days: i32,
    pub provider: Provider,
    pub sources: Vec<SourceStatus>,
    pub current: PeriodTotals,
    pub previous: PeriodTotals,
    pub pages: Vec<ReportPage>,
    pub next: Option<String>,
    pub measured_at: String,
}
/// Accept only canonical, same-origin public route shapes. Single public
/// taxonomy identities are the only parameterized route shape. The store
/// independently checks live publication before persisting a topic.
pub fn canonical_path(origin: &str, url: &str) -> Option<String> {
    if TrustedSeoOrigin::from_config(origin).is_none() || origin.ends_with('/') {
        return None;
    }
    let path = url.strip_prefix(origin)?;
    if matches!(path, "/" | "/catalog") {
        return Some(path.into());
    }
    if CatalogTopic::from_exact_path(path).is_some() {
        return Some(path.to_owned());
    }
    let tail = path
        .strip_prefix("/books/")
        .or_else(|| path.strip_prefix("/reader/"))?;
    if tail.is_empty() || tail.starts_with('0') || !tail.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i64 = tail.parse().ok()?;
    (n > 0).then(|| path.to_owned())
}
pub fn valid_day(day: &str) -> bool {
    let b = day.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return false;
    }
    let year: u32 = day[..4].parse().unwrap_or(0);
    let month: usize = day[5..7].parse().unwrap_or(0);
    let date: u32 = day[8..].parse().unwrap_or(0);
    if !(2000..=2100).contains(&year) || !(1..=12).contains(&month) {
        return false;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    date > 0 && date <= days[month - 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_and_error_codes_are_const_and_stable() {
        const PROVIDERS: [&str; 2] = [Provider::Google.key(), Provider::Yandex.key()];
        const ERRORS: [&str; 6] = [
            SeoAnalyticsError::Invalid.code(),
            SeoAnalyticsError::Unavailable.code(),
            SeoAnalyticsError::Unauthorized.code(),
            SeoAnalyticsError::RateLimited.code(),
            SeoAnalyticsError::Stale.code(),
            SeoAnalyticsError::InvalidResponse.code(),
        ];
        assert_eq!(PROVIDERS, ["google", "yandex"]);
        assert_eq!(
            ERRORS,
            [
                "invalid",
                "unavailable",
                "authorization",
                "rate_limited",
                "stale",
                "invalid_response"
            ]
        );
    }
}
