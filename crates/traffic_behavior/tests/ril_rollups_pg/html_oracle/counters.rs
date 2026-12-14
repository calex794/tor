//! Reference input ledger, not the production aggregation code.
use super::{fixed_reader, Fixture, HOUR};
use std::collections::BTreeMap;
use tor_contracts::flow::{AcquisitionChannel, RouteSurface};
use tor_traffic_behavior::{
    domain::RollupDelta,
    repositories::{PgFlowAudience, PgRilRollups},
    services::observed_audience::ObservedPeriod,
    FlowPageview,
};
use uuid::Uuid;

type Key = (i64, i16, i16);
type Ledger = BTreeMap<Key, i64>;
type Dimensions = [Option<i64>; 4];

const SURFACES: [RouteSurface; 4] = [
    RouteSurface::Home,
    RouteSurface::Catalogue,
    RouteSurface::BookDetail,
    RouteSurface::ChapterReader,
];
const SOURCES: [AcquisitionChannel; 4] = [
    AcquisitionChannel::ExternalOrganicSearch,
    AcquisitionChannel::ExternalReferral,
    AcquisitionChannel::ExternalPaid,
    AcquisitionChannel::DirectOrUnknown,
];

fn add(target: &mut Option<i64>, value: i64) {
    *target = Some(target.unwrap_or(0) + value);
}

fn batch(anchor: i64, run: usize, expected: &mut Ledger) -> RollupDelta {
    let mut delta = RollupDelta::default();
    let offsets = [
        -4318, -2161, -2160, -721, -720, -337, -336, -169, -168, -49, -48, -25, -24, -2, -1, 0, 1,
    ];
    for (index, offset) in offsets.into_iter().enumerate() {
        let hour = anchor + offset * HOUR;
        for (s, surface) in SURFACES.into_iter().enumerate() {
            let a = (index + s + run) % SOURCES.len();
            let count = i64::try_from((index + s + run) % 4 + 1).unwrap();
            let page = FlowPageview {
                surface,
                acquisition_hint: SOURCES[a],
            };
            for _ in 0..count {
                assert_eq!(delta.record_observed_flow(page, Some(hour)), Some(true));
            }
            // Reference ledger uses the source dimensions, not exported delta rows.
            let key = (hour, i16::try_from(s).unwrap(), i16::try_from(a).unwrap());
            *expected.entry(key).or_default() += count;
        }
    }
    let page = FlowPageview {
        surface: RouteSurface::Home,
        acquisition_hint: AcquisitionChannel::DirectOrUnknown,
    };
    assert_eq!(delta.record_observed_flow(page, None), Some(false));
    assert_eq!(
        delta.record_observed_flow(page, Some(anchor + 1)),
        Some(false)
    );
    // These are valid aligned inputs, but outside durable admission bounds.
    for hour in [anchor - 181 * 24 * HOUR, anchor + 48 * HOUR] {
        assert_eq!(delta.record_observed_flow(page, Some(hour)), Some(true));
    }
    assert_eq!(
        delta.record_observed_flow(
            FlowPageview {
                surface: RouteSurface::AuthenticatedPage,
                ..page
            },
            Some(anchor - HOUR),
        ),
        None
    );
    delta
}

async fn saved(f: &Fixture) -> Ledger {
    let rows: Vec<(i64, i16, i16, i64)> = sqlx::query_as(
        "SELECT extract(epoch FROM bucket)::bigint,surface_code,acquisition_hint,html_requests
         FROM ril_flow_observed_hourly",
    )
    .fetch_all(&f.app)
    .await
    .unwrap();
    rows.into_iter()
        .map(|(hour, surface, source, count)| ((hour, surface, source), count))
        .collect()
}

fn hour_values(ledger: &Ledger, hour: i64) -> (Dimensions, Dimensions) {
    let mut surface = [None; 4];
    let mut source = [None; 4];
    for (&(s_hour, s, a), &count) in ledger.range((hour, 0, 0)..=(hour, 3, 3)) {
        assert_eq!(s_hour, hour);
        add(&mut surface[usize::try_from(s).unwrap()], count);
        add(&mut source[usize::try_from(a).unwrap()], count);
    }
    (surface, source)
}

fn check(period: &ObservedPeriod, ledger: &Ledger, from: i64, hours: i64) {
    assert_eq!(period.from_epoch, from);
    assert_eq!(period.until_epoch, from + hours * HOUR);
    assert_eq!(period.hours.len(), usize::try_from(hours).unwrap());
    let mut surfaces = [None; 4];
    let mut sources = [None; 4];
    let mut total = None;
    let mut recorded = 0;
    let mut by_slot = [[None; 24]; 7];
    let mut expected_slots = [[0; 24]; 7];
    let mut recorded_slots = [[0; 24]; 7];
    for (index, actual) in period.hours.iter().enumerate() {
        let hour = from + i64::try_from(index).unwrap() * HOUR;
        let (s, a) = hour_values(ledger, hour);
        assert_eq!(actual.epoch, hour);
        assert_eq!(actual.views, s, "HTML report oracle: surfaces at {hour}");
        assert_eq!(actual.sources, a, "HTML report oracle: sources at {hour}");
        let day = usize::try_from((hour.div_euclid(86_400) + 3).rem_euclid(7)).unwrap();
        let slot = usize::try_from(hour.div_euclid(HOUR).rem_euclid(24)).unwrap();
        assert_eq!(actual.weekday, day);
        assert_eq!(actual.local_hour, slot);
        assert_eq!(actual.offset_minutes, 0);
        expected_slots[day][slot] += 1;
        if s.iter().any(Option::is_some) {
            recorded += 1;
            recorded_slots[day][slot] += 1;
        }
        for i in 0..4 {
            if let Some(value) = s[i] {
                add(&mut surfaces[i], value);
                add(&mut total, value);
                add(&mut by_slot[day][slot], value);
            }
            if let Some(value) = a[i] {
                add(&mut sources[i], value);
            }
        }
    }
    assert_eq!(period.surfaces, surfaces);
    assert_eq!(period.sources, sources);
    assert_eq!(period.saved_total, total);
    assert_eq!(period.recorded_hours, recorded);
    assert_eq!(period.weekday_hour, by_slot);
    assert_eq!(period.expected_slots, expected_slots);
    assert_eq!(period.recorded_slots, recorded_slots);
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL tor_ci with canonical migrations"]
async fn ril_batches_and_closed_html_reports_match_independent_input_ledger() {
    let f = Fixture::new().await;
    let anchor = f.hour().await;
    let writer = PgRilRollups::new(f.app.clone());
    let mut expected = Ledger::new();
    let mut first = None;
    for run in 0..3 {
        let id = Uuid::new_v4().to_string();
        let delta = batch(anchor, run, &mut expected);
        assert!(writer.enqueue(&id, &delta).await.unwrap());
        assert!(!writer.enqueue(&id, &RollupDelta::default()).await.unwrap());
        let claim = writer.claim_next().await.unwrap().unwrap();
        assert!(writer.materialize(&claim).await.unwrap());
        assert!(!writer.materialize(&claim).await.unwrap());
        assert_eq!(
            saved(&f).await,
            expected,
            "HTML materialization oracle: ledger"
        );
        if run == 0 {
            first = Some((id, delta));
        }
    }
    // A legacy tombstone may expire while the projection receipt still exists.
    let (id, delta) = first.unwrap();
    sqlx::query("DELETE FROM ril_flush_flow_observed WHERE batch_id=$1")
        .bind(&id)
        .execute(&f.app)
        .await
        .unwrap();
    sqlx::query("DELETE FROM ril_flush_batches WHERE batch_id=$1")
        .bind(&id)
        .execute(&f.app)
        .await
        .unwrap();
    assert!(writer.enqueue(&id, &delta).await.unwrap());
    let claim = writer.claim_next().await.unwrap().unwrap();
    assert!(writer.materialize(&claim).await.unwrap());
    assert_eq!(
        saved(&f).await,
        expected,
        "HTML materialization oracle: replay"
    );
    let receipts: (i64, i64) = sqlx::query_as(
        "SELECT count(*),sum(discarded_events)::bigint FROM ril_flow_observed_receipts",
    )
    .fetch_one(&f.app)
    .await
    .unwrap();
    assert_eq!(receipts, (3, 12), "HTML materialization oracle: receipts");

    // Pin receipt time for the report, independently of event hour. The two
    // extra cells exercise measured zero and the exact 180-day read boundary.
    sqlx::query("UPDATE ril_flow_observed_receipts SET materialized_at=to_timestamp($1::bigint)")
        .bind(anchor - HOUR)
        .execute(&f.app)
        .await
        .unwrap();
    for (offset, value) in [(-3, 0), (-4320, 7), (-4321, 13)] {
        let hour = anchor + offset * HOUR;
        sqlx::query(
            "INSERT INTO ril_flow_observed_hourly
             VALUES(to_timestamp($1::bigint),0,0,$2)",
        )
        .bind(hour)
        .bind(value as i64)
        .execute(&f.app)
        .await
        .unwrap();
        expected.insert((hour, 0, 0), i64::from(value));
    }
    let pool = fixed_reader(&f, anchor).await;
    let reader = PgFlowAudience::new(pool.clone());
    for days in [1, 7, 30, 90] {
        let report = reader.observed_report(days, "UTC").await.unwrap();
        let hours = i64::from(days) * 24;
        assert_eq!(report.persisted_discards, 12);
        check(&report.current, &expected, anchor - hours * HOUR, hours);
        check(
            &report.previous,
            &expected,
            anchor - 2 * hours * HOUR,
            hours,
        );
    }
    pool.close().await;
    f.finish().await;
}
