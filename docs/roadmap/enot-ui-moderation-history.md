# ENOT-UI-MOD-02 — specialized moderation screens and author issues

- Journal and per-book/cover/registration history use readable UTC timestamps, with original Unix fallback for out-of-range values. Preserve exact cursor, filters, escaping, role boundaries and underlying events.
- Overdue signals are read-only cards with existing queue destinations and 24/72-hour caveat. Package cover moderation reuses existing record/forms and mandatory confirmation checkbox, without changing its distinct approval flow.
- Author/team text issues use common cards, explicit filter selection and Russian labels. Preserve current issue status as the selected option, instead of always defaulting to new. Existing ownership and revision checks remain.
- Reuse the no-JS PG browser for three authorized specialized GETs on 390/1440 light/dark, selected filters, navigation and denial after role revocation. Unit tests cover UTC fallback and all four selected issue statuses.
- Pending: CI, populated author issue and history screenshots, actual manual visual review. No deployment.
