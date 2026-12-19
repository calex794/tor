//! Browser-local presentation preferences, never account or reading grants.
use axum::http::{header, HeaderMap};

const COOKIE: &str = "tor-home-hidden-v1";
const IDS: [&str; 11] = [
    "latest",
    "packages",
    "releases",
    "rising",
    "genres",
    "day",
    "discovery",
    "completed",
    "collections",
    "recommendations",
    "continue",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Visibility(u16);

impl Visibility {
    pub(crate) fn from_headers(headers: &HeaderMap) -> Self {
        for raw in headers.get_all(header::COOKIE) {
            let Ok(raw) = raw.to_str() else {
                continue;
            };
            for part in raw.split(';') {
                let Some((key, value)) = part.trim().split_once('=') else {
                    continue;
                };
                if key != COOKIE {
                    continue;
                }
                if value.len() > 160 {
                    return Self::default();
                }
                let mut mask = 0;
                for id in value.split('.').filter(|id| !id.is_empty()) {
                    let Some(index) = IDS.iter().position(|&candidate| candidate == id) else {
                        return Self::default();
                    };
                    mask |= 1_u16 << index;
                }
                return Self(mask);
            }
        }
        Self::default()
    }

    pub(crate) fn shows(self, id: &str) -> bool {
        IDS.iter()
            .position(|&candidate| candidate == id)
            .is_none_or(|index| self.0 & (1_u16 << index) == 0)
    }

    pub(super) fn apply(self, mut html: String) -> String {
        for id in IDS.into_iter().filter(|id| !self.shows(id)) {
            let marker = format!(r#"data-tor-home-block="{id}""#);
            html = html.replacen(&marker, &format!("{marker} hidden"), 1);
        }
        html
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn only_known_presentation_ids_are_accepted() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("other=1; tor-home-hidden-v1=packages.day.recommendations"),
        );
        let value = Visibility::from_headers(&headers);
        assert!(!value.shows("packages"));
        assert!(!value.shows("day"));
        assert!(!value.shows("recommendations"));
        assert!(value.shows("latest"));
        assert!(value.shows("editorial"));
        assert_eq!(
            value.apply(r#"<div data-tor-home-block="packages"></div>"#.into()),
            r#"<div data-tor-home-block="packages" hidden></div>"#
        );
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("tor-home-hidden-v1=packages.unknown"),
        );
        assert_eq!(Visibility::from_headers(&headers), Visibility::default());
    }
}
