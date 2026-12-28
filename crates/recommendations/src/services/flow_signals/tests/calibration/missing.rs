//! Offline missingness controls; complete-looking evidence is not ground truth.
use super::super::{transition, Episode, Evidence, Reason};
use super::dependence::Rng;
use super::{complete, evaluate, poisson, Rule, Status, RULES};

const PATHS: usize = 4096;
const MINIMUM: usize = 100;
const CASES: usize = 9;

fn cumulative(mean: f64) -> Vec<f64> {
    let mut cdf: Vec<f64> = poisson(mean)
        .into_iter()
        .scan(0.0, |sum, mass| {
            *sum += mass;
            Some(*sum)
        })
        .collect();
    *cdf.last_mut().unwrap() = 1.0;
    cdf
}

fn draw(rng: &mut Rng, cdf: &[f64]) -> usize {
    let value = rng.uniform();
    cdf.iter().position(|&p| p >= value).unwrap()
}

fn comparison(current: Option<usize>, sum: usize, n: usize) -> Status {
    let Some(current) = current else {
        return Status::Unknown;
    };
    if n == 0 || sum < MINIMUM * n {
        Status::Unknown
    } else if 10 * current * n <= 7 * sum {
        Status::Active
    } else {
        Status::Healthy
    }
}

// Candidate Pool4 with strict proof, versus two deliberately unsafe controls.
// Healthy here means only no flag on that comparison, never proven recovery.
fn policies(current: Option<usize>, proved: bool, history: [Option<usize>; 4]) -> [Status; 3] {
    let sum: usize = history.iter().flatten().copied().sum();
    let n = history.iter().flatten().count();
    let strict = if proved && n == history.len() {
        comparison(current, sum, n)
    } else {
        Status::Unknown
    };
    [
        strict,
        comparison(Some(current.unwrap_or(0)), sum, history.len()),
        comparison(current, sum, n),
    ]
}

fn index(status: Status) -> usize {
    match status {
        Status::Active => 0,
        Status::Healthy => 1,
        Status::Unknown => 2,
        Status::Disabled => panic!("unexpected disabled offline candidate"),
    }
}

#[test]
fn paired_loss_and_true_drop_are_indistinguishable_without_quality_evidence() {
    let tables = [cumulative(200.0), cumulative(120.0), cumulative(80.0)];
    let mut rng = Rng(0x3c6e_f372);
    let mut totals = [[[0_usize; 3]; 3]; CASES];
    for _ in 0..PATHS {
        let history: [usize; 4] = std::array::from_fn(|_| draw(&mut rng, &tables[0]));
        let retained = draw(&mut rng, &tables[1]);
        let missed = draw(&mut rng, &tables[2]);
        let current = retained + missed;
        let full = history.map(Some);
        let mut missing_high = full;
        let mut missing_low = full;
        let high = history.iter().max().unwrap();
        let low = history.iter().min().unwrap();
        missing_high[history.iter().position(|v| v == high).unwrap()] = None;
        missing_low[history.iter().position(|v| v == low).unwrap()] = None;

        // Genuine 40% intensity drop and independent 40% thinning of a stable
        // process have exactly the same recorded count in this coupled model.
        let genuine = policies(Some(retained), true, full);
        let hidden = policies(Some(retained), true, full);
        assert_eq!(genuine, hidden);
        let rows = [
            policies(Some(current), true, full),
            genuine,
            hidden,
            policies(Some(retained), false, full),
            policies(Some(retained), false, full),
            policies(None, false, full),
            policies(Some(retained), true, missing_high),
            policies(Some(retained), true, missing_low),
            policies(Some(current), true, [None; 4]),
        ];
        for (row, results) in totals.iter_mut().zip(rows) {
            for (policy, status) in row.iter_mut().zip(results) {
                policy[index(status)] += 1;
            }
        }
    }

    assert_eq!(
        totals,
        [
            [[0, 4096, 0], [0, 4096, 0], [0, 4096, 0]],
            [[3876, 220, 0], [3876, 220, 0], [3876, 220, 0]],
            [[3876, 220, 0], [3876, 220, 0], [3876, 220, 0]],
            [[0, 0, 4096], [3876, 220, 0], [3876, 220, 0]],
            [[0, 0, 4096], [3876, 220, 0], [3876, 220, 0]],
            [[0, 0, 4096], [4096, 0, 0], [0, 0, 4096]],
            [[0, 0, 4096], [237, 3859, 0], [3733, 363, 0]],
            [[0, 0, 4096], [533, 3563, 0], [3983, 113, 0]],
            [[0, 0, 4096], [0, 0, 4096], [0, 0, 4096]],
        ]
    );
    println!("missingness [active, no flag, unknown]: {totals:?}");
}

fn assert_unknown_preserves_episode(rule: Rule, evidence: Evidence, reason: Reason) {
    let active = evaluate(rule, complete(Some(0), Some(200))).unwrap();
    assert_eq!(active.status, Status::Active);
    let episode = transition(Episode::default(), active, 1).episode;
    let result = evaluate(rule, evidence).unwrap();
    assert_eq!(result.status, Status::Unknown);
    assert_eq!(result.reason, reason);
    let existing = transition(episode, result, 2);
    assert_eq!(existing.episode, episode);
    assert_eq!(existing.event, None);
    let fresh = transition(Episode::default(), result, 2);
    assert_eq!(fresh.episode, Episode::default());
    assert_eq!(fresh.event, None);
}

#[test]
fn real_evaluator_and_episode_gate_reject_incomplete_evidence() {
    let e = complete(Some(0), Some(200));
    let cases = [
        (
            Evidence {
                current_units: 23,
                ..e
            },
            Reason::PartialCoverage,
        ),
        (
            Evidence {
                previous_units: 23,
                ..e
            },
            Reason::PartialCoverage,
        ),
        (
            Evidence {
                known_discards: 1,
                ..e
            },
            Reason::DiscardedObservations,
        ),
        (
            Evidence {
                source_failed: true,
                ..e
            },
            Reason::SourceFailure,
        ),
        (Evidence { current: None, ..e }, Reason::MissingMeasurement),
        (
            Evidence {
                previous: None,
                ..e
            },
            Reason::MissingMeasurement,
        ),
        (Evidence::missing(true), Reason::SourceUnavailable),
    ];
    for (rule, _) in RULES {
        for (evidence, reason) in cases {
            assert_unknown_preserves_episode(rule, evidence, reason);
        }
    }
    for evidence in [
        Evidence {
            current_ack_per_mille: Some(799),
            ..e
        },
        Evidence {
            previous_ack_per_mille: Some(799),
            ..e
        },
        Evidence {
            current_sample: 19,
            ..e
        },
        Evidence {
            previous_sample: 19,
            ..e
        },
        Evidence {
            current_ack_per_mille: None,
            ..e
        },
        Evidence {
            previous_ack_per_mille: None,
            ..e
        },
    ] {
        assert_unknown_preserves_episode(Rule::ExposureChange, evidence, Reason::ObserverCoverage);
    }
}
