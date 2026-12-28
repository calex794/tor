//! Real app-role catalogue and session fixture; disposable PostgreSQL only.
use super::*;
use sha2::{Digest, Sha256};
use sqlx::postgres::PgPoolOptions;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) struct Fixture {
    pub(super) pool: PgPool,
    pub(super) prefix: String,
    pub(super) admin: Viewer,
    pub(super) reader: Viewer,
    pub(super) ids: Vec<i64>,
}

async fn user(pool: &PgPool, name: &str) -> Viewer {
    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'Ranked home fixture','$argon2id$fixture') RETURNING id",
    )
    .bind(format!("{name}@example.invalid"))
    .fetch_one(pool)
    .await
    .unwrap();
    let session_digest: [u8; 32] = Sha256::digest(name.as_bytes()).into();
    sqlx::query(
        "INSERT INTO sessions(token_hash,user_id,expires_at)
         VALUES($1,$2,now()+interval '1 hour')",
    )
    .bind(session_digest.as_slice())
    .bind(user_id)
    .execute(pool)
    .await
    .unwrap();
    Viewer {
        user_id,
        session_digest,
    }
}

impl Fixture {
    pub(super) async fn new() -> Self {
        let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL required");
        assert!(
            url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci")
        );
        let pool = PgPoolOptions::new()
            .max_connections(6)
            .acquire_timeout(Duration::from_secs(3))
            .connect(&url)
            .await
            .unwrap();
        let authority: (String, String) =
            sqlx::query_as("SELECT current_database()::text,current_user::text")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(authority, ("tor_ci".to_owned(), "tor_app".to_owned()));
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let prefix = format!("ci:home-rank:{stamp}:");
        let admin = user(&pool, &format!("home-rank-admin-{stamp}")).await;
        let reader = user(&pool, &format!("home-rank-reader-{stamp}")).await;
        sqlx::query("INSERT INTO account_roles(user_id,role) VALUES($1,'administrator')")
            .bind(admin.user_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO rec_preference_accounts(user_id) VALUES($1)")
            .bind(reader.user_id)
            .execute(&pool)
            .await
            .unwrap();
        let mut ids: Vec<i64> = sqlx::query_scalar(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level,
                               owner_user_id,created_at)
             SELECT $1||g::text,'ru','Ranked home '||g::text,'public',
                    CASE WHEN g%20=0 THEN 'pro_adult' WHEN g%20=1 THEN 'adult' ELSE 'basic' END,
                    CASE WHEN g%4=0 THEN $2::bigint WHEN g%4=1 THEN $3::bigint ELSE NULL END,
                    now()-g*interval '1 minute'
             FROM generate_series(1,720) g RETURNING id",
        )
        .bind(&prefix)
        .bind(admin.user_id)
        .bind(reader.user_id)
        .fetch_all(&pool)
        .await
        .unwrap();
        ids.sort_unstable();
        assert_eq!(ids.len(), 720);

        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SELECT set_config('tor.editorial_session',encode($1::bytea,'hex'),true)")
            .bind(admin.session_digest.as_slice())
            .execute(&mut *tx)
            .await
            .unwrap();
        // More than 256 active assignments, duplicate campaigns, and varied
        // owners/tiers exercise both rotation and source exclusion.
        sqlx::query(
            "INSERT INTO editorial_campaigns(book_id,slot,status,starts_at,ends_at,priority,
                                             revision,created_by,updated_at,daily_view_target)
             SELECT bid,'home_promo_strip','active',now()-interval '3 days',
                    now()+interval '1 day',(ord%100)::smallint,1,$2,
                    now()-interval '3 days',500
             FROM unnest($1::bigint[]) WITH ORDINALITY AS b(bid,ord)
             WHERE ord<=330",
        )
        .bind(&ids)
        .bind(admin.user_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO editorial_campaigns(book_id,slot,status,starts_at,ends_at,priority,
                                             revision,created_by)
             SELECT bid,'home_promo_strip','active',now()-interval '1 day',
                    now()+interval '1 day',0,1,$2
             FROM unnest($1::bigint[]) AS b(bid)",
        )
        .bind(&ids[..10])
        .bind(admin.user_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        Self {
            pool,
            prefix,
            admin,
            reader,
            ids,
        }
    }

    pub(super) async fn revision(&self) -> i64 {
        sqlx::query_scalar("SELECT revision FROM home_rank_epoch WHERE singleton")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    pub(super) async fn clean(self) {
        let prefix = format!("{}%", self.prefix);
        sqlx::query("UPDATE books SET admin_hold=true WHERE source_identity LIKE $1 AND owner_user_id IS NOT NULL")
            .bind(&prefix)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM books WHERE source_identity LIKE $1 AND owner_user_id IS NULL")
            .bind(&prefix)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM rec_preference_accounts WHERE user_id=$1")
            .bind(self.reader.user_id)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM user_level_grants WHERE user_id=$1")
            .bind(self.reader.user_id)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM account_roles WHERE user_id=$1")
            .bind(self.admin.user_id)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE sessions SET revoked_at=now() WHERE user_id=ANY($1::bigint[])")
            .bind([self.admin.user_id, self.reader.user_id].as_slice())
            .execute(&self.pool)
            .await
            .unwrap();
        self.pool.close().await;
    }
}
