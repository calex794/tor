//! Installed PG expiry and matched-cohort regression, using historical fixture timestamps.
use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn matched_cohort_preserves_final_bits_and_exposes_gaps() {
    let f = Fixture::new(1).await;
    let health = PgExposureHealth::new(f.pool.clone());
    let now = health.clock_ms().await.unwrap();
    let bucket = now - now % 3_600_000 - 7_200_000;
    let issued = bucket + 10_000;
    let keys = Keyring::new(Key::new(17, [17; 32]).unwrap(), None).unwrap();
    let cards = [f.card(0); 4];
    let (_, page) = keys.issue(issued, &cards).unwrap();
    let shard = i16::from(page.digest[0] % 16);
    let mut tx = f.pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO public.flow_engine_pages(digest,shard,key_id,nonce,manifest,cards,
         issued_ms,expires_ms,last_ordinal,pending_count) VALUES($1,$2,$3,$4,$5,4,$6,$7,1,1)",
    )
    .bind(page.digest.as_slice())
    .bind(shard)
    .bind(i64::from(page.key_id))
    .bind(page.nonce.as_slice())
    .bind(&page.manifest)
    .bind(page.issued_ms)
    .bind(page.expires_ms)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO public.flow_engine_receipts(page,sequence,ordinal,request_digest,
         accepted_ms,rendered,viewed,clicked) VALUES($1,1,1,$2,$3,$4,$5,$6)",
    )
    .bind(page.digest.as_slice())
    .bind([19_u8; 32].as_slice())
    .bind(issued + 1000)
    .bind(3_u128.to_le_bytes().as_slice())
    .bind(1_u128.to_le_bytes().as_slice())
    .bind(2_u128.to_le_bytes().as_slice())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE public.flow_engine_capacity SET live_cards=live_cards+4,
         pending_receipts=pending_receipts+1 WHERE shard=$1",
    )
    .bind(shard)
    .execute(&mut *tx)
    .await
    .unwrap();
    seed_legacy(&mut tx, &page.digest, f.books[0], bucket).await;
    tx.commit().await.unwrap();

    let store = PgFlowEngine::new(f.pool.clone());
    assert!(store.capacity_reconciled().await.unwrap());
    assert!(!store.reap_next(30_000).await.unwrap());
    assert!(
        !store
            .cohort_closed_hour(bucket, &f.books)
            .await
            .unwrap()
            .settled
    );
    f.store.prune().await.unwrap();
    assert!(store.project_next().await.unwrap());
    assert!(store.reap_next(30_000).await.unwrap());
    assert!(!store.reap_next(30_000).await.unwrap());
    let result = store.cohort_closed_hour(bucket, &f.books).await.unwrap();
    assert_eq!(
        (
            result.selected,
            result.matched,
            result.missing,
            result.boundary,
            result.mismatched
        ),
        (4, 2, 1, 1, 1)
    );
    assert_eq!(
        (
            result.legacy_rendered,
            result.legacy_views,
            result.legacy_clicks
        ),
        (1, 1, 0)
    );
    assert_eq!(
        (
            result.compact_rendered,
            result.compact_views,
            result.compact_clicks
        ),
        (2, 1, 1)
    );
    assert_eq!(result.legacy_opportunities, 2);
    assert!(result.settled);
    assert!(store.capacity_reconciled().await.unwrap());
    let links: i64 =
        sqlx::query_scalar("SELECT count(*) FROM public.flow_engine_shadow_links WHERE page=$1")
            .bind(page.digest.as_slice())
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(links, 0);
    sqlx::query("DELETE FROM public.flow_engine_shadow_hourly WHERE book_id=$1")
        .bind(f.books[0])
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.flow_engine_hourly WHERE book_id=$1")
        .bind(f.books[0])
        .execute(&f.pool)
        .await
        .unwrap();
    f.cleanup().await;
}

async fn seed_legacy(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    page: &Tag,
    book: i64,
    bucket: i64,
) {
    for index in 0_i16..4 {
        let (_, proof) = tor_recommendations::services::exposure::issue(CardObservation {
            book_id: book,
            surface: ExposureSurface::Home,
            editorial: None,
        })
        .unwrap();
        sqlx::query(
            "INSERT INTO public.flow_engine_shadow_links(page,ordinal,legacy_digest,book_id,
             surface,campaign_id,campaign_revision,slot) VALUES($1,$2,$3,$4,'home',0,0,'')",
        )
        .bind(page.as_slice())
        .bind(index)
        .bind(proof.digest.as_slice())
        .bind(book)
        .execute(&mut **tx)
        .await
        .unwrap();
        if index == 3 {
            continue;
        }
        let old_bucket = if index == 2 {
            bucket - 3_600_000
        } else {
            bucket
        };
        let stamp = if index == 2 { bucket - 1 } else { bucket + 1 };
        sqlx::query(
            "INSERT INTO public.flow_observation_proofs(digest,book_id,surface,bucket,issued_at,
             expires_at,rendered,viewed) VALUES($1,$2,'home',
             to_timestamp($3::bigint::double precision/1000),
             to_timestamp($4::bigint::double precision/1000),
             to_timestamp($4::bigint::double precision/1000)+interval '15 minutes',$5,$6)",
        )
        .bind(proof.digest.as_slice())
        .bind(book)
        .bind(old_bucket)
        .bind(stamp)
        .bind(index != 1)
        .bind(index == 0)
        .execute(&mut **tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO public.flow_observation_hourly(bucket,book_id,surface,opportunities,rendered,views)
             VALUES(to_timestamp($1::bigint::double precision/1000),$2,'home',1,$3,$4)
             ON CONFLICT(bucket,book_id,surface,campaign_id,slot) DO UPDATE SET
             opportunities=flow_observation_hourly.opportunities+1,
             rendered=flow_observation_hourly.rendered+EXCLUDED.rendered,
             views=flow_observation_hourly.views+EXCLUDED.views",
        )
        .bind(old_bucket)
        .bind(book)
        .bind(i64::from(index != 1))
        .bind(i64::from(index == 0))
        .execute(&mut **tx)
        .await
        .unwrap();
    }
    sqlx::query(
        "UPDATE public.flow_observation_state SET live_proofs=live_proofs+3 WHERE singleton",
    )
    .execute(&mut **tx)
    .await
    .unwrap();
}
