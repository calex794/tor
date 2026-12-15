use sqlx::postgres::PgPoolOptions;
use std::time::Duration;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");


/// Session defaults for the dedicated operator migrator, not the web pool.
/// Initialize every physical connection, including SQLx replacements. Do not
/// change already-applied migration files (their checksums are permanent).
pub fn migration_pool_options() -> PgPoolOptions {
    PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(5))
        .after_connect(|connection, _| {
            Box::pin(async move {
                sqlx::query(
                    "SELECT set_config('lock_timeout', '2s', false),\n                     set_config('statement_timeout', '5min', false)",
                )
                .execute(connection)
                .await?;
                Ok(())
            })
        })
}

#[cfg(test)]
mod tests {
    use super::MIGRATOR;
    #[test]
    fn pins_nine_donor_migrations_and_one_cover_extension() {
        assert!(MIGRATOR.migrations.len() >= 10);
        assert_eq!(MIGRATOR.migrations[0].version, 202610120001);
        assert_eq!(MIGRATOR.migrations[8].version, 202610130003);
        assert_eq!(MIGRATOR.migrations[9].version, 202610260001);
        assert!(MIGRATOR
            .migrations
            .windows(2)
            .all(|versions| versions[0].version < versions[1].version));
    }
}
