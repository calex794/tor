//! Logged disposable schema: atomic HLL candidate plus the exact FLOW worker.
//! The application role receives DML only on this fixture, not DDL privileges.
use super::super::super::Fixture;
use sqlx::{PgPool, Postgres, Transaction};
use tor_contracts::exposure::CardObservation;
use tor_recommendations::{
    domain::{
        exposure::ExposureError,
        flow_engine::{
            audience::{project_account_reach, AccountReachKey, ReachScope},
            projection::Masks,
            witness::Tag,
        },
    },
    repositories::exposure::PgFlowEngine,
};

type PageRow = (i64, bool, Vec<u8>, Vec<u8>, Vec<u8>);
type ReceiptRow = (i16, Vec<u8>, Vec<u8>, Vec<u8>);

pub(crate) struct Trial;

fn decode_masks(values: [Vec<u8>; 3]) -> Result<Masks, ExposureError> {
    let mut result = [0; 3];
    for (out, bytes) in result.iter_mut().zip(values) {
        *out = u128::from_le_bytes(bytes.try_into().map_err(|_| ExposureError::Unavailable)?);
    }
    Ok(result)
}

impl Trial {
    pub(crate) async fn create(f: &Fixture) -> Self {
        let mut owner = f.flow_next_owner().await;
        for statement in [
            "CREATE SCHEMA flow_reach_candidate",
            "CREATE TABLE flow_reach_candidate.coverage(
                day_ms bigint NOT NULL CHECK(day_ms>=0 AND day_ms%86400000=0),
                scope bigint NOT NULL CHECK(scope>=0),
                domain bigint NOT NULL CHECK(domain>0),
                covered_views bigint NOT NULL CHECK(covered_views>0),
                PRIMARY KEY(day_ms,scope,domain))",
            "CREATE TABLE flow_reach_candidate.sketch(
                day_ms bigint NOT NULL, scope bigint NOT NULL, domain bigint NOT NULL,
                bytes bytea NOT NULL CHECK(octet_length(bytes) BETWEEN 13 AND 205),
                PRIMARY KEY(day_ms,scope,domain),
                FOREIGN KEY(day_ms,scope,domain)
                REFERENCES flow_reach_candidate.coverage(day_ms,scope,domain) ON DELETE CASCADE)",
            "GRANT USAGE ON SCHEMA flow_reach_candidate TO tor_app",
            "GRANT SELECT,INSERT,UPDATE ON ALL TABLES IN SCHEMA flow_reach_candidate TO tor_app",
        ] {
            sqlx::query(sqlx::AssertSqlSafe(statement))
                .execute(&mut owner)
                .await
                .unwrap();
        }
        Self
    }

    pub(crate) async fn remove(self, f: &Fixture) {
        let mut owner = f.flow_next_owner().await;
        sqlx::query("DROP SCHEMA flow_reach_candidate CASCADE")
            .execute(&mut owner)
            .await
            .unwrap();
    }

    pub(crate) async fn snapshot(&self, pool: &PgPool) -> Vec<(i64, i64, Vec<u8>)> {
        sqlx::query_as(
            "SELECT scope,covered_views,bytes FROM flow_reach_candidate.coverage
             JOIN flow_reach_candidate.sketch USING(day_ms,scope,domain)
             ORDER BY scope,day_ms,domain",
        )
        .fetch_all(pool)
        .await
        .unwrap()
    }

    pub(crate) async fn advance(
        &self,
        pool: &PgPool,
        page: Tag,
        cards: &[CardObservation],
    ) -> Result<bool, ExposureError> {
        let mut tx = pool.begin().await?;
        match self.apply(&mut tx, page, cards).await {
            Ok(projected) => {
                tx.commit().await?;
                Ok(projected)
            }
            Err(error) => {
                tx.rollback().await?;
                Err(error)
            }
        }
    }

    async fn apply(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        page: Tag,
        cards: &[CardObservation],
    ) -> Result<bool, ExposureError> {
        sqlx::query(
            "SELECT set_config('statement_timeout','500ms',true),
                    set_config('lock_timeout','50ms',true)",
        )
        .execute(&mut **tx)
        .await?;
        let (issued, registered, rendered, viewed, clicked): PageRow = sqlx::query_as(
            "SELECT issued_ms,opportunities_applied,rendered,viewed,clicked
             FROM public.flow_engine_pages WHERE digest=$1 FOR UPDATE",
        )
        .bind(page.as_slice())
        .fetch_one(&mut **tx)
        .await?;
        let prior = decode_masks([rendered, viewed, clicked])?;
        let rows: Vec<ReceiptRow> = sqlx::query_as(
            "SELECT sequence,rendered,viewed,clicked FROM public.flow_engine_receipts
             WHERE page=$1 AND NOT applied ORDER BY ordinal LIMIT 8 FOR UPDATE",
        )
        .bind(page.as_slice())
        .fetch_all(&mut **tx)
        .await?;
        if registered && rows.is_empty() {
            return Ok(false);
        }

        // Synthetic dispositions only. Sequence 17 represents a changed actor;
        // every later admitted receipt belongs to the original fixture actor.
        let key = AccountReachKey::new(1, [7; 32]).ok_or(ExposureError::Unavailable)?;
        let binding = key.bind(page, Some(17)).ok_or(ExposureError::Unavailable)?;
        let mut receipts = Vec::with_capacity(rows.len());
        for (sequence, rendered, viewed, clicked) in rows {
            let masks = decode_masks([rendered, viewed, clicked])?;
            let actor = if sequence == 17 { 18 } else { 17 };
            receipts.push((masks, key.admit(page, &binding, Some(actor))));
        }
        let result = project_account_reach(page, issued, cards, prior, !registered, &receipts)?;
        PgFlowEngine::apply_candidate_reach(tx, std::slice::from_ref(&result)).await?;
        // Execute the same code used by the normal worker before COMMIT.
        // A capacity error here must also undo the preceding sketch writes.
        if PgFlowEngine::project_next_in_transaction(tx).await? != Some(page) {
            return Err(ExposureError::Unavailable);
        }
        let (rendered, viewed, clicked) = sqlx::query_as(
            "SELECT rendered,viewed,clicked FROM public.flow_engine_pages WHERE digest=$1",
        )
        .bind(page.as_slice())
        .fetch_one(&mut **tx)
        .await?;
        if decode_masks([rendered, viewed, clicked])? != result.exact.masks {
            return Err(ExposureError::Unavailable);
        }
        Ok(true)
    }

    /// Exercise cross-page coalescing, repeated identities and incompatible epochs.
    pub(crate) async fn check_grouped(&self, pool: &PgPool, card: CardObservation) {
        let key = AccountReachKey::new(1, [7; 32]).unwrap();
        let other = AccountReachKey::new(2, [8; 32]).unwrap();
        let cards = [card, card];
        let mut pages = Vec::new();
        for index in 1..=8_u8 {
            let page = [index; 32];
            let actor = Some(i64::from(index % 2 + 1));
            let binding = key.bind(page, actor).unwrap();
            let receipt = ([3, 3, 0], key.admit(page, &binding, actor));
            pages.push(project_account_reach(page, 0, &cards, [0; 3], true, &[receipt]).unwrap());
        }
        let mut tx = pool.begin().await.unwrap();
        assert_eq!(
            PgFlowEngine::apply_candidate_reach(&mut tx, &pages)
                .await
                .unwrap(),
            2
        );
        tx.commit().await.unwrap();

        // New page, same account and same book. Coverage advances, HLL bytes do not.
        let page = [9; 32];
        let binding = key.bind(page, Some(1)).unwrap();
        let receipt = ([3, 3, 0], key.admit(page, &binding, Some(1)));
        let duplicate =
            project_account_reach(page, 0, &cards, [0; 3], true, &[receipt]).unwrap();
        let mut tx = pool.begin().await.unwrap();
        assert_eq!(
            PgFlowEngine::apply_candidate_reach(&mut tx, &[duplicate])
                .await
                .unwrap(),
            0
        );
        tx.commit().await.unwrap();
        let rows: Vec<(i64, i64, Vec<u8>)> = sqlx::query_as(
            "SELECT scope,covered_views,bytes FROM flow_reach_candidate.coverage
             JOIN flow_reach_candidate.sketch USING(day_ms,scope,domain)
             WHERE day_ms=0 ORDER BY scope",
        )
        .fetch_all(pool)
        .await
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, 0);
        assert_eq!(rows[1].0, card.book_id);
        assert_eq!(rows[0].1, 18);
        assert_eq!(rows[1].1, 18);
        let mut expected = pages[0].scopes[&ReachScope::Site].sketch.clone();
        expected
            .merge(&pages[1].scopes[&ReachScope::Site].sketch)
            .unwrap();
        assert_eq!(rows[0].2, expected.encode());
        assert_eq!(rows[1].2, expected.encode());

        // Key rotation and UTC-day boundaries must create separate rows.
        let binding = other.bind(page, Some(1)).unwrap();
        let receipt = ([3, 3, 0], other.admit(page, &binding, Some(1)));
        let rotated = project_account_reach(page, 0, &cards, [0; 3], true, &[receipt]).unwrap();
        let next_day =
            project_account_reach(page, 86_400_000, &cards, [0; 3], true, &[receipt]).unwrap();
        let mut tx = pool.begin().await.unwrap();
        assert_eq!(
            PgFlowEngine::apply_candidate_reach(&mut tx, &[rotated, next_day])
                .await
                .unwrap(),
            4
        );
        tx.rollback().await.unwrap();
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM flow_reach_candidate.coverage WHERE day_ms<86400001",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(count, 2);
        println!("FLOW_HLL_GROUPED_STORAGE_OK pages=8 keys=2 unchanged_writes=0 rotation=true");
    }
}
