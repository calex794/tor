//! Request-local recommendation inputs, not an advertising identity.
pub const MAX_INTEREST_TERMS: usize = 128;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct ReaderInterests {
    genres: Vec<String>,
    tags: Vec<String>,
}

impl ReaderInterests {
    pub fn new(mut genres: Vec<String>, mut tags: Vec<String>) -> Self {
        for terms in [&mut genres, &mut tags] {
            terms.retain(|term| !term.is_empty());
            terms.sort_unstable();
            terms.dedup();
            terms.truncate(MAX_INTEREST_TERMS);
        }
        Self { genres, tags }
    }

    pub fn genres(&self) -> &[String] {
        &self.genres
    }

    pub fn tags(&self) -> &[String] {
        &self.tags
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_and_deduplicates_interests() {
        let interests = ReaderInterests::new(
            (0..200).rev().map(|n| format!("{n:03}")).collect(),
            vec!["tag".into(), "".into(), "tag".into()],
        );
        assert_eq!(interests.genres().len(), MAX_INTEREST_TERMS);
        assert_eq!(interests.genres()[0], "000");
        assert_eq!(interests.tags(), &["tag".to_owned()]);
    }
}
