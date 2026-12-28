//! Dense numeric candidate inputs; no titles, credentials or authorization cache.
pub const MAX_CANDIDATES: usize = 512;
pub const EDITORIAL_LIMIT: usize = 256;
pub const WALK_STRIDE: u64 = 192;

#[derive(Clone, Copy, Debug)]
pub struct Book {
    pub id: u64,
    pub created: u64,
    // Zero = no live campaign; otherwise the already resolved winning ID.
    pub campaign: u64,
    pub tier: u8,
    pub audience: u8,
    pub public: bool,
    pub pending_deletion: bool,
}

impl Book {
    pub fn eligible(self, level: u8) -> bool {
        self.public
            && !self.pending_deletion
            && self.tier <= level
            && ((self.tier == 0 && self.audience == 0)
                || (self.tier <= 2 && self.tier > 0 && self.audience <= 1))
    }
}

#[cfg(test)]
pub struct Viewer {
    pub level: u8,
    pub valid: bool,
    pub all_hidden: bool,
    pub hidden: Vec<usize>,
    pub bucket: u64,
}

#[cfg(test)]
impl Viewer {
    pub fn allows(&self, index: usize) -> bool {
        self.valid && !self.all_hidden && self.hidden.binary_search(&index).is_err()
    }
}

#[cfg(test)]
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub editorial: Vec<usize>,
    pub organic: Vec<usize>,
}
