//! Explicit operator scope. Historical public mode retains its old flags.
use std::env;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SeoRuntimePolicy {
    pub public_policy: bool,
    pub books: bool,
    pub chapters: bool,
    pub preparation: bool,
}

impl SeoRuntimePolicy {
    fn select(
        mode: Option<&str>,
        books: Option<&str>,
        chapters: Option<&str>,
        worker: Option<&str>,
        tariff: bool,
    ) -> Result<Self, &'static str> {
        for value in [books, chapters, worker].into_iter().flatten() {
            if !matches!(value, "0" | "1") {
                return Err("Invalid legacy SEO boolean; expected 0 or 1");
            }
        }
        let mode = mode.unwrap_or("disabled");
        let (public_policy, book_scope, chapter_scope, prepare) = match mode {
            "disabled" | "pilot" | "public" => (
                mode == "public",
                books == Some("1"),
                chapters == Some("1"),
                worker.map_or(tariff, |value| value == "1"),
            ),
            "prepare-chapters" | "public-books" | "public-books-prepare" | "public-chapters" => {
                if books.is_some() || chapters.is_some() || worker.is_some() {
                    return Err("Explicit SEO scope cannot be mixed with legacy SEO flags");
                }
                (
                    true,
                    matches!(
                        mode,
                        "public-books" | "public-books-prepare" | "public-chapters"
                    ),
                    mode == "public-chapters",
                    tariff
                        || matches!(
                            mode,
                            "prepare-chapters" | "public-books-prepare" | "public-chapters"
                        ),
                )
            }
            _ => return Err("Invalid TOR_SEO_MODE"),
        };
        let books = public_policy && book_scope;
        Ok(Self {
            public_policy,
            books,
            chapters: books && chapter_scope,
            preparation: prepare,
        })
    }

    pub fn from_environment(tariff: bool) -> Result<Self, &'static str> {
        fn read(name: &str) -> Result<Option<String>, &'static str> {
            match env::var(name) {
                Ok(value) => Ok(Some(value)),
                Err(env::VarError::NotPresent) => Ok(None),
                Err(_) => Err("Invalid SEO environment value"),
            }
        }
        Self::select(
            read("TOR_SEO_MODE")?.as_deref(),
            read("TOR_SEO_HTTP_READY")?.as_deref(),
            read("TOR_CHAPTER_SEO_HTTP_READY")?.as_deref(),
            read("TOR_CHAPTER_SEO_WORKER_ENABLED")?.as_deref(),
            tariff,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_scope_preserves_independent_approvals() {
        for mode in [None, Some("disabled"), Some("pilot"), Some("public")] {
            for books in [None, Some("0"), Some("1")] {
                for chapters in [None, Some("0"), Some("1")] {
                    for worker in [None, Some("0"), Some("1")] {
                        for tariff in [false, true] {
                            let policy =
                                SeoRuntimePolicy::select(mode, books, chapters, worker, tariff)
                                    .unwrap();
                            let public = mode == Some("public");
                            assert_eq!(policy.public_policy, public);
                            assert_eq!(policy.books, public && books == Some("1"));
                            assert_eq!(
                                policy.chapters,
                                public && books == Some("1") && chapters == Some("1")
                            );
                            assert_eq!(
                                policy.preparation,
                                worker.map_or(tariff, |value| value == "1")
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn explicit_scopes_are_closed_and_reject_mixed_legacy_settings() {
        for (mode, books, chapters, preparation) in [
            ("prepare-chapters", false, false, true),
            ("public-books", true, false, false),
            ("public-books-prepare", true, false, true),
            ("public-chapters", true, true, true),
        ] {
            for tariff in [false, true] {
                assert_eq!(
                    SeoRuntimePolicy::select(Some(mode), None, None, None, tariff),
                    Ok(SeoRuntimePolicy {
                        public_policy: true,
                        books,
                        chapters,
                        preparation: preparation || tariff,
                    })
                );
            }
            for value in [Some("0"), Some("1"), Some("invalid")] {
                for (b, c, w) in [
                    (value, None, None),
                    (None, value, None),
                    (None, None, value),
                ] {
                    assert!(SeoRuntimePolicy::select(Some(mode), b, c, w, false).is_err());
                }
            }
        }
        assert!(SeoRuntimePolicy::select(Some("unknown"), None, None, None, false).is_err());
    }
}
