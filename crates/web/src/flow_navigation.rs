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

// One report or duration projection at a time across cloned routers.
// Immediate refusal avoids queues and reserves the pool for normal traffic.
static REPORT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

pub(crate) fn admit() -> Option<tokio::sync::SemaphorePermit<'static>> {
    REPORT.try_acquire().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn concurrent_reports_do_not_queue_and_cancellation_returns_capacity() {
        let held = admit().unwrap();
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..20 {
            tasks.spawn(async { admit().is_none() });
        }
        while let Some(result) = tasks.join_next().await {
            assert!(result.unwrap());
        }
        drop(held);
        assert!(admit().is_some());
    }
}
