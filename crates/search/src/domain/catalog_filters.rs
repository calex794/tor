//! Bounded native catalogue filter contract; all choices remain SQL parameters.
use super::{normalize_genre, normalize_language, SearchError};
use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CatalogExtras {
    pub genres_all: Vec<String>,
    pub genres_exclude: Vec<String>,
    pub tags_all: Vec<String>,
    pub tags_exclude: Vec<String>,
    pub fandoms_all: Vec<String>,
    pub fandoms_exclude: Vec<String>,
    pub original_language: Option<String>,
    pub translator: Option<String>,
    pub age: Option<String>,
    pub payment: Option<String>,
    pub library: Option<String>,
    pub chapters_min: Option<i64>,
    pub chapters_max: Option<i64>,
    pub price_min: Option<i64>,
    pub price_max: Option<i64>,
    pub status: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CatalogViewer {
    pub authenticated: bool,
    pub adult: bool,
    pub pro_adult: bool,
}

impl CatalogViewer {
    pub fn allows(&self, filters: &CatalogExtras) -> bool {
        (filters.library.is_none() || self.authenticated)
            && match filters.age.as_deref() {
                None | Some("basic") => true,
                Some("adult") => self.adult,
                Some("pro_adult") => self.pro_adult,
                _ => false,
            }
    }
}

fn set_one<T>(slot: &mut Option<T>, value: T) -> Result<(), SearchError> {
    if slot.is_some() {
        return Err(SearchError::Invalid);
    }
    *slot = Some(value);
    Ok(())
}

fn add_facet(slot: &mut Vec<String>, raw: &str) -> Result<(), SearchError> {
    let Some(value) = normalize_genre(Some(raw))? else {
        return Ok(());
    };
    if !slot.contains(&value) {
        if slot.len() >= 8 {
            return Err(SearchError::Invalid);
        }
        slot.push(value);
    }
    Ok(())
}

fn integer(raw: &str) -> Result<i64, SearchError> {
    if raw.len() > 12 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SearchError::Invalid);
    }
    raw.parse().map_err(|_| SearchError::Invalid)
}

fn pc_minor(raw: &str) -> Result<i64, SearchError> {
    // One PC = 100 existing integer minor units. No floating point.
    let mut parts = raw.split(['.', ',']);
    let whole = integer(parts.next().unwrap_or(""))?;
    let fraction = match parts.next() {
        None => 0,
        Some(value) if (1..=2).contains(&value.len()) => {
            integer(value)? * if value.len() == 1 { 10 } else { 1 }
        }
        _ => return Err(SearchError::Invalid),
    };
    if parts.next().is_some() {
        return Err(SearchError::Invalid);
    }
    whole
        .checked_mul(100)
        .and_then(|n| n.checked_add(fraction))
        .ok_or(SearchError::Invalid)
}

fn allowed(raw: &str, values: &[&str]) -> Result<String, SearchError> {
    if !values.contains(&raw) {
        return Err(SearchError::Invalid);
    }
    Ok(raw.to_owned())
}

impl CatalogExtras {
    /// Unknown parameters are owned by the legacy query parser. Multi-selects
    /// are repeated native GET keys; at most eight distinct values per group.
    pub fn parse(pairs: &[(String, String)]) -> Result<Self, SearchError> {
        let mut out = Self::default();
        for (key, value) in pairs {
            let raw = value.trim();
            if raw.is_empty() {
                continue;
            }
            match key.as_str() {
                "genres_all" => add_facet(&mut out.genres_all, raw)?,
                "genres_exclude" => add_facet(&mut out.genres_exclude, raw)?,
                "tags_all" => add_facet(&mut out.tags_all, raw)?,
                "tags_exclude" => add_facet(&mut out.tags_exclude, raw)?,
                "fandoms_all" => add_facet(&mut out.fandoms_all, raw)?,
                "fandoms_exclude" => add_facet(&mut out.fandoms_exclude, raw)?,
                "original_language" => {
                    let language = normalize_language(Some(raw))?.ok_or(SearchError::Invalid)?;
                    set_one(&mut out.original_language, language)?;
                }
                "translator" => {
                    let raw = raw.strip_prefix('@').unwrap_or(raw);
                    if raw.is_empty() || raw.chars().count() > 80 || raw.chars().any(char::is_control) {
                        return Err(SearchError::Invalid);
                    }
                    set_one(&mut out.translator, raw.to_owned())?;
                }
                "age" => set_one(&mut out.age, allowed(raw, &["basic", "adult", "pro_adult"])?)?,
                "payment" => set_one(&mut out.payment, allowed(raw, &["free", "paid"])?)?,
                "library" => set_one(
                    &mut out.library,
                    allowed(raw, &["saved", "not_saved", "reading", "read", "unread"])?,
                )?,
                "chapters_min" => set_one(&mut out.chapters_min, integer(raw)?)?,
                "chapters_max" => set_one(&mut out.chapters_max, integer(raw)?)?,
                "price_min" => set_one(&mut out.price_min, pc_minor(raw)?)?,
                "price_max" => set_one(&mut out.price_max, pc_minor(raw)?)?,
                "status" => {
                    if raw.chars().count() > 32 || raw.chars().any(char::is_control) {
                        return Err(SearchError::Invalid);
                    }
                    set_one(&mut out.status, raw.to_owned())?;
                }
                _ => {}
            }
        }
        if out.chapters_min.zip(out.chapters_max).is_some_and(|(a, b)| a > b)
            || out.price_min.zip(out.price_max).is_some_and(|(a, b)| a > b)
        {
            return Err(SearchError::Invalid);
        }
        Ok(out)
    }

    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// The public URL contains presentation filters, never actor credentials.
    pub fn pairs(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        for (key, values) in [
            ("genres_all", &self.genres_all),
            ("genres_exclude", &self.genres_exclude),
            ("tags_all", &self.tags_all),
            ("tags_exclude", &self.tags_exclude),
            ("fandoms_all", &self.fandoms_all),
            ("fandoms_exclude", &self.fandoms_exclude),
        ] {
            out.extend(values.iter().cloned().map(|value| (key, value)));
        }
        for (key, value) in [
            ("original_language", &self.original_language),
            ("translator", &self.translator),
            ("age", &self.age),
            ("payment", &self.payment),
            ("library", &self.library),
            ("status", &self.status),
        ] {
            if let Some(value) = value {
                out.push((key, value.clone()));
            }
        }
        for (key, value) in [
            ("chapters_min", self.chapters_min),
            ("chapters_max", self.chapters_max),
        ] {
            if let Some(n) = value {
                out.push((key, n.to_string()));
            }
        }
        for (key, value) in [("price_min", self.price_min), ("price_max", self.price_max)] {
            if let Some(n) = value {
                out.push((key, format!("{}.{:02}", n / 100, n % 100)));
            }
        }
        out
    }
}

/// Optional exact counts in the authorized matching set.
pub type CatalogFacetCounts = std::collections::HashMap<String, u64>;

#[derive(Clone, Debug, Default)]
pub struct CatalogCardDetails {
    pub access_level: String,
    pub translator: Option<String>,
    pub original_title: Option<String>,
    pub original_language: Option<String>,
    pub description: Option<String>,
    pub project_status: Option<String>,
    pub work_rating: Option<String>,
    pub chapter_count: u64,
    pub paid: bool,
    pub saved: bool,
    pub read_count: u64,
    pub reading: bool,
    pub new_chapters: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_multiselect_round_trip_and_exact_pc() {
        let pairs = [
            ("genres_all", "Фэнтези"),
            ("genres_all", "приключения"),
            ("tags_exclude", "бл"),
            ("price_min", "1,25"),
            ("age", "adult"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()));
        let parsed = CatalogExtras::parse(&pairs).unwrap();
        assert_eq!(parsed.genres_all.len(), 2);
        assert_eq!(parsed.price_min, Some(125));
        let canonical = parsed.pairs().into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect::<Vec<_>>();
        assert_eq!(CatalogExtras::parse(&canonical).unwrap(), parsed);
        assert!(!CatalogViewer::default().allows(&parsed));
        assert!(CatalogViewer { authenticated: true, adult: true, pro_adult: false }.allows(&parsed));
    }
}
