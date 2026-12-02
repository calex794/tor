//! One administrative entry point for the distinct FLOW sources.
pub(crate) fn links(days: i32) -> String {
    let days = if [1, 7, 30, 90].contains(&days) {
        days
    } else {
        7
    };
    format!(
        r#"<p class="admin-report-back"><a href="/odmen/audience?days={days}">← К сводке аудитории</a></p>"#
    )
}
