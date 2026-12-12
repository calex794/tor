//! Bounded explicit reader choices, not inferred advertising attributes.
use super::feedback::FeedbackError;

pub const MAX_TOPICS: usize = 16;
pub const MAX_TOPIC_BYTES: usize = 96;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TopicPreferences {
    pub revision: i64,
    pub preferred_genres: Vec<String>,
    pub preferred_tags: Vec<String>,
    pub preferred_fandoms: Vec<String>,
    pub excluded_genres: Vec<String>,
    pub excluded_tags: Vec<String>,
    pub excluded_fandoms: Vec<String>,
}

impl TopicPreferences {
    pub fn normalize(&mut self) -> Result<(), FeedbackError> {
        if self.revision < 0 || self.revision == i64::MAX {
            return Err(FeedbackError::Invalid);
        }
        for terms in [
            &mut self.preferred_genres,
            &mut self.preferred_tags,
            &mut self.preferred_fandoms,
            &mut self.excluded_genres,
            &mut self.excluded_tags,
            &mut self.excluded_fandoms,
        ] {
            for term in terms.iter_mut() {
                *term = term.trim().to_owned();
                if term.len() > MAX_TOPIC_BYTES || term.chars().any(char::is_control) {
                    return Err(FeedbackError::Invalid);
                }
            }
            terms.retain(|term| !term.is_empty());
            terms.sort_unstable();
            terms.dedup();
            if terms.len() > MAX_TOPICS {
                return Err(FeedbackError::Limited);
            }
        }
        for (preferred, excluded) in [
            (&self.preferred_genres, &self.excluded_genres),
            (&self.preferred_tags, &self.excluded_tags),
            (&self.preferred_fandoms, &self.excluded_fandoms),
        ] {
            if preferred
                .iter()
                .any(|term| excluded.binary_search(term).is_ok())
            {
                return Err(FeedbackError::Invalid);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_bounds_and_separates_topic_kinds() {
        let mut settings = TopicPreferences {
            preferred_tags: vec![" system ".into(), "system".into(), "".into()],
            excluded_genres: vec!["system".into()],
            ..Default::default()
        };
        settings.normalize().unwrap();
        assert_eq!(settings.preferred_tags, vec!["system"]);
        settings.excluded_tags.push("system".into());
        assert_eq!(settings.normalize(), Err(FeedbackError::Invalid));
        settings.excluded_tags = vec!["x".repeat(MAX_TOPIC_BYTES + 1)];
        assert_eq!(settings.normalize(), Err(FeedbackError::Invalid));
        settings.excluded_tags = (0..=MAX_TOPICS).map(|n| n.to_string()).collect();
        assert_eq!(settings.normalize(), Err(FeedbackError::Limited));
    }
}
