//! Explicit reader-owned shelf labels, independent of reading evidence and rights.
use super::{LibraryError, SavedBookPage};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShelfState {
    Reading,
    Planned,
    Read,
    Paused,
    Dropped,
}

impl ShelfState {
    pub const ALL: [Self; 5] = [
        Self::Reading,
        Self::Planned,
        Self::Read,
        Self::Paused,
        Self::Dropped,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reading => "reading",
            Self::Planned => "planned",
            Self::Read => "read",
            Self::Paused => "paused",
            Self::Dropped => "dropped",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Reading => "Читаю",
            Self::Planned => "В планах",
            Self::Read => "Прочитано",
            Self::Paused => "Отложено",
            Self::Dropped => "Брошено",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, LibraryError> {
        Self::ALL
            .into_iter()
            .find(|state| state.as_str() == raw)
            .ok_or(LibraryError::Invalid)
    }
}

fn optional_state(raw: &str) -> Result<Option<ShelfState>, LibraryError> {
    if raw.is_empty() {
        Ok(None)
    } else {
        ShelfState::parse(raw).map(Some)
    }
}

fn optional_favorite(raw: Option<&str>) -> Result<bool, LibraryError> {
    match raw {
        None | Some("") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(LibraryError::Invalid),
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ShelfPreference {
    pub state: Option<ShelfState>,
    pub favorite: bool,
}

impl ShelfPreference {
    pub fn parse(state: &str, favorite: Option<&str>) -> Result<Self, LibraryError> {
        Ok(Self {
            state: optional_state(state)?,
            favorite: optional_favorite(favorite)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShelfAge {
    Basic,
    Adult,
    ProAdult,
}

impl ShelfAge {
    pub const ALL: [Self; 3] = [Self::Basic, Self::Adult, Self::ProAdult];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Adult => "adult",
            Self::ProAdult => "pro_adult",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Basic => "Без пометки",
            Self::Adult => "18+",
            Self::ProAdult => "21+",
        }
    }
}

/// Factual progress over currently published chapters, never a manual label.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShelfProgress {
    pub published: i64,
    pub completed: i64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ShelfOrder {
    #[default]
    Newest,
    Oldest,
    Title,
    Position,
}

impl ShelfOrder {
    pub const ALL: [Self; 4] = [Self::Newest, Self::Oldest, Self::Title, Self::Position];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Newest => "newest",
            Self::Oldest => "oldest",
            Self::Title => "title",
            Self::Position => "position",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Newest => "Недавно добавленные",
            Self::Oldest => "Сначала добавленные раньше",
            Self::Title => "По названию",
            Self::Position => "По сохранённой позиции",
        }
    }
}

/// Filter the entire eligible shelf before the selected keyset.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ShelfFilter {
    term: String,
    state: Option<ShelfState>,
    favorite_only: bool,
    age: Option<ShelfAge>,
    order: ShelfOrder,
}

impl ShelfFilter {
    pub fn parse(
        term: Option<&str>,
        state: Option<&str>,
        favorite: Option<&str>,
    ) -> Result<Self, LibraryError> {
        let term = term.unwrap_or("").trim();
        if term.chars().count() > 80 || term.chars().any(char::is_control) {
            return Err(LibraryError::Invalid);
        }
        Ok(Self {
            term: term.to_owned(),
            state: optional_state(state.unwrap_or(""))?,
            favorite_only: optional_favorite(favorite)?,
            ..Self::default()
        })
    }

    pub fn with_options(
        mut self,
        age: Option<&str>,
        order: Option<&str>,
    ) -> Result<Self, LibraryError> {
        self.age = match age {
            None | Some("") => None,
            Some(raw) => Some(
                ShelfAge::ALL
                    .into_iter()
                    .find(|age| age.as_str() == raw)
                    .ok_or(LibraryError::Invalid)?,
            ),
        };
        self.order = match order {
            None | Some("") | Some("newest") => ShelfOrder::Newest,
            Some("oldest") => ShelfOrder::Oldest,
            Some("title") => ShelfOrder::Title,
            Some("position") => ShelfOrder::Position,
            Some(_) => return Err(LibraryError::Invalid),
        };
        Ok(self)
    }

    pub fn age(&self) -> Option<ShelfAge> {
        self.age
    }

    pub fn order(&self) -> ShelfOrder {
        self.order
    }

    pub fn term(&self) -> &str {
        &self.term
    }

    pub fn state(&self) -> Option<ShelfState> {
        self.state
    }

    pub fn favorite_only(&self) -> bool {
        self.favorite_only
    }

    pub fn is_active(&self) -> bool {
        !self.term.is_empty() || self.state.is_some() || self.favorite_only || self.age.is_some()
    }
}

/// Actor-local totals before any page cursor or user-selected shelf filter.
/// The updates indicator is deliberately capped at 100 (displayed as 99+).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LibraryNavigationCounts {
    pub all_books: i64,
    pub continuable: i64,
    pub saved: i64,
    pub reading: i64,
    pub planned: i64,
    pub read: i64,
    pub paused: i64,
    pub dropped: i64,
    pub favorite: i64,
    pub unread_updates: i64,
    pub history: i64,
    pub purchased: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShelfPage {
    pub books: SavedBookPage,
    pub preferences: HashMap<i64, ShelfPreference>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_states_and_favorites_do_not_infer_completion() {
        assert_eq!(
            ShelfPreference::parse("", None),
            Ok(ShelfPreference::default())
        );
        for state in ShelfState::ALL {
            assert_eq!(
                ShelfPreference::parse(state.as_str(), Some("1")),
                Ok(ShelfPreference {
                    state: Some(state),
                    favorite: true,
                })
            );
        }
        for state in ["done", "READ", "reading ", "<script>"] {
            assert_eq!(
                ShelfPreference::parse(state, None),
                Err(LibraryError::Invalid)
            );
        }
        assert_eq!(
            ShelfPreference::parse("read", Some("true")),
            Err(LibraryError::Invalid)
        );
    }

    #[test]
    fn filter_validates_literal_search_and_static_values() {
        let filter = ShelfFilter::parse(Some("  Мир 100%_  "), Some("planned"), Some("1")).unwrap();
        assert_eq!(filter.term(), "Мир 100%_");
        assert_eq!(filter.state(), Some(ShelfState::Planned));
        assert!(filter.favorite_only() && filter.is_active());
        assert!(!ShelfFilter::parse(None, None, None).unwrap().is_active());
        assert!(ShelfFilter::parse(Some(&"я".repeat(81)), None, None).is_err());
        assert!(ShelfFilter::parse(Some("a\0b"), None, None).is_err());
        assert!(ShelfFilter::parse(None, Some("unknown"), None).is_err());
        assert!(ShelfFilter::parse(None, None, Some("2")).is_err());
        let filter = ShelfFilter::default()
            .with_options(Some("pro_adult"), Some("title"))
            .unwrap();
        assert_eq!(filter.age(), Some(ShelfAge::ProAdult));
        assert_eq!(filter.order(), ShelfOrder::Title);
        assert!(filter.is_active());
        assert!(ShelfFilter::default()
            .with_options(Some("16+"), None)
            .is_err());
        assert!(ShelfFilter::default()
            .with_options(None, Some("invalid"))
            .is_err());
    }
}
