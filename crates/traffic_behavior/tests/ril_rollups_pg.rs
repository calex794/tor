//! Current PostgreSQL evidence: anonymous rollups survive retirement, crash and replay.
use sqlx::{postgres::PgPoolOptions, Row};
use std::time::Duration;
use tor_contracts::flow::{AcquisitionChannel, RouteSurface};
use tor_traffic_behavior::{
    domain::RollupDelta, repositories::PgRilRollups, services::PgRollupPump, BehaviorEvent,
    FlowPageview, GapBucket, LatencyGroup, RouteCode, StatusGroup, TrafficRecorder, Transition,
};
use uuid::Uuid;

async fn require_current_schema(pool: &sqlx::PgPool) {
    let current_schema: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM _sqlx_migrations
                       WHERE version=202611168903 AND success)
            AND EXISTS(SELECT 1 FROM pg_trigger
                       WHERE tgrelid='ril_behavior_consents'::regclass
                         AND tgname='retired_collection_write_fence' AND tgenabled<>'D')",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(
        current_schema,
        "current-schema RIL proof requires retirement 192"
    );
}

async fn transition_count(pool: &sqlx::PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(transition_count),0)::bigint
           FROM ril_transition_hourly
          WHERE bucket=date_trunc('hour',now())
            AND from_code=$1 AND to_code=$2 AND gap_group=$3",
    )
    .bind(RouteCode::Catalog as i16)
    .bind(RouteCode::Books as i16)
    .bind(GapBucket::Fast as i16)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn sample() -> RollupDelta {
    let mut delta = RollupDelta::default();
    let make = |route, status, latency| BehaviorEvent {
        route,
        status,
        latency,
        subject: None,
        at_millis: 1,
    };
    delta.record(
        make(
            RouteCode::Books,
            StatusGroup::Success,
            LatencyGroup::Under100Ms,
        ),
        None,
    );
    delta.record(
        make(
            RouteCode::Books,
            StatusGroup::Success,
            LatencyGroup::Under100Ms,
        ),
        None,
    );
    delta.record(
        make(
            RouteCode::Books,
            StatusGroup::ServerError,
            LatencyGroup::Slow,
        ),
        Some(Transition {
            from: RouteCode::Catalog,
            to: RouteCode::Books,
            gap: GapBucket::Fast,
        }),
    );
    let page = FlowPageview {
        surface: RouteSurface::BookDetail,
        acquisition_hint: AcquisitionChannel::ExternalOrganicSearch,
    };
    delta.record_flow(page, false, false);
    delta.record_flow(page, true, true);
    delta
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 18 with retirement migration 192"]
async fn ril_06_pg_crash_replay_fencing_and_daily_rollups() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated CI PG URL");
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&url)
        .await
        .unwrap();
    require_current_schema(&pool).await;
    let repo = PgRilRollups::new(pool.clone());
    let id = Uuid::new_v4().to_string();
    // Deliberately submit an old mixed batch; only anonymous counters may persist.
    let batch = sample();
    assert_eq!(batch.route_rows().iter().map(|v| v.count).sum::<i64>(), 3);
    assert_eq!(batch.transition_rows().len(), 1);
    assert_eq!(batch.flow_rows().len(), 1);
    assert_eq!(batch.flow_rows()[0].html_requests, 2);
    assert_eq!(batch.flow_rows()[0].opted_in_html_requests, 1);
    assert_eq!(batch.flow_rows()[0].observed_opted_in_visit_starts, 1);
    let before_flow: (i64, i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(html_requests),0)::bigint,
                COALESCE(SUM(opted_in_html_requests),0)::bigint,
                COALESCE(SUM(observed_opted_in_visit_starts),0)::bigint
           FROM ril_flow_hourly
          WHERE bucket=date_trunc('hour',now()) AND surface_code=2 AND acquisition_hint=0",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let before_transitions = transition_count(&pool).await;
    let before: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(request_count),0)::bigint FROM ril_route_hourly
          WHERE bucket=date_trunc('hour',now()) AND route_code=$1",
    )
    .bind(RouteCode::Books as i16)
    .fetch_one(&pool)
    .await
    .unwrap();

    assert!(repo.enqueue(&id, &batch).await.unwrap());
    let staged_flow: (i64, i64, i64) = sqlx::query_as(
        "SELECT html_requests,opted_in_html_requests,observed_opted_in_visit_starts
           FROM ril_flush_flow WHERE batch_id=$1",
    )
    .bind(&id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(staged_flow, (2, 0, 0), "staging must strip retired fields");
    let staged_transitions: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ril_flush_transitions WHERE batch_id=$1")
            .bind(&id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(staged_transitions, 0, "staging must omit behavioral paths");
    sqlx::query(
        "UPDATE ril_flush_batches SET enqueued_at=now()-INTERVAL '10 minutes'
         WHERE batch_id=$1",
    )
    .bind(&id)
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        repo.queue_counts().await.unwrap().overdue_pending >= 1,
        "truly runnable batches older than five minutes must be detected"
    );
    sqlx::query("UPDATE ril_flush_batches SET enqueued_at=now() WHERE batch_id=$1")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    // Read-only operator count uses the real tor_app PostgreSQL role.
    let queued = repo.queue_counts().await.unwrap();
    assert!(queued.pending >= 1);
    assert!(queued.running >= 0 && queued.dead >= 0);

    assert!(
        !repo.enqueue(&id, &batch).await.unwrap(),
        "same batch must dedupe"
    );
    let (one, two) = tokio::join!(repo.claim_next(), repo.claim_next());
    let claims: Vec<_> = [one.unwrap(), two.unwrap()].into_iter().flatten().collect();
    assert_eq!(claims.len(), 1, "SKIP LOCKED prohibits concurrent claims");
    let first = &claims[0];
    assert_eq!(first.id, id);
    assert_eq!(first.epoch, 1);

    // Simulate a process crashing after claim but before committing counters.
    sqlx::query(
        "UPDATE ril_flush_batches
            SET leased_until=now()-INTERVAL '1 second'
          WHERE batch_id=$1",
    )
    .bind(&id)
    .execute(&pool)
    .await
    .unwrap();
    let reloaded = PgRilRollups::new(pool.clone()); // a new process
    assert!(
        repo.queue_counts().await.unwrap().expired_lease >= 1,
        "expired running lease must trigger a diagnosis"
    );
    let second = reloaded.claim_next().await.unwrap().expect("expired claim");
    assert_eq!(second.epoch, 2);
    assert!(!repo.materialize(first).await.unwrap(), "old epoch fenced");
    assert!(reloaded.materialize(&second).await.unwrap());
    assert!(
        !repo.materialize(&second).await.unwrap(),
        "done is never re-applied"
    );
    assert_eq!(reloaded.claim_next().await.unwrap().map(|c| c.id), None);

    let after: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(request_count),0)::bigint FROM ril_route_hourly
          WHERE bucket=date_trunc('hour',now()) AND route_code=$1",
    )
    .bind(RouteCode::Books as i16)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(after - before, 3);
    let after_flow: (i64, i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(html_requests),0)::bigint,
                COALESCE(SUM(opted_in_html_requests),0)::bigint,
                COALESCE(SUM(observed_opted_in_visit_starts),0)::bigint
           FROM ril_flow_hourly
          WHERE bucket=date_trunc('hour',now()) AND surface_code=2 AND acquisition_hint=0",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(after_flow.0 - before_flow.0, 2);
    assert_eq!(after_flow.1 - before_flow.1, 0);
    assert_eq!(after_flow.2 - before_flow.2, 0);
    let hourly = reloaded.read_flow_hourly(24).await.unwrap();
    assert!(hourly.iter().any(|row| {
        row.surface == 2
            && row.acquisition_hint == 0
            && row.html_requests >= 2
            && row.opted_in_html_requests == before_flow.1
            && row.observed_opted_in_visit_starts == before_flow.2
    }));
    assert!(reloaded.read_flow_hourly(0).await.is_err());
    assert!(reloaded.read_flow_hourly(721).await.is_err());

    let row = sqlx::query(
        "SELECT requests,http_errors,slow_requests FROM ril_daily_rollup
         WHERE day=current_date AND route_code=$1",
    )
    .bind(RouteCode::Books as i16)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(row.try_get::<i64, _>("requests").unwrap() >= 3);
    assert!(row.try_get::<i64, _>("http_errors").unwrap() >= 1);
    assert!(row.try_get::<i64, _>("slow_requests").unwrap() >= 1);
    assert_eq!(
        transition_count(&pool).await,
        before_transitions,
        "materialization must not add behavioral paths"
    );

    // A forced failed attempt returns to the queue without duplicate application.
    let retry_id = Uuid::new_v4().to_string();
    assert!(repo.enqueue(&retry_id, &batch).await.unwrap());
    let claim = repo.claim_next().await.unwrap().unwrap();
    assert_eq!(claim.id, retry_id);
    assert!(repo.retry(&claim).await.unwrap());
    assert!(!repo.materialize(&claim).await.unwrap());
    sqlx::query(
        "UPDATE ril_flush_batches SET run_after=now()-INTERVAL '1 second'
                 WHERE batch_id=$1",
    )
    .bind(&retry_id)
    .execute(&pool)
    .await
    .unwrap();
    let recovered = repo.claim_next().await.unwrap().unwrap();
    assert_eq!(recovered.epoch, 2);
    assert!(repo.materialize(&recovered).await.unwrap());
    assert!(!repo.materialize(&recovered).await.unwrap());
    let final_count: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(request_count),0)::bigint FROM ril_route_hourly
          WHERE bucket=date_trunc('hour',now()) AND route_code=$1",
    )
    .bind(RouteCode::Books as i16)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(final_count - before, 6);
    let final_flow: (i64, i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(html_requests),0)::bigint,
                COALESCE(SUM(opted_in_html_requests),0)::bigint,
                COALESCE(SUM(observed_opted_in_visit_starts),0)::bigint
           FROM ril_flow_hourly
          WHERE bucket=date_trunc('hour',now()) AND surface_code=2 AND acquisition_hint=0",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(final_flow.0 - before_flow.0, 4);
    assert_eq!(final_flow.1 - before_flow.1, 0);
    assert_eq!(final_flow.2 - before_flow.2, 0);
    assert_eq!(
        transition_count(&pool).await,
        before_transitions,
        "crash recovery and retry must not restore behavioral paths"
    );

    // Retention removes only finished old batches. Pending data remains
    // recoverable; old summaries and their tombstones are independently scoped.
    sqlx::query(
        "UPDATE ril_flush_batches SET finished_at=now()-INTERVAL '91 days'
         WHERE batch_id=$1",
    )
    .bind(&id)
    .execute(&pool)
    .await
    .unwrap();
    repo.prune_expired().await.unwrap();
    let old: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ril_flush_batches WHERE batch_id=$1")
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(old, 0);
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 18 with retirement migration 192"]
async fn ril_06_background_sink_survives_pg_loss_without_failing_http() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated CI PG URL");
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .unwrap();
    require_current_schema(&pool).await;
    let repo = PgRilRollups::new(pool.clone());
    let recorder = TrafficRecorder::start(32, 32);
    assert!(recorder.try_record(BehaviorEvent {
        route: RouteCode::Catalog,
        status: StatusGroup::Success,
        latency: LatencyGroup::Under10Ms,
        subject: None,
        at_millis: 200,
    }));
    let mut pump = PgRollupPump::new(repo, recorder.clone());
    pump.run_once().await;
    let total: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(request_count),0)::bigint
           FROM ril_route_hourly WHERE route_code=$1
            AND bucket=date_trunc('hour',now())",
    )
    .bind(RouteCode::Catalog as i16)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(total >= 1, "a true batch was stored in PG");
    pool.close().await;
    assert!(
        recorder.try_record(BehaviorEvent {
            route: RouteCode::Catalog,
            status: StatusGroup::Success,
            latency: LatencyGroup::Under10Ms,
            subject: None,
            at_millis: 500,
        }),
        "primary request remains independent of PG"
    );
    pump.run_once().await; // best effort: no panic on failed PG
    assert_eq!(recorder.dropped_events(), 0);
}

#[path = "ril_rollups_pg/observed.rs"]
mod observed;

#[path = "ril_rollups_pg/health.rs"]
mod health;

#[path = "ril_rollups_pg/html_oracle.rs"]
mod html_oracle;
