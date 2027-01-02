//! Owner/workspace book list read model. No database or HTTP dependencies.
use tor_contracts::access::BookRole;

#[derive(Debug)]
pub struct OwnedBookListRow {
    pub id: i64,
    pub title: String,
    pub state: String,
    pub chapter_count: i64,
    pub paid_count: i64,
    pub last_release_date: Option<String>,
}

#[derive(Debug, Default)]
pub struct OwnedBooksPage {
    pub books: Vec<OwnedBookListRow>,
    pub search: String,
    pub filter: String,
    pub before: Option<i64>,
    pub next: Option<i64>,
}

// Pilot bound for a frozen owner-list order, not a limit on owned books.
// Larger results must use a narrower filter or the existing cursor path.
pub const MAX_OWNER_SNAPSHOT_IDS: usize = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnedBookSort {
    Registered,
    Title,
    Chapters,
    Release,
    DailyViews,
    MonthIncome,
    Reserve,
}

impl OwnedBookSort {
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "registered" => Self::Registered,
            "title" => Self::Title,
            "chapters" => Self::Chapters,
            "release" => Self::Release,
            "views" => Self::DailyViews,
            "income" => Self::MonthIncome,
            "reserve" => Self::Reserve,
            _ => return None,
        })
    }

    pub const fn is_metric(self) -> bool {
        matches!(self, Self::DailyViews | Self::MonthIncome | Self::Reserve)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Registered => "registered",
            Self::Title => "title",
            Self::Chapters => "chapters",
            Self::Release => "release",
            Self::DailyViews => "views",
            Self::MonthIncome => "income",
            Self::Reserve => "reserve",
        }
    }
}

/// A filter over actual Book roles, not a Team role or permission grant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorkspaceRoleFilter {
    #[default]
    All,
    Owner,
    Translator,
    Moderator,
}

impl WorkspaceRoleFilter {
    pub fn parse(raw: Option<&str>) -> Option<Self> {
        Some(match raw.unwrap_or("all") {
            "all" => Self::All,
            "owner" => Self::Owner,
            "translator" => Self::Translator,
            "moderator" => Self::Moderator,
            _ => return None,
        })
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Owner => "owner",
            Self::Translator => "translator",
            Self::Moderator => "moderator",
        }
    }

    pub fn sql_roles(self) -> Vec<String> {
        let roles: &[&str] = match self {
            Self::All => &["owner", "translator", "moderator"],
            Self::Owner => &["owner"],
            Self::Translator => &["translator"],
            Self::Moderator => &["moderator"],
        };
        roles.iter().map(|role| (*role).to_owned()).collect()
    }
}

/// Actual live role accompanies each row. It is not a write authorization.
#[derive(Debug)]
pub struct WorkspaceBookListRow {
    pub book: OwnedBookListRow,
    pub role: BookRole,
}

/// Normalized query identity. Page number is deliberately not part of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedBookListSpec {
    pub search: String,
    pub filter: String,
    pub translation: String,
    pub category: String,
    pub schedule: String,
    /// None: all teams; Some(0): no active team; positive: exact team ID.
    pub team: Option<i64>,
    pub reserve: String,
    pub role: WorkspaceRoleFilter,
    pub sort: OwnedBookSort,
    pub descending: bool,
    pub page_size: u16,
}

impl OwnedBookListSpec {
    pub fn new(
        search: Option<&str>,
        filter: Option<&str>,
        sort: Option<&str>,
        direction: Option<&str>,
        page_size: Option<u16>,
    ) -> Option<Self> {
        let search = search.unwrap_or("").trim();
        let filter = filter.unwrap_or("all");
        let page_size = page_size.unwrap_or(25);
        if search.chars().count() > 160
            || search.contains('\0')
            || !matches!(
                filter,
                "all"
                    | "moderation"
                    | "unpublished"
                    | "published"
                    | "rejected"
                    | "hidden"
                    | "blocked"
                    | "deletion"
            )
            || !matches!(page_size, 25 | 50 | 100)
        {
            return None;
        }
        let descending = match direction.unwrap_or("desc") {
            "desc" => true,
            "asc" => false,
            _ => return None,
        };
        Some(Self {
            search: search.to_owned(),
            filter: filter.to_owned(),
            translation: "all".into(),
            category: "all".into(),
            schedule: "all".into(),
            team: None,
            reserve: "all".into(),
            role: WorkspaceRoleFilter::All,
            sort: OwnedBookSort::parse(sort.unwrap_or("registered"))?,
            descending,
            page_size,
        })
    }

    /// Independent filters are part of the frozen query identity.
    /// No legacy 'planned' option and no user-controlled SQL expressions.
    pub fn with_metadata_filters(
        mut self,
        translation: Option<&str>,
        category: Option<&str>,
        schedule: Option<&str>,
    ) -> Option<Self> {
        let translation = translation.unwrap_or("all");
        let category = category.unwrap_or("all");
        let schedule = schedule.unwrap_or("all");
        if !matches!(
            translation,
            "all" | "ongoing" | "completed" | "paused" | "abandoned"
        ) || !matches!(
            category,
            "all"
                | "novels/chinese"
                | "novels/korean"
                | "novels/japanese"
                | "novels/original"
                | "fanfic/translated"
        ) || !matches!(schedule, "all" | "enabled" | "disabled")
        {
            return None;
        }
        self.translation = translation.to_owned();
        self.category = category.to_owned();
        self.schedule = schedule.to_owned();
        Some(self)
    }

    pub fn with_team_filter(mut self, raw: Option<&str>) -> Option<Self> {
        self.team = match raw.unwrap_or("all") {
            "all" => None,
            "none" => Some(0),
            value => {
                let id = value.parse::<i64>().ok()?;
                if id <= 0 || id.to_string() != value {
                    return None;
                }
                Some(id)
            }
        };
        Some(self)
    }

    pub fn team_filter(&self) -> String {
        match self.team {
            None => "all".into(),
            Some(0) => "none".into(),
            Some(id) => id.to_string(),
        }
    }

    pub fn with_reserve_filter(mut self, raw: Option<&str>) -> Option<Self> {
        let value = raw.unwrap_or("all");
        if !matches!(value, "all" | "lt3" | "lt7") {
            return None;
        }
        self.reserve = value.into();
        Some(self)
    }

    pub fn with_role_filter(mut self, raw: Option<&str>) -> Option<Self> {
        self.role = WorkspaceRoleFilter::parse(raw)?;
        Some(self)
    }

    pub fn reserve_threshold(&self) -> Option<i64> {
        match self.reserve.as_str() {
            "lt3" => Some(3),
            "lt7" => Some(7),
            _ => None,
        }
    }

    pub fn is_filtered(&self) -> bool {
        !self.search.is_empty()
            || self.filter != "all"
            || self.translation != "all"
            || self.category != "all"
            || self.schedule != "all"
            || self.team.is_some()
            || self.reserve != "all"
            || self.role != WorkspaceRoleFilter::All
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnedBookSelectionMode {
    Explicit,
    AllExcept,
}

/// Resolve against server-owned frozen IDs, never a new filter evaluation.
/// Invalid, duplicate or foreign IDs invalidate the entire request.
/// Callers still must recheck live ACL and command revisions before writing.
pub fn resolve_owned_book_selection(
    order: &[i64],
    mode: OwnedBookSelectionMode,
    requested: &[i64],
) -> Option<Vec<i64>> {
    use std::collections::HashSet;
    if order.len() > MAX_OWNER_SNAPSHOT_IDS || requested.len() > order.len() {
        return None;
    }
    let valid: HashSet<_> = order.iter().copied().collect();
    let requested_set: HashSet<_> = requested.iter().copied().collect();
    if valid.len() != order.len()
        || valid.iter().any(|id| *id <= 0)
        || requested_set.len() != requested.len()
        || !requested_set.is_subset(&valid)
    {
        return None;
    }
    Some(
        order
            .iter()
            .copied()
            .filter(|id| match mode {
                OwnedBookSelectionMode::Explicit => requested_set.contains(id),
                OwnedBookSelectionMode::AllExcept => !requested_set.contains(id),
            })
            .collect(),
    )
}

/// All IDs must have a current scoped metric row. An explicit None is an
/// unavailable forecast (not zero); it sorts last in both directions.
pub fn rank_owned_book_metrics(
    ids: &mut Vec<i64>,
    values: &std::collections::HashMap<i64, Option<i64>>,
    descending: bool,
    threshold: Option<i64>,
    sort: bool,
) -> bool {
    if ids.iter().any(|id| !values.contains_key(id)) {
        return false;
    }
    if let Some(threshold) = threshold {
        ids.retain(|id| values[id].is_some_and(|value| value < threshold));
    }
    if sort {
        ids.sort_unstable_by(|a, b| {
            let order = match (values[a], values[b]) {
                (Some(a), Some(b)) if descending => b.cmp(&a),
                (Some(a), Some(b)) => a.cmp(&b),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            };
            order.then_with(|| if descending { b.cmp(a) } else { a.cmp(b) })
        });
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_is_validated_and_part_of_snapshot_identity() {
        let base = OwnedBookListSpec::new(None, None, None, None, None).unwrap();
        for role in ["owner", "translator", "moderator"] {
            let filtered = base.clone().with_role_filter(Some(role)).unwrap();
            assert!(filtered.is_filtered());
            assert_ne!(base, filtered);
            assert_eq!(filtered.role.as_str(), role);
        }
        assert!(base.with_role_filter(Some("team_owner")).is_none());
    }

    #[test]
    fn metadata_filters_are_independent_validated_and_part_of_snapshot_identity() {
        let base = OwnedBookListSpec::new(None, None, None, None, None).unwrap();
        assert!(!base.is_filtered());
        let filtered = base
            .clone()
            .with_metadata_filters(Some("paused"), Some("novels/chinese"), Some("disabled"))
            .unwrap();
        assert!(filtered.is_filtered());
        assert_ne!(base, filtered);
        assert_eq!(filtered.filter, "all");
        assert_eq!(filtered.translation, "paused");
        assert_eq!(filtered.category, "novels/chinese");
        assert_eq!(filtered.schedule, "disabled");
        for (translation, category, schedule) in [
            ("planned", "all", "all"),
            ("all", "unknown", "all"),
            ("all", "all", "unknown"),
        ] {
            assert!(base
                .clone()
                .with_metadata_filters(Some(translation), Some(category), Some(schedule))
                .is_none());
        }
        assert!(
            OwnedBookListSpec::new(None, Some("deletion"), None, None, None)
                .unwrap()
                .is_filtered()
        );
    }

    #[test]
    fn metric_order_is_total_and_unknown_never_becomes_zero() {
        let values = [
            (1, Some(0)),
            (2, None),
            (3, Some(4)),
            (4, Some(4)),
            (5, Some(7)),
        ]
        .into_iter()
        .collect();
        let mut ids = vec![2, 4, 1, 5, 3];
        assert!(rank_owned_book_metrics(&mut ids, &values, true, None, true));
        assert_eq!(ids, vec![5, 4, 3, 1, 2]);
        assert!(rank_owned_book_metrics(
            &mut ids, &values, false, None, true
        ));
        assert_eq!(ids, vec![1, 3, 4, 5, 2]);
        assert!(rank_owned_book_metrics(
            &mut ids,
            &values,
            false,
            Some(7),
            false
        ));
        assert_eq!(ids, vec![1, 3, 4]);
        let mut foreign = vec![1, 99];
        assert!(!rank_owned_book_metrics(
            &mut foreign,
            &values,
            true,
            None,
            true
        ));
        assert_eq!(foreign, vec![1, 99]);
        let base = OwnedBookListSpec::new(None, None, Some("reserve"), None, None).unwrap();
        assert!(base.sort.is_metric());
        assert!(base.clone().with_reserve_filter(Some("invalid")).is_none());
        let filtered = base.with_reserve_filter(Some("lt3")).unwrap();
        assert_eq!(filtered.reserve_threshold(), Some(3));
    }

    #[test]
    fn team_filter_is_exact_and_part_of_snapshot_identity() {
        let base = OwnedBookListSpec::new(None, None, None, None, None).unwrap();
        let no_team = base.clone().with_team_filter(Some("none")).unwrap();
        let team = base.clone().with_team_filter(Some("42")).unwrap();
        assert_ne!(base, no_team);
        assert_ne!(no_team, team);
        assert!(no_team.is_filtered());
        assert_eq!(team.team, Some(42));
        assert_eq!(team.team_filter(), "42");
        for bad in ["0", "-1", "01", "abc", "9223372036854775808"] {
            assert!(base.clone().with_team_filter(Some(bad)).is_none());
        }
    }

    #[test]
    fn selection_preserves_frozen_order_and_rejects_foreign_ids() {
        let order = [17, 4, 82, 9];
        assert_eq!(
            resolve_owned_book_selection(&order, OwnedBookSelectionMode::Explicit, &[82, 17]),
            Some(vec![17, 82])
        );
        assert_eq!(
            resolve_owned_book_selection(&order, OwnedBookSelectionMode::AllExcept, &[4]),
            Some(vec![17, 82, 9])
        );
        for invalid in [&[99][..], &[4, 4], &[0]] {
            assert_eq!(
                resolve_owned_book_selection(&order, OwnedBookSelectionMode::Explicit, invalid),
                None
            );
            assert_eq!(
                resolve_owned_book_selection(&order, OwnedBookSelectionMode::AllExcept, invalid),
                None
            );
        }
        assert_eq!(
            resolve_owned_book_selection(&[4, 4], OwnedBookSelectionMode::AllExcept, &[]),
            None
        );
    }

    #[test]
    fn empty_selection_is_not_all_and_limits_are_explicit() {
        let order = [1, 2];
        assert_eq!(
            resolve_owned_book_selection(&order, OwnedBookSelectionMode::Explicit, &[]),
            Some(vec![])
        );
        assert_eq!(
            resolve_owned_book_selection(&order, OwnedBookSelectionMode::AllExcept, &[]),
            Some(vec![1, 2])
        );
        let oversized = vec![1; MAX_OWNER_SNAPSHOT_IDS + 1];
        assert_eq!(
            resolve_owned_book_selection(&oversized, OwnedBookSelectionMode::AllExcept, &[]),
            None
        );
    }
}
