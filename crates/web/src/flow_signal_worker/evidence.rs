use super::SignalSources;
use tor_reading::services::audience::ClosedReadingReport;
use tor_recommendations::{
    domain::{exposure::ExposureSignalSummary, exposure_health::ExposureHealth},
    repositories::flow_signals::SignalObservation,
    services::flow_signals::{source_scope, Evidence, Rule, SignalWindow},
};
use tor_traffic_behavior::{
    domain::html_health::HtmlHealthReport, services::observed_audience::ObservedAudienceReport,
};

pub(super) fn unknown_window() -> SignalWindow {
    SignalWindow {
        until_epoch: None,
        label: "Источник недоступен; период не подтверждён".into(),
    }
}
fn closed_window(days: i32, until: i64) -> SignalWindow {
    let span = i64::from(days) * 86_400;
    SignalWindow {
        until_epoch: Some(until),
        label: format!(
            "{} — {}; ранее {} — {}",
            crate::flow_runtime::utc(until - span),
            crate::flow_runtime::utc(until),
            crate::flow_runtime::utc(until - 2 * span),
            crate::flow_runtime::utc(until - span)
        ),
    }
}
fn observation(
    rule: Rule,
    scope: &str,
    window: &SignalWindow,
    evidence: Evidence,
) -> SignalObservation {
    SignalObservation {
        rule,
        scope: scope.into(),
        window: window.clone(),
        evidence,
    }
}

pub(super) fn html(
    days: i32,
    report: Option<(ObservedAudienceReport, Option<HtmlHealthReport>)>,
) -> Vec<SignalObservation> {
    let scope = source_scope(&["html", "closed-utc-hours", "anonymous-v2"]);
    let mut evidence = Evidence::missing(true);
    let mut window = unknown_window();
    if let Some((report, health)) = report {
        evidence.available = true;
        evidence.expected_units = days * 24;
        evidence.current = report.current.saved_total;
        evidence.previous = report.previous.saved_total;
        window = closed_window(days, report.current.until_epoch);
        if let Some(health) =
            health.filter(|health| health.until_epoch == report.current.until_epoch)
        {
            evidence.current_units = health.current.confirmed_hours;
            evidence.previous_units = health.previous.confirmed_hours;
            evidence.known_discards =
                i64::from(health.current.loss_hours) + i64::from(health.previous.loss_hours);
            evidence.source_failed =
                health.current.error_hours > 0 || health.previous.error_hours > 0;
            if health.current.confirmed_hours == days * 24 && !health.current.has_failure() {
                evidence.current = Some(evidence.current.unwrap_or(0));
            }
            if health.previous.confirmed_hours == days * 24 && !health.previous.has_failure() {
                evidence.previous = Some(evidence.previous.unwrap_or(0));
            }
        }
    }
    [Rule::HtmlQuality, Rule::HtmlChange]
        .into_iter()
        .map(|rule| observation(rule, &scope, &window, evidence))
        .collect()
}
pub(super) fn reading(days: i32, report: Option<ClosedReadingReport>) -> Vec<SignalObservation> {
    let scope = source_scope(&["canonical-reading", "first-verified-start-and-book-pair-v1"]);
    let mut starts = Evidence::missing(true);
    let mut completions = starts;
    let mut window = unknown_window();
    if let Some(report) = report {
        window = closed_window(days, report.until_epoch);
        starts.available = true;
        starts.expected_units = days * 24;
        completions = starts;
        starts.current_units = starts.expected_units - report.current_quality.start_unknown_hours;
        starts.previous_units = starts.expected_units - report.previous_quality.start_unknown_hours;
        starts.current =
            (report.current_quality.start_unknown_hours == 0).then_some(report.current.starts);
        starts.previous =
            (report.previous_quality.start_unknown_hours == 0).then_some(report.previous.starts);
        completions.current_units =
            completions.expected_units - report.current_quality.completion_unknown_hours;
        completions.previous_units =
            completions.expected_units - report.previous_quality.completion_unknown_hours;
        completions.current = (report.current_quality.completion_unknown_hours == 0)
            .then_some(report.current.completed_book_pairs);
        completions.previous = (report.previous_quality.completion_unknown_hours == 0)
            .then_some(report.previous.completed_book_pairs);
    }
    vec![
        observation(Rule::ReadingStarts, &scope, &window, starts),
        observation(Rule::ReadingCompletions, &scope, &window, completions),
    ]
}
fn ack(rendered: i64, opportunities: i64) -> Option<i32> {
    (opportunities > 0)
        .then(|| (i128::from(rendered) * 1000 / i128::from(opportunities)).clamp(0, 1000) as i32)
}
/// Health-only policy evidence preserves explicit gaps/errors, not fabricated
/// zero card counts. An incomplete current window cannot qualify these rules.
pub(super) fn exposure_coverage(
    days: i32,
    sources: &SignalSources,
    health: ExposureHealth,
    compact: bool,
) -> Vec<SignalObservation> {
    let scope = source_scope(&[
        if compact { "cards-compact" } else { "cards" },
        "closed-utc-hours-ttl900",
        sources.origin.as_deref().unwrap_or("unconfigured"),
    ]);
    let window = closed_window(days, health.until_epoch);
    let mut quality = Evidence::missing(sources.observations_enabled);
    quality.available = true;
    quality.expected_units = days * 24;
    quality.current_units = health.current.confirmed_hours;
    quality.previous_units = health.previous.confirmed_hours;
    quality.known_discards =
        i64::from(health.current.loss_hours) + i64::from(health.previous.loss_hours);
    quality.source_failed = health.current.error_hours > 0 || health.previous.error_hours > 0;
    let mut entities = quality;
    entities.known_discards = i64::from(health.current.loss_hours);
    entities.source_failed = health.current.error_hours > 0;
    vec![
        observation(Rule::ExposureQuality, &scope, &window, quality),
        observation(Rule::ExposureChange, &scope, &window, quality),
        observation(Rule::UnderexposedBooks, &scope, &window, entities),
        observation(Rule::UnderexposedGenres, &scope, &window, entities),
    ]
}

pub(super) fn exposure(
    days: i32,
    sources: &SignalSources,
    report: Option<(ExposureSignalSummary, ExposureHealth)>,
    compact: bool,
) -> Vec<SignalObservation> {
    let scope = source_scope(&[
        if compact { "cards-compact" } else { "cards" },
        "closed-utc-hours-ttl900",
        sources.origin.as_deref().unwrap_or("unconfigured"),
    ]);
    let mut quality = Evidence::missing(sources.observations_enabled);
    let mut books = quality;
    let mut genres = quality;
    let mut window = unknown_window();
    if let Some((report, health)) =
        report.filter(|(report, health)| report.until_epoch == health.until_epoch)
    {
        window = closed_window(days, report.until_epoch);
        quality.available = true;
        quality.expected_units = days * 24;
        quality.current_units = health.current.confirmed_hours;
        quality.previous_units = health.previous.confirmed_hours;
        quality.known_discards =
            i64::from(health.current.loss_hours) + i64::from(health.previous.loss_hours);
        quality.source_failed = health.current.error_hours > 0 || health.previous.error_hours > 0;
        quality.current = report.current.known_views();
        quality.previous = report.previous.known_views();
        quality.current_ack_per_mille = ack(report.current.rendered, report.current.opportunities);
        quality.previous_ack_per_mille =
            ack(report.previous.rendered, report.previous.opportunities);
        quality.current_sample = report.current.rendered;
        quality.previous_sample = report.previous.rendered;
        quality.current_opportunities = report.current.opportunities;
        quality.previous_opportunities = report.previous.opportunities;
        books = quality;
        books.current = Some(report.low_observed_books);
        books.previous = None;
        books.known_discards = i64::from(health.current.loss_hours);
        books.source_failed = health.current.error_hours > 0;
        books.unknown_entities = report.unknown_books;
        genres = books;
        genres.current = Some(report.genres.low_observed);
        genres.unknown_entities = report.genres.unknown;
    }
    vec![
        observation(Rule::ExposureQuality, &scope, &window, quality),
        observation(Rule::ExposureChange, &scope, &window, quality),
        observation(Rule::UnderexposedBooks, &scope, &window, books),
        observation(Rule::UnderexposedGenres, &scope, &window, genres),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_reading::services::audience::{ClosedReadingCounts, ClosedReadingQuality};
    use tor_recommendations::services::flow_signals::{
        evaluate, transition, Episode, Reason, Status,
    };

    fn report() -> ClosedReadingReport {
        ClosedReadingReport {
            days: 1,
            measured_at_utc: "2026-12-14T12:05:00Z".into(),
            until_epoch: 1_797_249_600,
            current: ClosedReadingCounts {
                starts: 60,
                completed_book_pairs: 60,
            },
            previous: ClosedReadingCounts {
                starts: 100,
                completed_book_pairs: 100,
            },
            current_quality: ClosedReadingQuality::default(),
            previous_quality: ClosedReadingQuality::default(),
        }
    }

    #[test]
    fn compact_health_only_keeps_source_failures_and_does_not_invent_zero_views() {
        use tor_recommendations::domain::exposure_health::ExposureHealthPeriod;

        let sources = SignalSources {
            observations_enabled: true,
            ..Default::default()
        };
        let health = ExposureHealth {
            until_epoch: 1_797_249_600,
            current: ExposureHealthPeriod {
                confirmed_hours: 23,
                error_hours: 1,
                loss_hours: 0,
            },
            previous: ExposureHealthPeriod::default(),
        };
        let signals = exposure_coverage(1, &sources, health, true);
        assert!(signals.iter().all(|s| s.evidence.current.is_none()));
        assert_eq!(
            evaluate(signals[0].rule, signals[0].evidence)
                .unwrap()
                .reason,
            Reason::SourceFailure
        );
        assert_eq!(
            evaluate(signals[0].rule, signals[0].evidence)
                .unwrap()
                .status,
            Status::Active
        );
        for signal in &signals[1..] {
            assert_eq!(
                evaluate(signal.rule, signal.evidence).unwrap().status,
                Status::Unknown
            );
        }
    }

    #[test]
    fn incomplete_reading_proof_hours_block_only_the_affected_rule() {
        let mut data = report();
        // True drop on fully verified retained facts still opens a signal.
        for observation in reading(1, Some(data.clone())) {
            let result = evaluate(observation.rule, observation.evidence).unwrap();
            assert_eq!(result.status, Status::Active);
            assert_eq!(result.reason, Reason::RecordedDrop);
        }
        data.current_quality.start_unknown_hours = 1;
        let observations = reading(1, Some(data.clone()));
        let start = &observations[0];
        let completion = &observations[1];
        assert_eq!(start.rule, Rule::ReadingStarts);
        assert_eq!(start.evidence.current_units, 23);
        assert_eq!(start.evidence.previous_units, 24);
        assert_eq!(start.evidence.current, None);
        assert_eq!(start.evidence.previous, Some(100));
        assert_eq!(
            evaluate(start.rule, start.evidence).unwrap().reason,
            Reason::PartialCoverage
        );
        assert_eq!(completion.evidence.current, Some(60));
        assert_eq!(
            evaluate(completion.rule, completion.evidence)
                .unwrap()
                .status,
            Status::Active
        );

        data.previous_quality.completion_unknown_hours = 2;
        let observations = reading(1, Some(data.clone()));
        assert_eq!(observations[1].evidence.previous_units, 22);
        assert_eq!(observations[1].evidence.previous, None);
        let episode = Episode {
            sequence: 1,
            reason: Some(Reason::RecordedDrop),
            opened_ms: Some(1),
            opening_emitted: true,
            last_notice_ms: Some(1),
        };
        for observation in observations {
            let result = evaluate(observation.rule, observation.evidence).unwrap();
            assert_eq!(result.status, Status::Unknown);
            assert_eq!(result.reason, Reason::PartialCoverage);
            let next = transition(episode, result, 90_000_000);
            assert_eq!(next.episode, episode);
            assert_eq!(next.event, None);
        }
        // A genuine zero on a verified retained window remains zero.
        data.current = ClosedReadingCounts::default();
        data.current_quality = ClosedReadingQuality::default();
        data.previous_quality = ClosedReadingQuality::default();
        for observation in reading(1, Some(data)) {
            assert_eq!(observation.evidence.current, Some(0));
            assert!(observation.evidence.comparable());
            assert_eq!(
                evaluate(observation.rule, observation.evidence)
                    .unwrap()
                    .status,
                Status::Active
            );
        }
    }
}
