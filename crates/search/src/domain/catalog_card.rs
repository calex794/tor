//! Bounded metadata for the HTML catalogue, not part of the legacy JSON search DTO.
#[derive(Clone, Debug)]
pub struct CatalogCardMeta {
    pub id: u64,
    pub original_title: String,
    pub alternative_titles: Vec<String>,
    pub original_language: String,
    pub project_status: String,
    pub age: String,
    pub creator_name: Option<String>,
    pub creator_is_translator: bool,
    pub description: String,
    pub description_truncated: bool,
    pub tags: Vec<String>,
    pub fandoms: Vec<String>,
    pub chapter_count: u64,
    pub saved: bool,
    pub read_count: i64,
    pub new_chapters: i64,
    pub last_release_utc: Option<String>,
    pub work_sum: i64,
    pub work_votes: i64,
    pub translation_sum: i64,
    pub translation_votes: i64,
}

impl CatalogCardMeta {
    pub fn work_rating(&self) -> Option<String> {
        display_rating(self.work_sum, self.work_votes)
    }

    pub fn translation_rating(&self) -> Option<String> {
        display_rating(self.translation_sum, self.translation_votes)
    }
}

/// Small, actor-scoped presentation batch for already selected library cards.
#[derive(Clone, Debug)]
pub struct LibraryCardMeta {
    pub book_id: i64,
    pub creator_name: Option<String>,
    pub creator_handle: Option<String>,
    pub catalog_section: String,
    pub project_status: String,
    pub age: String,
    pub published: i64,
    pub completed: i64,
    pub new_chapters: i64,
    pub following: bool,
    pub work_sum: i64,
    pub work_votes: i64,
}

impl LibraryCardMeta {
    pub fn work_rating(&self) -> Option<String> {
        display_rating(self.work_sum, self.work_votes)
    }
}

/// Same rounded hundredths as F-05; no unvoted zero or overflow.
fn display_rating(sum: i64, votes: i64) -> Option<String> {
    let (sum, votes) = (i128::from(sum), i128::from(votes));
    if votes <= 0 || sum < votes || sum > 5 * votes {
        return None;
    }
    let hundredths = (sum * 100 + votes / 2) / votes;
    Some(format!("{}.{:02}", hundredths / 100, hundredths % 100))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrated_and_exact_hundredths() {
        assert_eq!(display_rating(0, 0), None);
        assert_eq!(display_rating(10, 3).as_deref(), Some("3.33"));
        assert_eq!(display_rating(7, 2).as_deref(), Some("3.50"));
        assert_eq!(display_rating(i64::MAX, i64::MAX).as_deref(), Some("1.00"));
    }
}
