//! Logged disposable schema: atomic HLL candidate plus the exact FLOW worker.
//! The application role receives DML only on this fixture, not DDL privileges.
use super::super::super::Fixture;
use sqlx::{PgPool, Postgres, Transaction};
use tor_contracts::exposure::CardObservation;
use tor_recommendations::{
    domain::{
        exposure::ExposureError,
        flow_engine::{
            audience::{
                project_account_reach, AccountReachKey, AccountReachProjection, ReachScope,
            },
            projection::Masks,
            witness::Tag,
        },
        reach_sketch::ReachSketch,
    },
    repositories::exposure::PgFlowEngine,
};

type PageRow = (i64, bool, Vec<u8>, Vec<u8>, Vec<u8>);
type ReceiptRow = (i16, Vec<u8>, Vec<u8>, Vec<u8>);

pub(crate) struct Trial {
    schema: String,
}

fn decode_masks(values: [Vec<u8>; 3]) -> Result<Masks, ExposureError> {
    let mut result = [0; 3];
    for (out, bytes) in result.iter_mut().zip(values) {
        *out = u128::from_le_bytes(bytes.try_into().map_err(|_| ExposureError::Unavailable)?);
    }
    Ok(result)
}

impl Trial {
    pub(crate) async fn create(f: &Fixture) -> Self {
        let schema = format!("fn_reach_engine_{}", f.actor);
        let mut owner = f.flow_next_owner().await;
        for statement in [
            format!("CREATE SCHEMA {schema}"),
            format!(
                "CREATE TABLE {schema}.reach_day(
                    day_ms bigint NOT NULL CHECK(day_ms>=0 AND day_ms%86400000=0),
                    scope bigint NOT NULL CHECK(scope>=0),
                    domain bigint NOT NULL CHECK(domain>0),
                    covered_views bigint NOT NULL CHECK(covered_views>0),
                    sketch bytea NOT NULL CHECK(octet_length(sketch) BETWEEN 13 AND 205),
                    PRIMARY KEY(day_ms,scope,domain))"
            ),
            format!("GRANT USAGE ON SCHEMA {schema} TO tor_app"),
            format!("GRANT SELECT,INSERT,UPDATE ON {schema}.reach_day TO tor_app"),
        ] {
            sqlx::query(sqlx::AssertSqlSafe(statement))
                .execute(&mut owner)
                .await
                .unwrap();
        }
        Self { schema }
    }

    pub(crate) async fn remove(self, f: &Fixture) {
        let mut owner = f.flow_next_owner().await;
        for statement in [
            format!("DROP TABLE {}.reach_day", self.schema),
            format!("DROP SCHEMA {}", self.schema),
        ] {
            sqlx::query(sqlx::AssertSqlSafe(statement))
                .execute(&mut owner)
                .await
                .unwrap();
        }
    }

    pub(crate) async fn snapshot(&self, pool: &PgPool) -> Vec<(i64, i64, Vec<u8>)> {
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT scope,covered_views,sketch FROM {}.reach_day ORDER BY scope,day_ms,domain",
            self.schema
        )))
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
        self.persist(tx, &result).await?;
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

    async fn persist(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        result: &AccountReachProjection,
    ) -> Result<(), ExposureError> {
        // BTreeMap order is site (scope=0), then book ID. The fixture
        // exercises bounded per-page writes, not the final grouped SQL plan.
        for (scope, delta) in &result.scopes {
            let scope = match *scope {
                ReachScope::Site => 0,
                ReachScope::Book(book) => book,
            };
            let domain =
                i64::try_from(delta.sketch.domain()).map_err(|_| ExposureError::Unavailable)?;
            let inserted = sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO {}.reach_day(day_ms,scope,domain,covered_views,sketch)
                 VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",
                self.schema
            )))
            .bind(result.day_ms)
            .bind(scope)
            .bind(domain)
            .bind(delta.covered_views)
            .bind(delta.sketch.encode())
            .execute(&mut **tx)
            .await?;
            if inserted.rows_affected() == 1 {
                continue;
            }
            let bytes: Vec<u8> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT sketch FROM {}.reach_day
                 WHERE day_ms=$1 AND scope=$2 AND domain=$3 FOR UPDATE",
                self.schema
            )))
            .bind(result.day_ms)
            .bind(scope)
            .bind(domain)
            .fetch_one(&mut **tx)
            .await?;
            let mut sketch = ReachSketch::decode(&bytes).map_err(|_| ExposureError::Unavailable)?;
            let changed = sketch
                .merge(&delta.sketch)
                .map_err(|_| ExposureError::Unavailable)?;
            let replacement = changed.then(|| sketch.encode());
            let updated = sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE {}.reach_day SET covered_views=covered_views+$4,
                 sketch=COALESCE($5,sketch) WHERE day_ms=$1 AND scope=$2 AND domain=$3",
                self.schema
            )))
            .bind(result.day_ms)
            .bind(scope)
            .bind(domain)
            .bind(delta.covered_views)
            .bind(replacement)
            .execute(&mut **tx)
            .await?;
            if updated.rows_affected() != 1 {
                return Err(ExposureError::Unavailable);
            }
        }
        Ok(())
    }
}
