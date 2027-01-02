//! Retained collectors run only against the explicitly installed pre-barrier baseline with anonymous observation tables.
use sqlx::{postgres::PgConnectOptions, PgPool};
use std::str::FromStr;

pub fn url(variable: &str, role: &str) -> String {
    let url = std::env::var(variable).expect("explicit legacy analytics fixture URL");
    let options = PgConnectOptions::from_str(&url).expect("valid fixture connection options");
    assert_eq!(options.get_host(), "127.0.0.1");
    assert_eq!(options.get_port(), 5432);
    assert_eq!(options.get_database(), Some("tor_ci_legacy_analytics"));
    assert_eq!(options.get_username(), role);
    url
}

pub async fn assert_schema(pool: &PgPool) {
    let (database, exact_ledger, primitives, barrier, reader_fence): (
        String,
        bool,
        bool,
        bool,
        bool,
    ) = sqlx::query_as(
        "SELECT current_database()::text,
           count(*)=203 AND bool_and(success)
             AND count(*) FILTER (WHERE version<=202611163827)=192
             AND max(version) FILTER (WHERE version<=202611163827)=202611163827
             AND array_agg(version ORDER BY version) FILTER (WHERE version>202611163827)
                 =ARRAY[202999100310,202999100311,202999100312,202999100314,202999100834,202999219564,202999220207,202999230102,202999230103,202999230104,202999230105]::bigint[],
           to_regclass('public.rec_analytics_invalidations') IS NOT NULL
           AND to_regclass('public.book_related_directed_links') IS NOT NULL
           AND to_regclass('public.book_creator_promo') IS NOT NULL,
           to_regprocedure('public.rec_retire_analytics_batch(integer)') IS NOT NULL
           OR EXISTS(SELECT 1 FROM pg_trigger WHERE tgname='retired_collection_write_fence'),
           EXISTS(SELECT 1 FROM pg_constraint
                  WHERE conname='books_guest_read_rollout_closed'
                    AND conrelid='public.books'::regclass AND convalidated)
         FROM public._sqlx_migrations",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(database, "tor_ci_legacy_analytics");
    assert!(
        exact_ledger,
        "exact 192 historical migrations plus eleven explicitly reviewed compatibility migrations"
    );
    assert!(
        reader_fence,
        "historical fixture cannot activate restricted reading"
    );
    assert!(
        primitives,
        "the explicit pre-barrier baseline with anonymous observation tables includes invalidation primitives"
    );
    assert!(
        !barrier,
        "positive collector tests must never bypass installed retirement fences"
    );
}
