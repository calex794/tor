//! Installed PostgreSQL acceptance: exact candidate parity and serving fallback.
use super::super::PgEditorial;
use super::*;
use crate::services::home::HomeShelfStore;

mod compare;
mod concurrency;
mod fixture;
mod inversion;
mod journal;
mod publication;
mod retention;

use compare::{parity, tiers};
use fixture::Fixture;

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_rank_pg_exact_rows_authority_and_refresh() {
    let fixture = Fixture::new().await;
    let generation = snapshot::load(&fixture.pool).await.unwrap();
    let guest = parity(&fixture, &generation, None).await;
    assert_eq!(guest.len(), model::MAX_CANDIDATES);
    assert_eq!(guest.iter().filter(|row| row.3.is_some()).count(), 256);
    let basic = parity(&fixture, &generation, Some(&fixture.reader)).await;
    assert_eq!(basic.len(), model::MAX_CANDIDATES);
    assert_eq!(tiers(&fixture, &guest).await, ["basic"]);
    assert_eq!(tiers(&fixture, &basic).await, ["basic"]);
    let invalid = Viewer {
        user_id: fixture.reader.user_id,
        session_digest: [0; 32],
    };
    assert!(parity(&fixture, &generation, Some(&invalid))
        .await
        .is_empty());

    sqlx::query("UPDATE users SET adult_enabled=true WHERE id=$1")
        .bind(fixture.reader.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let adult = parity(&fixture, &generation, Some(&fixture.reader)).await;
    assert_eq!(tiers(&fixture, &adult).await, ["adult", "basic"]);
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
    assert_eq!(tiers(&fixture, &pro).await, ["adult", "basic", "pro_adult"]);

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

    // Update every fixture's metadata/receipt. A real 5-minute rotation
    // boundary may move the selected IDs; no assertion compares different
    // transactions' wall clocks or assumes a particular winning rotation.
    let before = fixture.revision().await;
    sqlx::query("UPDATE books SET title='Ranked live metadata' WHERE id=ANY($1::bigint[])")
        .bind(&fixture.ids)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let mut tx = fixture.pool.begin().await.unwrap();
    sqlx::query("SELECT set_config('tor.editorial_session',encode($1::bytea,'hex'),true)")
        .bind(fixture.admin.session_digest.as_slice())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE editorial_campaigns SET daily_view_target=750,revision=revision+1,updated_at=now() WHERE book_id=ANY($1::bigint[]) AND slot='home_promo_strip'")
        .bind(&fixture.ids)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(fixture.revision().await, before);
    let live = parity(&fixture, &generation, None).await;
    let row = live
        .iter()
        .find(|row| row.3.is_some() && fixture.ids.binary_search(&row.0).is_ok())
        .expect("live fixture campaign selected");
    assert_eq!(row.1, "Ranked live metadata");
    assert_eq!(row.4, Some(2));
    assert_eq!(row.6, Some(750));
    let book = row.0;

    // Hold commits after the old numeric generation. It must not be reused.
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(book)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let mut tx = fixture.pool.begin().await.unwrap();
    limits(&mut tx, true).await.unwrap();
    assert!(read_generation(&mut tx, &generation, None)
        .await
        .unwrap()
        .is_none());
    tx.commit().await.unwrap();
    let refreshed = snapshot::load(&fixture.pool).await.unwrap();
    assert!(parity(&fixture, &refreshed, None)
        .await
        .iter()
        .all(|r| r.0 != book));

    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE token_hash=$1")
        .bind(fixture.reader.session_digest.as_slice())
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert!(parity(&fixture, &refreshed, Some(&fixture.reader))
        .await
        .is_empty());

    let store = PgEditorial::new_with_ranked_home(fixture.pool.clone());
    let cache = store.home_rank.as_ref().unwrap();
    // Cold read must initiate one refresh and explicitly report unavailable.
    assert!(matches!(
        cache.rows(&fixture.pool, None).await,
        Err(EditorialError::Unavailable)
    ));
    {
        let refresh = tokio::time::timeout(Duration::from_secs(10), cache.refresh_gate.lock())
            .await
            .expect("refresh deadline");
        drop(refresh);
        let state = cache.slot.lock().await;
        assert!(state.current.is_some(), "refresh must actually publish");
        // Holding the slot deterministically prevents the optimized path.
        // The public serving call must return through the original live SQL.
        assert!(matches!(
            cache.rows(&fixture.pool, None).await,
            Err(EditorialError::Unavailable)
        ));
        let cards = tokio::time::timeout(Duration::from_secs(5), store.home_cards(None))
            .await
            .expect("fallback must not wait on refresh lock")
            .unwrap();
        assert_eq!(cards.len(), 40);
        assert!(cards.iter().all(|card| card.book_id() != book));
    }
    assert_eq!(
        cache.rows(&fixture.pool, None).await.unwrap().len(),
        model::MAX_CANDIDATES
    );
    fixture.clean().await;
}
