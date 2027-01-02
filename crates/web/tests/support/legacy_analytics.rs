//! Positive legacy report regressions use only the explicit pre-barrier fixture database.
use std::process::Command;

pub fn url() -> String {
    let url = std::env::var("LEGACY_ANALYTICS_DATABASE_URL")
        .expect("explicit legacy analytics database required");
    let parsed = reqwest::Url::parse(&url).expect("isolated fixture database URL");
    assert_eq!(parsed.scheme(), "postgresql");
    assert_eq!(parsed.host_str(), Some("127.0.0.1"));
    assert_eq!(parsed.port(), Some(5432));
    assert_eq!(parsed.username(), "tor_app");
    assert_eq!(parsed.path(), "/tor_ci_legacy_analytics");
    assert!(parsed.query().is_none() && parsed.fragment().is_none());
    let output = Command::new("psql")
        .args(["-X", "-A", "-t", "-q", "-v", "ON_ERROR_STOP=1", "--dbname", &url, "--command"])
        .arg(
            "SELECT current_database()='tor_ci_legacy_analytics' AND current_user='tor_app'
             AND (SELECT count(*)=203 AND bool_and(success)
                        AND count(*) FILTER (WHERE version<=202611163827)=192
                        AND max(version) FILTER (WHERE version<=202611163827)=202611163827
                        AND array_agg(version ORDER BY version) FILTER (WHERE version>202611163827)
                            =ARRAY[202999100310,202999100311,202999100312,202999100314,202999100834,202999219564,202999220207,202999230102,202999230103,202999230104,202999230105]::bigint[]
                  FROM _sqlx_migrations)
             AND EXISTS(SELECT 1 FROM pg_constraint
                        WHERE conname='books_guest_read_rollout_closed'
                          AND conrelid='public.books'::regclass AND convalidated)
             AND to_regclass('public.rec_analytics_invalidations') IS NOT NULL
             AND to_regclass('public.book_related_directed_links') IS NOT NULL
             AND to_regclass('public.book_creator_promo') IS NOT NULL
             AND to_regprocedure('public.rec_retire_analytics_batch(integer)') IS NULL
             AND NOT EXISTS(SELECT 1 FROM pg_trigger WHERE tgname='retired_collection_write_fence')",
        )
        .output()
        .expect("legacy PostgreSQL boundary proof");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "t");
    url
}
