//! Offline calibration of the current descriptive rule, not production telemetry.
//! Independent Poisson count windows are an optimistic reference model.
use super::{complete, evaluate, Rule, Status};

const MAX_COUNT: usize = 600;
const RULES: [(Rule, usize); 6] = [
    (Rule::ReadingStarts, 50),
    (Rule::ReadingCompletions, 50),
    (Rule::HtmlChange, 100),
    (Rule::ExposureChange, 100),
    (Rule::GoogleClicks, 100),
    (Rule::YandexClicks, 100),
];

fn poisson(mean: f64) -> Vec<f64> {
    let mut mass = vec![(-mean).exp()];
    for count in 1..=MAX_COUNT {
        let n = f64::from(u32::try_from(count).unwrap());
        mass.push(mass[count - 1] * mean / n);
    }
    assert!((mass.iter().sum::<f64>() - 1.0).abs() < 1e-10);
    mass
}

#[derive(Debug)]
struct Rates {
    active: f64,
    unknown: f64,
    healthy: f64,
}

fn rates(mean: f64, ratio: f64, minimum: usize) -> Rates {
    let previous = poisson(mean);
    let current = poisson(mean * ratio);
    let cdf: Vec<f64> = current
        .into_iter()
        .scan(0.0, |sum, mass| {
            *sum += mass;
            Some(*sum)
        })
        .collect();
    let mut result = Rates {
        active: 0.0,
        unknown: 0.0,
        healthy: 0.0,
    };
    for (count, mass) in previous.into_iter().enumerate() {
        if count < minimum {
            result.unknown += mass;
        } else {
            let probability = cdf[7 * count / 10].clamp(0.0, 1.0);
            result.active += mass * probability;
            result.healthy += mass * (1.0 - probability);
        }
    }
    assert!((result.active + result.unknown + result.healthy - 1.0).abs() < 1e-10);
    result
}

#[test]
fn poisson_grid_matches_actual_change_evaluator() {
    // The independent integer reference is exhaustive within the bounded grid.
    // The statistical mass calculation then uses this same checked decision table.
    for (rule, minimum) in RULES {
        for previous in 0..=MAX_COUNT {
            for current in 0..=MAX_COUNT {
                let expected = if previous < minimum {
                    Status::Unknown
                } else if current <= 7 * previous / 10 {
                    Status::Active
                } else {
                    Status::Healthy
                };
                let e = complete(
                    Some(i64::try_from(current).unwrap()),
                    Some(i64::try_from(previous).unwrap()),
                );
                assert_eq!(
                    evaluate(rule, e).unwrap().status,
                    expected,
                    "{rule:?}, {current}, {previous}"
                );
            }
        }
        let mut incomplete = complete(Some(0), Some(200));
        incomplete.current_units -= 1;
        assert_eq!(evaluate(rule, incomplete).unwrap().status, Status::Unknown);
        incomplete.current_units += 1;
        incomplete.known_discards = 1;
        assert_eq!(evaluate(rule, incomplete).unwrap().status, Status::Unknown);
    }
}

#[test]
fn poisson_calibration_exposes_false_alert_and_abstention_tradeoff() {
    println!("minimum,mean,ratio,active,unknown,healthy");
    for minimum in [50, 100] {
        for mean in [25.0, 50.0, 75.0, 100.0, 150.0, 200.0, 300.0] {
            for ratio in [1.0, 0.8, 0.7, 0.5] {
                let result = rates(mean, ratio, minimum);
                println!(
                    "{minimum},{mean},{ratio},{:.9},{:.9},{:.9}",
                    result.active, result.unknown, result.healthy
                );
            }
        }
    }
    // Regression evidence for the current rule, not a normative acceptance target.
    let reading_null = rates(50.0, 1.0, 50);
    assert!((0.038..0.039).contains(&reading_null.active));
    assert!((0.48..0.49).contains(&reading_null.unknown));
    let html_null = rates(100.0, 1.0, 100);
    assert!((0.006..0.007).contains(&html_null.active));
    assert!((0.48..0.49).contains(&html_null.unknown));
    let boundary_drop = rates(200.0, 0.7, 100);
    assert!((0.50..0.51).contains(&boundary_drop.active));
    let large_drop = rates(200.0, 0.5, 100);
    assert!(large_drop.active > 0.99);
}

#[path = "calibration/exact.rs"]
mod exact;

#[path = "calibration/dependence.rs"]
mod dependence;

#[path = "calibration/calendar.rs"]
mod calendar;

#[path = "calibration/missing.rs"]
mod missing;

#[path = "calibration/selection.rs"]
mod selection;
