//! Conditional exact Poisson rate comparisons, equal exposure durations only.
//! Offline candidates: no production gate or alert policy is changed.
use super::{poisson, MAX_COUNT};

const MAX_TOTAL: usize = 2 * MAX_COUNT;

fn advance(row: &mut Vec<f64>, probability: f64) {
    row.push(0.0);
    for k in (0..row.len()).rev() {
        let added = if k == 0 {
            0.0
        } else {
            row[k - 1] * probability
        };
        row[k] = row[k] * (1.0 - probability) + added;
    }
}

fn lower_tail(total: usize, observed: usize, probability: f64) -> f64 {
    assert!(observed <= total);
    let mut row = vec![1.0];
    for _ in 0..total {
        advance(&mut row, probability);
    }
    row[..=observed].iter().sum::<f64>().clamp(0.0, 1.0)
}

pub(super) fn critical_counts(probability: f64, alpha: f64) -> Vec<Option<usize>> {
    let mut row = vec![1.0];
    let mut result = Vec::with_capacity(MAX_TOTAL + 1);
    for total in 0..=MAX_TOTAL {
        let mut sum = 0.0;
        let mut cutoff = None;
        for (k, mass) in row.iter().enumerate() {
            sum += mass;
            if sum <= alpha {
                cutoff = Some(k);
            }
        }
        assert!((sum - 1.0).abs() < 1e-10);
        result.push(cutoff);
        if total < MAX_TOTAL {
            advance(&mut row, probability);
        }
    }
    result
}

fn upper_ratio(current: usize, previous: usize, alpha: f64) -> Option<f64> {
    if previous == 0 {
        return None;
    }
    let mut low = 0.0;
    let mut high = 1.0;
    for _ in 0..60 {
        let mid = (low + high) / 2.0;
        if lower_tail(current + previous, current, mid) > alpha {
            low = mid;
        } else {
            high = mid;
        }
    }
    Some(high / (1.0 - high))
}

// Unconditional flag probabilities over complete windows. The old minimum
// still applies to every candidate; a lack of a flag is not proof of health.
fn flags(mean: f64, ratio: f64, minimum: usize, cutoffs: &[Vec<Option<usize>>; 3]) -> [f64; 4] {
    let previous = poisson(mean);
    let current = poisson(mean * ratio);
    let mut result = [0.0; 4];
    for (before, prior_mass) in previous.into_iter().enumerate().skip(minimum) {
        for (after, mass) in current.iter().enumerate().take(7 * before / 10 + 1) {
            let weight = prior_mass * mass;
            result[0] += weight;
            for (index, cutoff) in cutoffs.iter().enumerate() {
                if cutoff[before + after].is_some_and(|k| after <= k) {
                    result[index + 1] += weight;
                }
            }
        }
    }
    result
}

#[test]
fn exact_tail_and_upper_bound_reference_cases() {
    assert!((lower_tail(50, 0, 0.5) - 0.5_f64.powi(50)).abs() < 1e-25);
    assert!((lower_tail(85, 35, 0.5) - 0.0641982014632).abs() < 1e-12);
    assert!((lower_tail(170, 70, 0.5) - 0.0129221937907).abs() < 1e-12);
    assert!((upper_ratio(35, 50, 0.05).unwrap() - 1.02732955922).abs() < 1e-8);
    assert!((upper_ratio(140, 200, 0.05).unwrap() - 0.84361384345).abs() < 1e-8);
    assert!((upper_ratio(100, 200, 0.05).unwrap() - 0.61515631192).abs() < 1e-8);
    assert!(upper_ratio(0, 0, 0.05).is_none());
    for (current, previous) in [(0, 50), (35, 50), (70, 100), (100, 200)] {
        let upper = upper_ratio(current, previous, 0.05).unwrap();
        let p = upper / (1.0 + upper);
        assert!((lower_tail(current + previous, current, p) - 0.05).abs() < 1e-10);
    }
}

#[test]
fn compare_candidate_false_alert_and_detection_probabilities() {
    // At equal exposure durations, null ratio r implies p = r/(1+r).
    let cutoffs = [
        critical_counts(0.5, 0.05),
        critical_counts(0.5, 0.01),
        critical_counts(7.0 / 17.0, 0.05),
    ];
    println!("minimum,mean,true_ratio,existing,drop_p05,drop_p01,margin_p05");
    for minimum in [50, 100] {
        for mean in [25.0, 50.0, 75.0, 100.0, 150.0, 200.0, 300.0] {
            for ratio in [1.0, 0.8, 0.7, 0.5] {
                let r = flags(mean, ratio, minimum, &cutoffs);
                assert!(r[0] >= r[1] && r[1] >= r[2]);
                assert!(r[0] >= r[3]);
                if ratio == 1.0 {
                    assert!(r[1] <= 0.05 + 1e-10 && r[2] <= 0.01 + 1e-10);
                }
                if ratio == 0.7 {
                    assert!(r[3] <= 0.05 + 1e-10);
                }
                println!(
                    "{minimum},{mean},{ratio},{:.9},{:.9},{:.9},{:.9}",
                    r[0], r[1], r[2], r[3]
                );
            }
        }
    }
    let null = flags(50.0, 1.0, 50, &cutoffs);
    assert!((0.038..0.039).contains(&null[0]));
    assert!((0.007..0.008).contains(&null[2]));
    let drop = flags(50.0, 0.7, 50, &cutoffs);
    assert!((0.19..0.20).contains(&drop[2]));
    let strong = flags(200.0, 0.5, 100, &cutoffs);
    assert!(strong[2] > 0.99);
    assert!((0.86..0.87).contains(&strong[3]));
}
