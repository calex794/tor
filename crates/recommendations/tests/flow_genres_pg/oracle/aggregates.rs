//! Counter oracle uses the input rows, not report SQL or its classifier.
use super::{filter, fixed_reader, Fixture, ANCHOR, HOUR};
use std::collections::{BTreeMap, BTreeSet};
use tor_contracts::exposure::ExposureSurface;
use tor_recommendations::{
    domain::exposure::{Counts, ExposureFilter, ObservationClass},
    repositories::exposure::PgExposure,
};

type Counters = [i64; 6];
type Periods = [Counters; 2];

#[derive(Clone, Copy)]
struct Sample {
    book: i64,
    offset: i64,
    surface: &'static str,
    campaign: i64,
    counts: Counters,
}

fn sample(book: i64, offset: i64, counts: Counters) -> Sample {
    Sample {
        book,
        offset,
        surface: "home",
        campaign: 0,
        counts,
    }
}

fn corpus() -> Vec<Sample> {
    let mut rows = vec![
        sample(1, -2, [25, 20, 4, 9, 2, 6]),
        sample(2, -2, [25, 19, 0, 3, 5, 1]),
        sample(3, -2, [25, 20, 5, 0, 1, 0]),
        sample(4, -2, [26, 20, 1, 2, 4, 2]),
        sample(5, -2, [10, 8, 0, 1, 1, 3]),
        Sample {
            surface: "reader_end",
            campaign: 17,
            ..sample(5, -2, [15, 12, 0, 4, 1, 2])
        },
        // Stored counters for a book outside the current public projection.
        sample(99, -2, [100, 100, 99, 99, 0, 0]),
    ];
    // Exact boundaries for every supported period, both windows and outside.
    for offset in [
        -4321, -4320, -2161, -2160, -1441, -1440, -721, -720, -337, -336, -169, -168, -49, -48,
        -25, -24, -1, 0, 1,
    ] {
        rows.push(Sample {
            surface: "catalog",
            ..sample(3, offset, [5, 4, 1, 2, 1, 3])
        });
    }
    rows
}

fn add(target: &mut Counters, values: Counters) {
    for (total, value) in target.iter_mut().zip(values) {
        *total += value;
    }
}

fn counts(row: Counts) -> Counters {
    [
        row.opportunities,
        row.rendered,
        row.views,
        row.clicks,
        row.expired_unobserved,
        row.replayed,
    ]
}

fn class([opportunities, rendered, views, ..]: Counters) -> ObservationClass {
    // Independent integer ratio, including equality at the 80% boundary.
    if opportunities == 0 || rendered < 20 || rendered * 5 < opportunities * 4 {
        ObservationClass::Unknown
    } else if views < 5 {
        ObservationClass::LowObserved
    } else {
        ObservationClass::Observed
    }
}

async fn insert(f: &Fixture, row: Sample) {
    let slot = if row.campaign > 0 {
        "chapter_end_free"
    } else {
        ""
    };
    sqlx::query(
        "INSERT INTO flow_observation_hourly
         (bucket,book_id,surface,campaign_id,slot,opportunities,rendered,views,
          clicks,expired_unobserved,replayed)
         VALUES(to_timestamp($1::double precision),$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(ANCHOR + row.offset * HOUR)
    .bind(row.book)
    .bind(row.surface)
    .bind(row.campaign)
    .bind(slot)
    .bind(row.counts[0])
    .bind(row.counts[1])
    .bind(row.counts[2])
    .bind(row.counts[3])
    .bind(row.counts[4])
    .bind(row.counts[5])
    .execute(&f.pool)
    .await
    .unwrap();
}

async fn compare(
    store: &PgExposure,
    rows: &[Sample],
    books: &BTreeMap<i64, Vec<String>>,
    query: &ExposureFilter,
) {
    let span = i64::from(query.days) * 24;
    let mut per_book: BTreeMap<i64, Periods> = books.keys().map(|id| (*id, [[0; 6]; 2])).collect();
    let mut placements: BTreeMap<(&str, bool), Periods> = BTreeMap::new();
    let mut total = [[0; 6]; 2];
    for row in rows {
        let editorial = row.campaign > 0;
        if !(-2 * span..0).contains(&row.offset)
            || query.surface.is_some_and(|s| s.as_str() != row.surface)
            || query.editorial.is_some_and(|e| e != editorial)
        {
            continue;
        }
        let Some(book) = per_book.get_mut(&row.book) else {
            continue;
        };
        let period = usize::from(row.offset < -span);
        add(&mut book[period], row.counts);
        add(&mut total[period], row.counts);
        let entry = placements.entry((row.surface, editorial)).or_default();
        add(&mut entry[period], row.counts);
    }

    let report = store.report_closed(query).await.unwrap();
    assert_eq!(report.until_epoch, ANCHOR);
    assert_eq!(report.books, i64::try_from(books.len()).unwrap());
    assert_eq!(
        [counts(report.current), counts(report.previous)],
        total,
        "exposure counters oracle: {} days",
        query.days
    );
    let mut low = 0;
    let mut unknown = 0;
    let mut detail = Vec::new();
    let mut groups: BTreeMap<&str, (i64, Counters)> = BTreeMap::new();
    for (id, periods) in &per_book {
        let category = class(periods[0]);
        low += i64::from(category == ObservationClass::LowObserved);
        unknown += i64::from(category == ObservationClass::Unknown);
        if *id > query.after && query.class.is_none_or(|c| c == category) {
            detail.push((*id, *periods));
        }
        let labels: BTreeSet<_> = books[id].iter().map(String::as_str).collect();
        for label in labels {
            let group = groups.entry(label).or_default();
            group.0 += 1;
            add(&mut group.1, periods[0]);
        }
    }
    assert_eq!(report.low_observed_books, low);
    assert_eq!(report.unknown_books, unknown);
    let actual: Vec<_> = report
        .rows
        .iter()
        .map(|r| (r.id, [counts(r.counts), counts(r.previous)]))
        .collect();
    assert_eq!(actual, detail);
    assert_eq!(report.next, None);
    let actual_placements: BTreeMap<_, _> = report
        .placements
        .iter()
        .map(|p| {
            (
                (p.surface.as_str(), p.editorial),
                [counts(p.current), counts(p.previous)],
            )
        })
        .collect();
    assert_eq!(actual_placements, placements);
    let actual_groups: BTreeMap<_, _> = report
        .groups
        .iter()
        .filter(|g| g.kind == "genre")
        .map(|g| (g.label.as_str(), (g.books, counts(g.counts))))
        .collect();
    assert_eq!(actual_groups, groups);
    let low_labels: Vec<_> = groups
        .iter()
        .filter(|(_, (_, value))| class(*value) == ObservationClass::LowObserved)
        .map(|(label, _)| (*label).to_owned())
        .collect();
    let unknown_genres = groups
        .values()
        .filter(|(_, value)| class(*value) == ObservationClass::Unknown)
        .count();
    assert_eq!(report.genres.genres, i64::try_from(groups.len()).unwrap());
    assert_eq!(
        report.genres.low_observed,
        i64::try_from(low_labels.len()).unwrap()
    );
    assert_eq!(report.genres.low_labels, low_labels);
    assert_eq!(
        report.genres.unknown,
        i64::try_from(unknown_genres).unwrap()
    );
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 and current migrations"]
async fn closed_counter_reports_match_independent_source_and_group_oracle() {
    let f = Fixture::new().await;
    let mut books = BTreeMap::new();
    for (id, labels) in [
        (1, vec!["a", "a", "b"]),
        (2, vec!["b"]),
        (3, vec!["a"]),
        (4, vec!["c"]),
        (5, vec!["a", "c"]),
        (6, vec!["d"]),
    ] {
        let genres: Vec<String> = labels.into_iter().map(str::to_owned).collect();
        f.book(id, genres.clone()).await;
        books.insert(id, genres);
    }
    let rows = corpus();
    assert_eq!(rows.len(), 26);
    for row in &rows {
        insert(&f, *row).await;
    }
    let pool = fixed_reader(&f).await;
    let store = PgExposure::new(pool.clone());
    for days in [1, 7, 30, 90] {
        let mut query = filter();
        query.days = days;
        compare(&store, &rows, &books, &query).await;
        query.surface = Some(ExposureSurface::Home);
        compare(&store, &rows, &books, &query).await;
        query.surface = None;
        query.editorial = Some(true);
        compare(&store, &rows, &books, &query).await;
        query.editorial = Some(false);
        compare(&store, &rows, &books, &query).await;
        query.editorial = None;
        query.after = 2;
        query.class = Some(ObservationClass::LowObserved);
        compare(&store, &rows, &books, &query).await;
    }
    sqlx::query("DELETE FROM source_books WHERE id=1")
        .execute(&f.pool)
        .await
        .unwrap();
    books.remove(&1);
    compare(&store, &rows, &books, &filter()).await;
    pool.close().await;
    f.cleanup().await;
}
