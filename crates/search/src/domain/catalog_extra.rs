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

impl CatalogExtra {
    pub fn parse(raw: CatalogExtraInput<'_>) -> Result<Self, SearchError> {
        let project_status = match raw.project_status {
            None | Some("") => None,
            Some(value @ ("ongoing" | "completed" | "paused" | "planned")) => {
                Some(value.to_owned())
            }
            Some(_) => return Err(SearchError::Invalid),
        };
        Ok(Self {
            original_language: normalize_language(raw.original_language)?,
            project_status,
            include_genres: terms(raw.include_genres)?,
            include_tags: terms(raw.include_tags)?,
            include_fandoms: terms(raw.include_fandoms)?,
            exclude_genres: terms(raw.exclude_genres)?,
            exclude_tags: terms(raw.exclude_tags)?,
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
    }

    /// Canonical URL values, including all selected terms. No cursor state.
    pub fn parameters(&self) -> Vec<(&'static str, &'static str, String)> {
        [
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
