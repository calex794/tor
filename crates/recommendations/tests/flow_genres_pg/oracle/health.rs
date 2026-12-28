//! Independent chronological interval walk: no SQL range union or health query
//! is used to calculate the expected confirmation and failure counts.
use super::{filter, fixed_reader, Fixture, ANCHOR, HOUR};
use tor_recommendations::{
    domain::exposure_health::ExposureHealthPeriod, repositories::exposure::PgExposure,
};

const HOUR_MS: i64 = HOUR * 1000;
const START: i64 = -180 * 24 * HOUR_MS;
const TAIL: i64 = 902_000;
const CUT: i64 = -6 * HOUR_MS;

#[derive(Clone, Copy)]
struct Epoch {
    start: i64,
    confirmed: i64,
    end: Option<i64>,
}

#[derive(Clone, Copy)]
struct Flag {
    worker: usize,
    hour: i64,
    lost: bool,
    failed: bool,
    uncertain: bool,
}

fn epoch(start: i64, confirmed: i64, end: Option<i64>) -> Epoch {
    Epoch {
        start,
        confirmed,
        end,
    }
}

fn spans(mut cursor: i64, until: i64, workers: &[Epoch]) -> bool {
    while cursor < until {
        // Extend the continuous prefix only from workers reaching that prefix.
        // A one-millisecond gap is not covered.
        let reach = workers
            .iter()
            .filter(|w| w.start <= cursor)
            .map(|w| w.confirmed)
            .max()
            .unwrap_or(cursor);
        if reach <= cursor {
            return false;
        }
        cursor = reach;
    }
    true
}

fn expected(days: i32, workers: &[Epoch], flags: &[Flag]) -> [ExposureHealthPeriod; 2] {
    let hours = i64::from(days) * 24;
    let mut result = [ExposureHealthPeriod::default(); 2];
    for hour in -2 * hours..0 {
        let start = hour * HOUR_MS;
        let until = start + HOUR_MS + TAIL;
        let period = &mut result[usize::from(hour < -hours)];
        let affected: Vec<_> = flags.iter().filter(|flag| flag.hour == hour).collect();
        period.loss_hours += i32::from(affected.iter().any(|f| f.lost));
        period.error_hours += i32::from(affected.iter().any(|f| f.failed));
        // A healthy overlapping worker cannot hide another worker's unresolved
        // tail. Retirement shortens the required lifetime, not the proof.
        let all_overlap_confirmed = workers.iter().all(|w| {
            let required_end = w.end.unwrap_or(until).min(until);
            w.start >= until || required_end <= start || w.confirmed >= required_end
        });
        if spans(start, until, workers)
            && all_overlap_confirmed
            && !affected.iter().any(|f| f.uncertain)
        {
            period.confirmed_hours += 1;
        }
    }
    result
}

async fn load(f: &Fixture, workers: &[Epoch], flags: &[Flag]) {
    sqlx::query("DELETE FROM flow_observation_health_hourly")
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM flow_observation_epochs")
        .execute(&f.pool)
        .await
        .unwrap();
    let base = ANCHOR * 1000;
    let mut ids = Vec::new();
    for worker in workers {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO flow_observation_epochs
             (started_ms,confirmed_ms,lease_until_ms,retired,ended_ms)
             VALUES($1,$2,$3,$4,$5) RETURNING epoch",
        )
        .bind(base + worker.start)
        .bind(base + worker.confirmed)
        .bind(base + worker.confirmed + 30_000)
        .bind(worker.end.is_some())
        .bind(worker.end.map(|end| base + end))
        .fetch_one(&f.pool)
        .await
        .unwrap();
        ids.push(id);
    }
    for flag in flags {
        sqlx::query(
            "INSERT INTO flow_observation_health_hourly(epoch,bucket_ms,lost,failed,uncertain)
             VALUES($1,$2,$3,$4,$5)",
        )
        .bind(ids[flag.worker])
        .bind(base + flag.hour * HOUR_MS)
        .bind(flag.lost)
        .bind(flag.failed)
        .bind(flag.uncertain)
        .execute(&f.pool)
        .await
        .unwrap();
    }
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 and current migrations"]
async fn closed_health_reports_match_independent_coverage_oracle() {
    let f = Fixture::new().await;
    let pool = fixed_reader(&f).await;
    let store = PgExposure::new(pool.clone());
    let healthy = epoch(START, TAIL, None);
    let overlapping = epoch(-48 * HOUR_MS, TAIL, None);
    let flags = vec![
        Flag {
            worker: 0,
            hour: -1,
            lost: true,
            failed: false,
            uncertain: true,
        },
        Flag {
            worker: 1,
            hour: -1,
            lost: true,
            failed: true,
            uncertain: false,
        },
        Flag {
            worker: 0,
            hour: -25,
            lost: false,
            failed: true,
            uncertain: true,
        },
    ];
    let scenarios = [
        ("empty", vec![], vec![]),
        ("complete", vec![healthy], vec![]),
        ("short tail", vec![epoch(START, TAIL - 1, None)], vec![]),
        (
            "exact handoff",
            vec![epoch(START, CUT, Some(CUT)), epoch(CUT, TAIL, None)],
            vec![],
        ),
        (
            "one millisecond gap",
            vec![epoch(START, CUT, Some(CUT)), epoch(CUT + 1, TAIL, None)],
            vec![],
        ),
        (
            "unresolved worker",
            vec![healthy, epoch(-50 * HOUR_MS, -2 * HOUR_MS, None)],
            vec![],
        ),
        ("overlapping flags", vec![healthy, overlapping], flags),
        (
            "retired fully witnessed worker",
            vec![
                healthy,
                epoch(-50 * HOUR_MS, -2 * HOUR_MS, Some(-2 * HOUR_MS)),
            ],
            vec![],
        ),
    ];
    for (name, workers, flags) in scenarios {
        load(&f, &workers, &flags).await;
        for days in [1, 7, 30, 90] {
            let mut query = filter();
            query.days = days;
            let (counts, health) = store.report_closed_with_health(&query).await.unwrap();
            assert_eq!(counts.until_epoch, ANCHOR);
            assert_eq!(health.until_epoch, ANCHOR);
            let oracle = expected(days, &workers, &flags);
            assert_eq!(
                [health.current, health.previous],
                oracle,
                "exposure coverage oracle: {name}, {days} days"
            );
        }
    }
    pool.close().await;
    f.cleanup().await;
}
