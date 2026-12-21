//! Bounded A-owned cleanup. No identity labels or reset/session secrets in logs.
use super::PgAccounts;

impl PgAccounts {
    /// Keep IP for at most 30 days and anonymous login-event facts for 90 days.
    /// Run repeatedly in bounded batches; parallel workers skip locked rows.
    pub async fn prune_security_data(&self) -> Result<(), sqlx::Error> {
        self.prune_security_batch().await.map(|_| ())
    }

    /// Count directly changed rows only. Each statement commits independently.
    pub async fn prune_security_batch(&self) -> Result<u64, sqlx::Error> {
        let mut rows = 0;
        let result = sqlx::query("WITH batch AS (SELECT session_id FROM account_login_events
            WHERE created_at<now()-INTERVAL '30 days' AND verified_ip IS NOT NULL
            ORDER BY created_at LIMIT 1000 FOR UPDATE SKIP LOCKED)
            UPDATE account_login_events e SET verified_ip=NULL FROM batch b WHERE e.session_id=b.session_id")
            .execute(self.pool()).await?;
        rows += result.rows_affected();
        let result = sqlx::query("WITH batch AS (SELECT session_id FROM account_login_events
            WHERE created_at<now()-INTERVAL '90 days' ORDER BY created_at LIMIT 1000 FOR UPDATE SKIP LOCKED)
            DELETE FROM account_login_events e USING batch b WHERE e.session_id=b.session_id")
            .execute(self.pool()).await?;
        rows += result.rows_affected();
        // Account-visible security events use the existing 90-day horizon.
        let result = sqlx::query(
            "WITH batch AS (
                SELECT id FROM account_security_events
                WHERE created_at<now()-INTERVAL '90 days'
                ORDER BY created_at,id LIMIT 1000 FOR UPDATE SKIP LOCKED
             )
             DELETE FROM account_security_events e USING batch b WHERE e.id=b.id",
        )
        .execute(self.pool())
        .await?;
        rows += result.rows_affected();
        let result = sqlx::query("WITH batch AS (SELECT token_hash FROM password_reset_tokens
            WHERE expires_at<now()-INTERVAL '2 days' ORDER BY expires_at LIMIT 1000 FOR UPDATE SKIP LOCKED)
            DELETE FROM password_reset_tokens t USING batch b WHERE t.token_hash=b.token_hash")
            .execute(self.pool()).await?;
        rows += result.rows_affected();
        // Separate failed-login observations have a shorter, bounded lifetime.
        let result = sqlx::query(
            "WITH batch AS (
            SELECT id FROM auth_login_observations
            WHERE observed_at < now()-INTERVAL '7 days'
            ORDER BY observed_at, id LIMIT 1000 FOR UPDATE SKIP LOCKED
        )
        DELETE FROM auth_login_observations o USING batch b WHERE o.id=b.id",
        )
        .execute(self.pool())
        .await?;
        rows += result.rows_affected();
        let result = sqlx::query("WITH batch AS (SELECT key_hash FROM auth_attempts
            WHERE period_started<now()-INTERVAL '1 day' ORDER BY period_started LIMIT 1000 FOR UPDATE SKIP LOCKED)
            DELETE FROM auth_attempts t USING batch b WHERE t.key_hash=b.key_hash")
            .execute(self.pool()).await?;
        rows += result.rows_affected();
        // Expired spray sources cascade-delete their distinct target set.
        // Limit each cleanup batch and skip rows held by live login transactions.
        let result = sqlx::query(
            "WITH batch AS (
               SELECT scope,source_key FROM auth_spray_windows
               WHERE touched_at < clock_timestamp()-INTERVAL '1 day'
               ORDER BY touched_at LIMIT 1000 FOR UPDATE SKIP LOCKED
             )
             DELETE FROM auth_spray_windows w USING batch b
             WHERE w.scope=b.scope AND w.source_key=b.source_key",
        )
        .execute(self.pool())
        .await?;
        rows += result.rows_affected();
        // AB-08: old actor windows cascade-delete their admitted command keys.
        // Bounded batch and SKIP LOCKED preserve live writers and short locks.
        let result = sqlx::query(
            "WITH batch AS (
                 SELECT scope,actor_id FROM scoped_action_windows
                 WHERE touched_at < clock_timestamp()-INTERVAL '1 day'
                 ORDER BY touched_at LIMIT 1000 FOR UPDATE SKIP LOCKED
             )
             DELETE FROM scoped_action_windows w USING batch b
             WHERE w.scope=b.scope AND w.actor_id=b.actor_id",
        )
        .execute(self.pool())
        .await?;
        rows += result.rows_affected();
        rows += self.prune_registration_mail_sources().await?;
        rows += self.prune_registration_resend_requests().await?;
        rows += self.prune_password_reset_mail_requests().await?;
        Ok(rows)
    }
}
