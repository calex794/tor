//! Validated, bounded request-local facets for HTML catalog navigation.
use super::{normalize_genre, normalize_language, SearchError};
use serde::Serialize;

#[derive(Default)]
pub struct CatalogExtraInput<'a> {
    pub original_language: Option<&'a str>,
    pub project_status: Option<&'a str>,
    pub include_genres: Option<&'a str>,
    pub include_tags: Option<&'a str>,
    pub include_fandoms: Option<&'a str>,
    pub exclude_genres: Option<&'a str>,
    pub exclude_tags: Option<&'a str>,
    pub min_chapters: Option<&'a str>,
    pub max_chapters: Option<&'a str>,
    pub price: Option<&'a str>,
    pub exclude_fandoms: Option<&'a str>,
    pub library: Option<&'a str>,
    pub price_min: Option<i64>,
    pub price_max: Option<i64>,
    pub translator: Option<&'a str>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct CatalogExtra {
    pub original_language: Option<String>,
    pub project_status: Option<String>,
    pub include_genres: Vec<String>,
    pub include_tags: Vec<String>,
    pub include_fandoms: Vec<String>,
    pub exclude_genres: Vec<String>,
    pub exclude_tags: Vec<String>,
    pub min_chapters: Option<u32>,
    pub max_chapters: Option<u32>,
    pub price: Option<String>,
    pub exclude_fandoms: Vec<String>,
    pub library: Option<String>,
    pub price_min: Option<i64>,
    pub price_max: Option<i64>,
    pub translator: Option<String>,
}

fn terms(raw: Option<&str>) -> Result<Vec<String>, SearchError> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    if raw.len() > 4096 || raw.split(',').count() > 12 {
        return Err(SearchError::Invalid);
    }
    let mut result = Vec::new();
    for term in raw.split(',') {
        if let Some(term) = normalize_genre(Some(term))?
            && !result.contains(&term)
        {
            result.push(term);
        }
    }
    Ok(result)
}

fn chapter_bound(raw: Option<&str>) -> Result<Option<u32>, SearchError> {
    let Some(value) = raw.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if value.len() > 7 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(SearchError::Invalid);
    }
    let bound = value.parse::<u32>().map_err(|_| SearchError::Invalid)?;
    if bound > 1_000_000 {
        return Err(SearchError::Invalid);
    }
    Ok(Some(bound))
}

fn public_translator(raw: Option<&str>) -> Result<Option<String>, SearchError> {
    let Some(value) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if value.chars().count() > 80 || value.chars().any(char::is_control) {
        return Err(SearchError::Invalid);
    }
    Ok(Some(value.to_owned()))
}

impl CatalogExtra {
    pub fn parse(raw: CatalogExtraInput<'_>) -> Result<Self, SearchError> {
        let project_status = match raw.project_status {
            None | Some("") => None,
            Some(value @ ("ongoing" | "completed" | "paused" | "planned")) => {
                Some(value.to_owned())
            }
            Some(_) => return Err(SearchError::Invalid),
        };
        let min_chapters = chapter_bound(raw.min_chapters)?;
        let max_chapters = chapter_bound(raw.max_chapters)?;
        if let (Some(min), Some(max)) = (min_chapters, max_chapters)
            && min > max
        {
            return Err(SearchError::Invalid);
        }
        let price = match raw.price {
            None | Some("") => None,
            Some(value @ ("free" | "paid" | "free_only")) => Some(value.to_owned()),
            Some(_) => return Err(SearchError::Invalid),
        };
        let library = match raw.library {
            None | Some("") => None,
            Some(v @ ("saved" | "not_saved" | "reading" | "read" | "unread")) => Some(v.to_owned()),
            Some(_) => return Err(SearchError::Invalid),
        };
        if raw.price_min.is_some_and(|v| v < 0)
            || raw.price_max.is_some_and(|v| v < 0)
            || raw.price_min.zip(raw.price_max).is_some_and(|(a, b)| a > b)
        {
            return Err(SearchError::Invalid);
        }
        Ok(Self {
            library,
            price_min: raw.price_min,
            price_max: raw.price_max,
            exclude_fandoms: terms(raw.exclude_fandoms)?,
            original_language: normalize_language(raw.original_language)?,
            project_status,
            include_genres: terms(raw.include_genres)?,
            include_tags: terms(raw.include_tags)?,
            include_fandoms: terms(raw.include_fandoms)?,
            exclude_genres: terms(raw.exclude_genres)?,
            exclude_tags: terms(raw.exclude_tags)?,
            min_chapters,
            max_chapters,
            price,
            translator: public_translator(raw.translator)?,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.original_language.is_none()
            && self.project_status.is_none()
            && self.include_genres.is_empty()
            && self.include_tags.is_empty()
            && self.include_fandoms.is_empty()
            && self.exclude_genres.is_empty()
            && self.exclude_tags.is_empty()
            && self.min_chapters.is_none()
            && self.max_chapters.is_none()
            && self.exclude_fandoms.is_empty()
            && self.library.is_none()
            && self.price_min.is_none()
            && self.price_max.is_none()
            && self.price.is_none()
            && self.translator.is_none()
    }

    /// Canonical URL values, including all selected terms. No cursor state.
    pub fn parameters(&self) -> Vec<(&'static str, &'static str, String)> {
        let pc = |n: i64| format!("{}.{:02}", n / 100, n % 100);
        [
            (
                "price_min",
                "Цена от, PC",
                self.price_min.map(pc).unwrap_or_default(),
            ),
            (
                "price_max",
                "Цена до, PC",
                self.price_max.map(pc).unwrap_or_default(),
            ),
            (
                "library",
                "Библиотека",
                self.library.clone().unwrap_or_default(),
            ),
            (
                "exclude_fandoms",
                "Без фэндомов",
                self.exclude_fandoms.join(","),
            ),
            (
                "original_language",
                "Язык оригинала",
                self.original_language.clone().unwrap_or_default(),
            ),
            (
                "project_status",
                "Статус проекта",
                self.project_status.clone().unwrap_or_default(),
            ),
            ("include_genres", "Все жанры", self.include_genres.join(",")),
            ("include_tags", "Все теги", self.include_tags.join(",")),
            (
                "include_fandoms",
                "Все фэндомы",
                self.include_fandoms.join(","),
            ),
            (
                "exclude_genres",
                "Без жанров",
                self.exclude_genres.join(","),
            ),
            ("exclude_tags", "Без тегов", self.exclude_tags.join(",")),
            (
                "min_chapters",
                "Глав от",
                self.min_chapters.map(|v| v.to_string()).unwrap_or_default(),
            ),
            (
                "max_chapters",
                "Глав до",
                self.max_chapters.map(|v| v.to_string()).unwrap_or_default(),
            ),
            ("price", "Оплата", self.price.clone().unwrap_or_default()),
            (
                "translator",
                "Переводчик",
                self.translator.clone().unwrap_or_default(),
            ),
        ]
        .into_iter()
        .filter(|(_, _, value)| !value.is_empty())
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_normalization_and_invalid_status() {
        let extra = CatalogExtra::parse(CatalogExtraInput {
            original_language: Some(" ZH "),
            include_tags: Some("Система, Попаданцы, система"),
            exclude_tags: Some("гарем"),
            ..CatalogExtraInput::default()
        })
        .unwrap();
        assert_eq!(extra.original_language.as_deref(), Some("zh"));
        assert_eq!(extra.include_tags, ["система", "попаданцы"]);
        assert_eq!(extra.exclude_tags, ["гарем"]);
        assert_eq!(
            CatalogExtra::parse(CatalogExtraInput {
                project_status: Some("arbitrary"),
                ..CatalogExtraInput::default()
            }),
            Err(SearchError::Invalid)
        );
        assert!(terms(Some(&vec!["x"; 13].join(","))).is_err());
    }
}

#[cfg(test)]
mod range_tests {
    use super::*;

    #[test]
    fn personal_and_pc_limits_are_canonical() {
        let extra = CatalogExtra::parse(CatalogExtraInput {
            price_min: Some(125),
            price_max: Some(150),
            exclude_fandoms: Some("Marvel,marvel"),
            library: Some("reading"),
            ..CatalogExtraInput::default()
        })
        .unwrap();
        assert_eq!(extra.exclude_fandoms, ["marvel"]);
        assert!(extra
            .parameters()
            .iter()
            .any(|(k, _, v)| *k == "price_min" && v == "1.25"));
        for (min, max, library) in [(2, 1, "read"), (-1, 0, "saved"), (0, 0, "other")] {
            assert!(CatalogExtra::parse(CatalogExtraInput {
                price_min: Some(min),
                price_max: Some(max),
                library: Some(library),
                ..CatalogExtraInput::default()
            })
            .is_err());
        }
    }

    #[test]
    fn catalog_range_and_payment_validate_before_sql() {
        let extra = CatalogExtra::parse(CatalogExtraInput {
            min_chapters: Some("10"),
            max_chapters: Some("20"),
            price: Some("free_only"),
            translator: Some(" @translator "),
            ..CatalogExtraInput::default()
        })
        .unwrap();
        assert_eq!(extra.min_chapters, Some(10));
        assert_eq!(extra.max_chapters, Some(20));
        assert_eq!(extra.price.as_deref(), Some("free_only"));
        assert_eq!(extra.translator.as_deref(), Some("@translator"));
        for value in ["-1", "1.5", "1000001", "1 OR 1=1"] {
            assert_eq!(chapter_bound(Some(value)), Err(SearchError::Invalid));
        }
        assert!(CatalogExtra::parse(CatalogExtraInput {
            min_chapters: Some("20"),
            max_chapters: Some("10"),
            ..CatalogExtraInput::default()
        })
        .is_err());
    }
}
