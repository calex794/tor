//! Installed PostgreSQL acceptance: use the real app role and no SQL fallback
//! inside the fixed-snapshot parity oracle.
use super::*;
use crate::domain::editorial::HomeCard;
use crate::domain::home_pacing::{CampaignTarget, Evidence, PacingSnapshot};
use crate::services::home::HomeShelfStore;
use sha2::{Digest, Sha256};
use sqlx::postgres::PgPoolOptions;
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::{PgEditorial, home::cards_from_rows};

struct Fixture {
    pool: PgPool,
    prefix: String,
    admin: Viewer,
    reader: Viewer,
    ids: Vec<i64>,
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
    async fn new() -> Self {
        let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL required");
        assert!(
            url.starts_with("postgresql://tor_app:")
                && url.ends_with("@127.0.0.1:5432/tor_ci")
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
        assert_eq!(authority, ("tor_ci".into(), "tor_app".into()));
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
             WHERE ord<=320 OR ord BETWEEN 321 AND 330",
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

    async fn revision(&self) -> i64 {
        sqlx::query_scalar("SELECT revision FROM home_rank_epoch WHERE singleton")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn clean(self) {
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

type CandidateRow = (
    i64,
    String,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i16>,
    Option<i64>,
    bool,
    i64,
    i64,
);

fn candidate_rows(rows: &[PgRow]) -> Vec<CandidateRow> {
    let mut keys: Vec<CandidateRow> = rows
        .iter()
        .map(|r| {
            (
                r.get("book_id"),
                r.get("title"),
                r.get("owner_user_id"),
                r.get("campaign_id"),
                r.get("revision"),
                r.get("priority"),
                r.get("daily_view_target"),
                r.get("pacing_eligible"),
                r.get("bucket"),
                r.get("now_epoch"),
            )
        })
        .collect();
    keys.sort_unstable_by_key(|r| r.0);
    keys
}

fn card_keys(cards: Vec<HomeCard>) -> Vec<(i64, String, Option<(i64, i64)>)> {
    cards
        .into_iter()
        .map(|c| match c {
            HomeCard::Organic { book_id, title } => (book_id, title, None),
            HomeCard::Editorial(c) => {
                (c.book_id, c.title, Some((c.campaign_id, c.revision)))
            }
        })
        .collect()
}

fn pacing_from_rows(rows: &[CandidateRow]) -> PacingSnapshot {
    let records = rows
        .iter()
        .filter_map(|row| {
            if !row.7 {
                return None;
            }
            let target = CampaignTarget {
                book_id: row.0,
                campaign_id: row.3?,
                revision: row.4?,
                daily_views: u64::try_from(row.6?).ok()?,
            };
            let evidence = Evidence {
                campaign_id: target.campaign_id,
                book_id: target.book_id,
                until_epoch: (row.9 - 900) / 3600 * 3600,
                checked_at_epoch: row.9,
                observed_views: Some(0),
            };
            Some((target, evidence))
        })
        .collect();
    PacingSnapshot::new(records).unwrap()
}

async fn parity(
    fixture: &Fixture,
    generation: &Generation,
    viewer: Option<&Viewer>,
) -> Vec<CandidateRow> {
    let mut tx = fixture.pool.begin().await.unwrap();
    limits(&mut tx, true).await.unwrap();
    let expected = PgEditorial::sql_home_rows_in(&mut tx, viewer).await.unwrap();
    let actual = read_generation(&mut tx, generation, viewer)
        .await
        .expect("M9b error must not be hidden by fallback")
        .expect("M9b must serve this exact generation");
    let keys = candidate_rows(&expected);
    assert_eq!(candidate_rows(&actual), keys, "full candidate/receipt parity");
    let pacing = pacing_from_rows(&keys);
    assert_eq!(
        card_keys(cards_from_rows(actual, Some(&pacing)).unwrap()),
        card_keys(cards_from_rows(expected, Some(&pacing)).unwrap()),
        "exact ordered A4 output"
    );
    tx.commit().await.unwrap();
    keys
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_rank_pg_exact_rows_authority_and_refresh() {
    let fixture = Fixture::new().await;
    let generation = snapshot::load(&fixture.pool).await.unwrap();
    let guest = parity(&fixture, &generation, None).await;
    assert_eq!(guest.len(), model::MAX_CANDIDATES);
    assert_eq!(guest.iter().filter(|row| row.3.is_some()).count(), 256);
    let basic = parity(&fixture, &generation, Some(&fixture.reader)).await;
    assert_eq!(basic, guest);
    let invalid = Viewer {
        user_id: fixture.reader.user_id,
        session_digest: [0; 32],
    };
    assert!(parity(&fixture, &generation, Some(&invalid)).await.is_empty());

    sqlx::query("UPDATE users SET adult_enabled=true WHERE id=$1")
        .bind(fixture.reader.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let adult = parity(&fixture, &generation, Some(&fixture.reader)).await;
    assert_ne!(adult.iter().map(|r| r.0).collect::<Vec<_>>(), basic.iter().map(|r| r.0).collect::<Vec<_>>());
    sqlx::query("INSERT INTO user_level_grants(user_id,level,source,source_ref_id) VALUES($1,'pro_adult','moderation',NULL)")
        .bind(fixture.reader.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET adult_enabled=false WHERE id=$1")
        .bind(fixture.reader.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let pro = parity(&fixture, &generation, Some(&fixture.reader)).await;
    assert_ne!(pro.iter().map(|r| r.0).collect::<Vec<_>>(), adult.iter().map(|r| r.0).collect::<Vec<_>>());

    let hidden: Vec<i64> = pro.iter().take(70).map(|row| row.0).collect();
    for count in [1, 70] {
        sqlx::query(
            "INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision,expires_at)
             SELECT $1,bid,true,1,now()+interval '1 hour' FROM unnest($2::bigint[]) AS b(bid)
             ON CONFLICT(user_id,book_id) DO NOTHING",
        )
        .bind(fixture.reader.user_id)
        .bind(&hidden[..count])
        .execute(&fixture.pool)
        .await
        .unwrap();
        let actual = parity(&fixture, &generation, Some(&fixture.reader)).await;
        assert!(actual.iter().all(|row| !hidden[..count].contains(&row.0)));
    }

    let target = guest
        .iter()
        .find(|row| row.3.is_some() && fixture.ids.binary_search(&row.0).is_ok())
        .unwrap();
    let book = target.0;
    let campaign = target.3.unwrap();
    let before = fixture.revision().await;
    sqlx::query("UPDATE books SET title='Ranked live metadata' WHERE id=$1")
        .bind(book)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let mut tx = fixture.pool.begin().await.unwrap();
    sqlx::query("SELECT set_config('tor.editorial_session',encode($1::bytea,'hex'),true)")
        .bind(fixture.admin.session_digest.as_slice())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE editorial_campaigns SET daily_view_target=750,revision=revision+1,updated_at=now() WHERE id=$1")
        .bind(campaign)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(fixture.revision().await, before);
    let live = parity(&fixture, &generation, None).await;
    let row = live.iter().find(|r| r.0 == book).unwrap();
    assert_eq!(row.1, "Ranked live metadata");
    assert_eq!(row.4, Some(target.4.unwrap() + 1));
    assert_eq!(row.6, Some(750));

    // Hold commits after the old numeric generation. It must not be reused.
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(book)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let mut tx = fixture.pool.begin().await.unwrap();
    limits(&mut tx, true).await.unwrap();
    assert!(
        read_generation(&mut tx, &generation, None)
            .await
            .unwrap()
            .is_none()
    );
    tx.commit().await.unwrap();
    let refreshed = snapshot::load(&fixture.pool).await.unwrap();
    assert!(parity(&fixture, &refreshed, None).await.iter().all(|r| r.0 != book));

    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE token_hash=$1")
        .bind(fixture.reader.session_digest.as_slice())
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert!(
        parity(&fixture, &refreshed, Some(&fixture.reader))
            .await
            .is_empty()
    );

    let store = PgEditorial::new_with_ranked_home(fixture.pool.clone());
    let cache = store.home_rank.as_ref().unwrap();
    // Cold read must initiate one refresh and explicitly report unavailable.
    assert!(matches!(cache.rows(&fixture.pool, None).await, Err(EditorialError::Unavailable)));
    {
        let state = tokio::time::timeout(Duration::from_secs(10), cache.slot.lock())
            .await
            .expect("refresh deadline");
        assert!(state.current.is_some(), "refresh must actually publish");
        // Holding the slot deterministically prevents the optimized path.
        // The public serving call must return through the original live SQL.
        assert!(matches!(cache.rows(&fixture.pool, None).await, Err(EditorialError::Unavailable)));
        let cards = tokio::time::timeout(Duration::from_secs(5), store.home_cards(None))
            .await
            .expect("fallback must not wait on refresh lock")
            .unwrap();
        assert_eq!(cards.len(), 40);
        assert!(cards.iter().all(|card| card.book_id() != book));
    }
    assert_eq!(cache.rows(&fixture.pool, None).await.unwrap().len(), model::MAX_CANDIDATES);
    fixture.clean().await;
}
