//! Shared catalogue age labels; authority is resolved by the repository.
use super::SearchError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogAge {
    Basic,
    Adult,
    ProAdult,
}

impl CatalogAge {
    pub fn parse(raw: Option<&str>) -> Result<Option<Self>, SearchError> {
        match raw {
            None | Some("") => Ok(None),
            Some("basic") => Ok(Some(Self::Basic)),
            Some("adult") => Ok(Some(Self::Adult)),
            Some("pro_adult") => Ok(Some(Self::ProAdult)),
            Some(_) => Err(SearchError::Invalid),
        }
    }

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

#[derive(Clone, Copy, Debug, Default)]
pub struct CatalogAgeAccess {
    pub authenticated: bool,
    pub adult: bool,
    pub pro_adult: bool,
}

impl CatalogAgeAccess {
    pub const fn allows(self, age: CatalogAge) -> bool {
        match age {
            CatalogAge::Basic => true,
            CatalogAge::Adult => self.adult,
            CatalogAge::ProAdult => self.pro_adult,
        }
    }
}
