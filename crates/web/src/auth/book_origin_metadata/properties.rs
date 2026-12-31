//! Data for the shared Book properties render; no permissions of its own.
#[derive(Default)]
pub(super) struct Properties {
    pub(super) titles: String,
    pub(super) description: String,
    pub(super) origin: String,
    pub(super) sources: String,
    pub(super) cover: String,
    pub(super) guest: String,
    pub(super) price: String,
    pub(super) opening: String,
    pub(super) schedule_panel: String,
    pub(super) queue: String,
    pub(super) owner: bool,
    pub(super) team: String,
    pub(super) age: String,
    pub(super) cover_default: bool,
    pub(super) selected_tab: Option<&'static str>,
}
