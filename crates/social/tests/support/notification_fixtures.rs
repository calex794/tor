use sqlx::PgPool;
use tor_social::repositories::notifications::PgNotifications;

// Earlier suites share the disposable CI database and can publish chapters.
// Drain their ready work through the actual consumers before creating a new
// fixture, so exact worker counts below refer to that fixture, not old roots.
pub(super) async fn drain_prior_fixture_notifications(pool: &PgPool) {
    let repo = PgNotifications::new(pool.clone());
    for _ in 0..100 {
        let releases = repo.fanout_chapter_releases(100).await.unwrap();
        let notices = repo.deliver_pending(100).await.unwrap();
        if releases == 0 && notices == 0 {
            return;
        }
    }
    panic!("prior fixture notification backlog did not drain within the bound");
}
