//! H health is distinct from F card health: no card settlement tail.
use super::{fixed_reader, Fixture, HOUR};
use tor_traffic_behavior::{domain::html_health::HtmlHealthPeriod, repositories::PgFlowAudience};

const H: i64 = HOUR * 1000;
const START: i64 = -180 * 24 * H;
const CUT: i64 = -6 * H;

#[derive(Clone, Copy)]
struct Worker {
    start: i64,
    confirmed: i64,
    stopped: Option<i64>,
}

#[derive(Clone, Copy)]
struct Flag {
    worker: usize,
    hour: i64,
    lost: bool,
    failed: bool,
}

fn worker(start: i64, confirmed: i64, stopped: Option<i64>) -> Worker {
    Worker {
        start,
        confirmed,
        stopped,
    }
}

fn reference(days: i32, workers: &[Worker], flags: &[Flag]) -> [HtmlHealthPeriod; 2] {
    let hours = i64::from(days) * 24;
    let mut result = [HtmlHealthPeriod::default(); 2];
    for hour in -2 * hours..0 {
        let lo = hour * H;
        let hi = lo + H;
        let period = &mut result[usize::from(hour < -hours)];
        let affected = flags.iter().filter(|f| f.hour == hour);
        period.loss_hours += i32::from(affected.clone().any(|f| f.lost));
        period.error_hours += i32::from(affected.clone().any(|f| f.failed));
        // Sort clipped intervals and walk the contiguous covered prefix.
        // Overlapping unresolved workers must individually prove their part.
        let mut intervals = Vec::new();
        let mut unresolved = false;
        for w in workers {
            let end = w.stopped.unwrap_or(hi).min(hi);
            if w.start >= hi || end <= lo {
                continue;
            }
            unresolved |= w.confirmed < end;
            intervals.push((w.start.max(lo), w.confirmed.min(hi)));
        }
        intervals.sort_unstable();
        let mut reach = lo;
        for (start, end) in intervals {
            if start > reach {
                break;
            }
            reach = reach.max(end);
        }
        if !unresolved && reach == hi {
            period.confirmed_hours += 1;
        }
    }
    result
}

async fn load(f: &Fixture, anchor: i64, workers: &[Worker], flags: &[Flag]) {
    sqlx::query("DELETE FROM ril_flow_health_hourly")
        .execute(&f.app)
        .await
        .unwrap();
    sqlx::query("DELETE FROM ril_flow_health_epochs")
        .execute(&f.app)
        .await
        .unwrap();
    let base = anchor * 1000;
    let mut ids = Vec::new();
    for w in workers {
        let lease = w.stopped.unwrap_or(w.confirmed + 30_000);
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO ril_flow_health_epochs(started_ms,confirmed_ms,lease_until_ms,retired)
             VALUES($1,$2,$3,$4) RETURNING epoch",
        )
        .bind(base + w.start)
        .bind(base + w.confirmed)
        .bind(base + lease)
        .bind(w.stopped.is_some())
        .fetch_one(&f.app)
        .await
        .unwrap();
        ids.push(id);
    }
    for flag in flags {
        sqlx::query(
            "INSERT INTO ril_flow_health_hourly(epoch,bucket_ms,had_loss,had_error)
             VALUES($1,$2,$3,$4)",
        )
        .bind(ids[flag.worker])
        .bind(base + flag.hour * H)
        .bind(flag.lost)
        .bind(flag.failed)
        .execute(&f.app)
        .await
        .unwrap();
    }
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL tor_ci with HTML health migration"]
async fn html_health_matches_independent_interval_and_loss_oracle() {
    let f = Fixture::new().await;
    let anchor = f.hour().await;
    let pool = fixed_reader(&f, anchor).await;
    let repo = PgFlowAudience::new(pool.clone());
    let full = worker(START, 0, None);
    let flags = vec![
        Flag {
            worker: 0,
            hour: -1,
            lost: true,
            failed: false,
        },
        Flag {
            worker: 1,
            hour: -1,
            lost: true,
            failed: true,
        },
        Flag {
            worker: 0,
            hour: -25,
            lost: false,
            failed: true,
        },
    ];
    // A long history of adjacent retired workers needs one interval union.
    // Flags at both endpoints must retain half-open bucket semantics.
    let daily_workers = (0..180_i64)
        .map(|day| {
            let start = START + day * 24 * H;
            let end = start + 24 * H;
            worker(start, end, Some(end))
        })
        .collect::<Vec<_>>();
    let daily_flags = vec![
        Flag {
            worker: 0,
            hour: -4320,
            lost: true,
            failed: false,
        },
        Flag {
            worker: 179,
            hour: -1,
            lost: false,
            failed: true,
        },
        Flag {
            worker: 179,
            hour: 0,
            lost: true,
            failed: true,
        },
        Flag {
            worker: 0,
            hour: -4321,
            lost: true,
            failed: true,
        },
    ];
    let scenarios = [
        ("empty", vec![], vec![]),
        ("complete", vec![full], vec![]),
        ("one-ms tail", vec![worker(START, -1, None)], vec![]),
        (
            "exact stop and restart",
            vec![worker(START, CUT, Some(CUT)), worker(CUT, 0, None)],
            vec![],
        ),
        (
            "one-ms gap",
            vec![worker(START, CUT, Some(CUT)), worker(CUT + 1, 0, None)],
            vec![],
        ),
        (
            "expired unresolved worker",
            vec![full, worker(-50 * H, -49 * H, None)],
            vec![],
        ),
        (
            "retired fully covered worker",
            vec![full, worker(-50 * H, -49 * H, Some(-49 * H))],
            vec![],
        ),
        (
            "overlapping loss flags",
            vec![full, worker(-48 * H, 0, None)],
            flags,
        ),
        (
            "retired one-ms unresolved tail",
            vec![full, worker(-2 * H, -H - 1, Some(-H))],
            vec![],
        ),
        (
            "empty retired interval",
            vec![full, worker(-H + 1, -H + 1, Some(-H + 1))],
            vec![],
        ),
        ("180 adjacent workers", daily_workers, daily_flags),
    ];
    for (name, workers, flags) in scenarios {
        load(&f, anchor, &workers, &flags).await;
        for days in [1, 7, 30, 90] {
            let started = std::time::Instant::now();
            let (counts, health) = repo.observed_health_report(days, "UTC").await.unwrap();
            let health = health.unwrap();
            eprintln!(
                "TOR_HTML_HEALTH_ORACLE scenario={name:?} days={days} elapsed_ms={}",
                started.elapsed().as_millis()
            );
            assert_eq!(counts.current.until_epoch, anchor);
            assert_eq!(health.until_epoch, anchor);
            // Empty stored counters remain absent independently of health.
            assert_eq!(counts.current.saved_total, None);
            assert_eq!(
                [health.current, health.previous],
                reference(days, &workers, &flags),
                "HTML coverage oracle: {name}, {days} days"
            );
        }
    }
    pool.close().await;
    f.finish().await;
}
