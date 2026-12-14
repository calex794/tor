//! Independent, deliberately simple oracle over code-owned retained facts.
//! No production SQL, scoring, or outbox validation function is used for answers.
use super::fixture::{at, event_for, fixture};
use std::collections::BTreeSet;
use tor_reading::{
    repositories::audience::PgAudience,
    services::audience::{ClosedReadingCounts, ClosedReadingQuality, ReadingTimeCounts},
};

const DAY: i64 = 86_400;
const HOUR: i64 = 3_600;
const MODES: [&str; 5] = ["free", "paid", "missing", "mismatch", "invalid"];

#[derive(Clone, Copy, Debug)]
struct Fact {
    user: i64,
    book: i64,
    chapter: i64,
    offset: i64,
    finish: bool,
    mode: &'static str,
}

impl Fact {
    fn verified(self) -> bool {
        matches!(self.mode, "free" | "paid")
    }
}

// Fixed input classes, including future facts, the exact exclusive end,
// every supported period boundary, and history older than both 90-day windows.
fn corpus() -> Vec<Fact> {
    let offsets = [
        -181 * DAY,
        -180 * DAY,
        -90 * DAY - 1,
        -90 * DAY,
        -60 * DAY,
        -30 * DAY - 1,
        -30 * DAY,
        -14 * DAY,
        -7 * DAY - 1,
        -7 * DAY,
        -2 * DAY - 1,
        -2 * DAY,
        -DAY - 1,
        -DAY,
        -HOUR - 1,
        -HOUR,
        -1,
        0,
        1,
    ];
    let mut facts = Vec::new();
    for user in 1_i64..=12 {
        for book in 1_i64..=3 {
            for chapter_index in 0_i64..3 {
                for finish in [false, true] {
                    let seed = user * 3 + book * 5 + chapter_index * 7 + i64::from(finish);
                    let i = usize::try_from(seed).unwrap();
                    facts.push(Fact {
                        user,
                        book,
                        chapter: user * 100 + book * 10 + chapter_index,
                        offset: offsets[i % offsets.len()],
                        finish,
                        mode: MODES[(i + usize::try_from(user).unwrap()) % MODES.len()],
                    });
                }
            }
        }
    }
    // Replay with conflicting time/proof: the existing canonical row wins.
    let replay: Vec<_> = facts
        .iter()
        .step_by(7)
        .map(|fact| Fact {
            offset: -1,
            mode: "free",
            ..*fact
        })
        .collect();
    facts.extend(replay);
    facts
}

// The migrated table has one retained row per event-kind/account/book/chapter.
// These inputs are inserted in this order; a replay does not replace the row.
fn retained(facts: &[Fact]) -> Vec<Fact> {
    let mut seen = BTreeSet::new();
    facts
        .iter()
        .copied()
        .filter(|f| seen.insert((f.finish, f.user, f.book, f.chapter)))
        .collect()
}

// Chronological scan of all retained valid facts, not the SQL candidate-join
// algorithm. A valid old first is remembered before window classification.
fn closed_oracle(rows: &[Fact], days: i32, public: &[i64]) -> [ClosedReadingCounts; 2] {
    let span = i64::from(days) * DAY;
    let mut ordered = rows.to_vec();
    ordered.sort_by_key(|f| f.offset);
    let mut firsts = BTreeSet::new();
    let mut result = [ClosedReadingCounts::default(); 2];
    for f in ordered {
        if !f.verified() || f.offset >= 0 {
            continue;
        }
        if f.finish && (!public.contains(&f.book) || !firsts.insert((f.user, f.book))) {
            continue;
        }
        if f.offset < -2 * span {
            continue;
        }
        let period = usize::from(f.offset < -span);
        if f.finish {
            result[period].completed_book_pairs += 1;
        } else {
            result[period].starts += 1;
        }
    }
    result
}

// Distinct unmatched hours, independently grouped from retained input facts.
// Start evidence is historical; completion evidence uses the current catalogue.
fn quality_oracle(rows: &[Fact], days: i32, public: &[i64]) -> [ClosedReadingQuality; 2] {
    let span = i64::from(days) * DAY;
    let mut hours = BTreeSet::new();
    for f in rows {
        if f.verified() || !(-2 * span..0).contains(&f.offset) {
            continue;
        }
        if f.finish && !public.contains(&f.book) {
            continue;
        }
        hours.insert((
            usize::from(f.offset < -span),
            f.finish,
            f.offset.div_euclid(HOUR),
        ));
    }
    let mut result = [ClosedReadingQuality::default(); 2];
    for (period, finish, _) in hours {
        if finish {
            result[period].completion_unknown_hours += 1;
        } else {
            result[period].start_unknown_hours += 1;
        }
    }
    result
}

// Hour-by-hour oracle: no catalogue filter for historically authorized C facts.
// A single unmatched retained fact makes that entire hour unknown.
fn hourly_oracle(rows: &[Fact], days: i32) -> Vec<Option<ReadingTimeCounts>> {
    let span = i64::from(days) * DAY;
    let slots = usize::try_from(2 * span / HOUR).unwrap();
    let mut result = vec![Some(ReadingTimeCounts::default()); slots];
    for f in rows {
        if !(-2 * span..0).contains(&f.offset) {
            continue;
        }
        let slot = usize::try_from((f.offset + 2 * span) / HOUR).unwrap();
        if !f.verified() {
            result[slot] = None;
        } else if let Some(counts) = &mut result[slot] {
            if f.finish {
                counts.chapter_completions += 1;
            } else {
                counts.starts += 1;
            }
        }
    }
    result
}

async fn check_closed(repo: &PgAudience, rows: &[Fact], public: &[i64], anchor: i64) {
    for days in [1, 7, 30, 90] {
        let expected = closed_oracle(rows, days, public);
        let report = repo.closed_report(days).await.unwrap();
        assert_eq!(report.until_epoch, anchor);
        assert_eq!(
            [report.current, report.previous],
            expected,
            "closed reading oracle: {days} days, public {public:?}"
        );
        assert_eq!(
            [report.current_quality, report.previous_quality],
            quality_oracle(rows, days, public),
            "closed reading quality oracle: {days} days, public {public:?}"
        );
    }
}

async fn check_hourly(repo: &PgAudience, rows: &[Fact], anchor: i64) {
    for days in [1, 7, 30, 90] {
        let expected = hourly_oracle(rows, days);
        let report = repo.time_report(days, "UTC").await.unwrap();
        assert_eq!(report.until_epoch, anchor);
        let actual: Vec<_> = report
            .previous
            .hours
            .iter()
            .chain(&report.current.hours)
            .map(|hour| hour.counts)
            .collect();
        assert_eq!(actual, expected, "hourly reading oracle: {days} days");
    }
}

#[tokio::test]
#[ignore = "requires migrated disposable PostgreSQL tor_ci"]
async fn closed_and_hourly_ports_match_independent_retained_fact_oracles() {
    let f = fixture("2026-11-11T12:34:56Z").await;
    f.books(3).await;
    let anchor = ::time::OffsetDateTime::parse(
        "2026-11-11T12:00:00Z",
        &::time::format_description::well_known::Rfc3339,
    )
    .unwrap()
    .unix_timestamp();
    let input = corpus();
    let rows = retained(&input);
    assert_eq!(rows.len(), 216);
    assert!(input.len() > rows.len());
    for fact in input {
        event_for(
            &f,
            (fact.user, fact.book),
            fact.chapter,
            &at(anchor + fact.offset),
            fact.finish,
            fact.mode,
        )
        .await;
    }
    let repo = PgAudience::new(f.app.clone());
    check_closed(&repo, &rows, &[1, 2, 3], anchor).await;
    check_hourly(&repo, &rows, anchor).await;
    // Catalogue removal cannot erase historical authorized starts or chapters.
    // Only the current public-book first-pair report has that catalogue scope.
    f.sql("DELETE FROM reader_return_public_books WHERE id=3")
        .await;
    check_closed(&repo, &rows, &[1, 2], anchor).await;
    check_hourly(&repo, &rows, anchor).await;
    f.finish().await;
}
