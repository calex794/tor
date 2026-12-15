//! Offline policy sweep. Targets are exploratory and do not authorize deployment.
#[path = "selection/replay.rs"]
mod replay;

use replay::{run, Score, DAYS, PATHS};

#[derive(Clone, Copy, Debug)]
enum Baseline {
    Adjacent,
    Lag7,
    Pool4(usize),
}

impl Baseline {
    fn counts(self, prefix: &[usize], end: usize) -> (usize, usize, usize, usize) {
        let block = |end: usize, width: usize| prefix[end] - prefix[end - width];
        match self {
            Self::Adjacent => (block(end, 1), block(end - 1, 1), 1, 1),
            Self::Lag7 => (block(end, 1), block(end - 7, 1), 1, 1),
            Self::Pool4(width) => {
                let prior = [7, 14, 21, 28]
                    .into_iter()
                    .map(|lag| block(end - lag, width))
                    .sum();
                (block(end, width), prior, 4, width)
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Policy {
    baseline: Baseline,
    threshold: usize,
    minimum: usize,
    persistence: usize,
}

impl Policy {
    // All scenario observations are complete. None is small-baseline abstention.
    fn flag(self, prefix: &[usize], end: usize) -> Option<bool> {
        let (current, prior, scale, width) = self.baseline.counts(prefix, end);
        (prior >= self.minimum * width * scale)
            .then_some(100 * current * scale <= (100 - self.threshold) * prior)
    }
}

fn grid(baselines: [Baseline; 3], minima: &[usize]) -> Vec<Policy> {
    let mut result = Vec::new();
    for baseline in baselines {
        for threshold in [20, 30, 40] {
            for &minimum in minima {
                for persistence in [1, 2, 3] {
                    result.push(Policy {
                        baseline,
                        threshold,
                        minimum,
                        persistence,
                    });
                }
            }
        }
    }
    result
}

// Check each profile separately, not a pooled average. The 50% effect is
// reported as a stress control, not used to select policies.
fn passes(scores: &[[Vec<Score>; 3]; 4], index: usize) -> bool {
    scores.iter().all(|profile| {
        let stable = profile[0][index];
        let drop = profile[1][index];
        stable.paths * 100 <= PATHS * 5
            && drop.early * 100 >= PATHS * 80
            && stable.unknown.max(drop.unknown) * 100 <= PATHS * DAYS * 10
    })
}

fn check_grid(
    policies: &[Policy],
    warmup: usize,
    seed: u32,
    holdout_seed: u32,
) -> [[Vec<Score>; 3]; 4] {
    let tuning = run(policies, warmup, seed);
    let qualified = (0..policies.len())
        .filter(|&index| passes(&tuning, index))
        .count();
    println!("grid={}, qualified={qualified}", policies.len());
    assert_eq!(qualified, 0, "exploratory reference changed");
    // No training candidate qualified. Holdout is an independent replication,
    // not a second opportunity to select a winner.
    let held = run(policies, warmup, holdout_seed);
    for (index, policy) in policies.iter().enumerate() {
        for (profile, rows) in held.iter().enumerate() {
            println!(
                "{index},{policy:?},{profile},{:?},{:?},{:?}",
                rows[0][index], rows[1][index], rows[2][index]
            );
        }
    }
    held
}

#[test]
fn daily_policy_grid_has_no_universal_qualified_candidate() {
    let policies = grid(
        [Baseline::Adjacent, Baseline::Lag7, Baseline::Pool4(1)],
        &[50, 100],
    );
    assert_eq!(policies.len(), 54);
    let held = check_grid(&policies, 28, 0x243f_6a88, 0x1319_8a2e);
    // Reference rows from independent deterministic replay:
    // [paths flagged, paths flagged within 7 days, unknown checks].
    assert_eq!(held[0][0][9].values(), [448, 448, 100]);
    assert_eq!(held[1][1][9].values(), [146, 146, 12391]);
    assert_eq!(held[0][0][43].values(), [0, 0, 0]);
    assert_eq!(held[2][0][43].values(), [127, 39, 0]);
    assert_eq!(held[3][0][43].values(), [433, 254, 0]);
    assert_eq!(held[3][1][43].values(), [444, 365, 25]);
}

#[test]
fn smoothed_grid_still_has_no_universal_qualified_candidate() {
    let policies = grid(
        [Baseline::Pool4(1), Baseline::Pool4(3), Baseline::Pool4(7)],
        &[20, 50, 100],
    );
    assert_eq!(policies.len(), 81);
    let held = check_grid(&policies, 35, 0xa409_3822, 0x299f_31d0);
    assert_eq!(held[0][0][63].values(), [0, 0, 0]);
    assert_eq!(held[1][1][63].values(), [448, 448, 0]);
    assert_eq!(held[2][0][63].values(), [11, 2, 0]);
    assert_eq!(held[2][1][63].values(), [438, 386, 0]);
    assert_eq!(held[3][0][63].values(), [355, 156, 0]);
    assert_eq!(held[3][1][63].values(), [439, 345, 0]);
    assert_eq!(held[3][0][74].values(), [138, 42, 0]);
    assert_eq!(held[0][1][74].values(), [85, 1, 0]);
}
