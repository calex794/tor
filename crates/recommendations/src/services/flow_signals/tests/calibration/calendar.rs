//! Offline calendar candidates; no production alert or baseline changes.
use super::dependence::Rng;
use super::{complete, evaluate, poisson, Rule, Status};

const PATHS: usize = 512;
const DAYS: usize = 56;
const WARMUP: usize = 28;
const MINIMUM: usize = 100;
const LAGS: [usize; 4] = [7, 14, 21, 28];

fn cumulative(mean: f64) -> Vec<f64> {
    let mut values: Vec<f64> = poisson(mean)
        .into_iter()
        .scan(0.0, |sum, mass| {
            *sum += mass;
            Some(*sum)
        })
        .collect();
    *values.last_mut().unwrap() = 1.0;
    values
}

fn counts(rng: &mut Rng, tables: &[Vec<f64>; 4], drop: bool) -> Vec<usize> {
    (0..DAYS)
        .map(|day| {
            let index = usize::from(day % 7 >= 5) + 2 * usize::from(drop && day >= WARMUP);
            let draw = rng.uniform();
            tables[index].iter().position(|&p| p >= draw).unwrap()
        })
        .collect()
}

fn reference(current: usize, prior: usize, scale: usize) -> Status {
    if prior < MINIMUM * scale {
        Status::Unknown
    } else if 10 * current * scale <= 7 * prior {
        Status::Active
    } else {
        Status::Healthy
    }
}

fn evaluated(current: usize, prior: usize) -> Status {
    let e = complete(
        Some(i64::try_from(current).unwrap()),
        Some(i64::try_from(prior).unwrap()),
    );
    let status = evaluate(Rule::HtmlChange, e).unwrap().status;
    assert_eq!(status, reference(current, prior, 1));
    status
}

#[derive(Clone, Copy, Default, Debug)]
struct Score {
    looks: usize,
    active: usize,
    unknown: usize,
    paths: usize,
    first_day: usize,
}

impl Score {
    fn values(self) -> [usize; 5] {
        [
            self.looks,
            self.active,
            self.unknown,
            self.paths,
            self.first_day,
        ]
    }
}

fn simulate(drop: bool) -> [[Score; 3]; 2] {
    let tables = [
        cumulative(240.0),
        cumulative(120.0),
        cumulative(144.0),
        cumulative(72.0),
    ];
    let mut rng = Rng(0x6a09_e667);
    let mut scores = [[Score::default(); 3]; 2];
    for _ in 0..PATHS {
        let daily = counts(&mut rng, &tables, drop);
        let mut seen = [[false; 3]; 2];
        for day in WARMUP..DAYS {
            let current = daily[day];
            let pooled = LAGS.iter().map(|lag| daily[day - lag]).sum();
            let statuses = [
                evaluated(current, daily[day - 1]),
                evaluated(current, daily[day - 7]),
                reference(current, pooled, LAGS.len()),
            ];
            for (horizon, policies) in scores.iter_mut().enumerate() {
                if horizon == 1 && day >= WARMUP + 7 {
                    continue;
                }
                for (index, score) in policies.iter_mut().enumerate() {
                    let active = statuses[index] == Status::Active;
                    score.looks += 1;
                    score.active += usize::from(active);
                    score.unknown += usize::from(statuses[index] == Status::Unknown);
                    score.first_day += usize::from(day == WARMUP && active);
                    seen[horizon][index] |= active;
                }
            }
        }
        for (horizon, policies) in scores.iter_mut().enumerate() {
            for (index, score) in policies.iter_mut().enumerate() {
                score.paths += usize::from(seen[horizon][index]);
            }
        }
    }
    scores
}

#[test]
fn compare_weekday_baselines_and_sustained_drop_detection() {
    // All complete days. Monday starts the calendar. No long-term drop in the
    // stable case; a 40% intensity reduction starts on the fifth Monday otherwise.
    let stable = simulate(false).map(|row| row.map(Score::values));
    let dropped = simulate(true).map(|row| row.map(Score::values));
    assert_eq!(
        stable,
        [
            [
                [14336, 2053, 92, 512, 0],
                [14336, 9, 99, 9, 0],
                [14336, 1, 1, 1, 0],
            ],
            [
                [3584, 514, 24, 512, 0],
                [3584, 1, 31, 1, 0],
                [3584, 1, 0, 1, 0],
            ],
        ]
    );
    assert_eq!(
        dropped,
        [
            [
                [14336, 2047, 3595, 512, 0],
                [14336, 3263, 3100, 512, 473],
                [14336, 6585, 1897, 512, 492],
            ],
            [
                [3584, 513, 525, 509, 0],
                [3584, 3248, 31, 512, 473],
                [3584, 3379, 0, 512, 492],
            ],
        ]
    );
    println!("stable: {stable:?}; dropped: {dropped:?}");
}

#[test]
fn fixed_utc_day_cancels_daily_pattern_and_week_cancels_weekly_pattern() {
    let daily: Vec<i64> = (0..48)
        .map(|hour| if hour % 24 < 12 { 5 } else { 15 })
        .collect();
    for window in daily.windows(24) {
        assert_eq!(window.iter().sum::<i64>(), 240);
    }

    let weekly: Vec<i64> = (0..336)
        .map(|hour| match (hour / 24 % 7 < 5, hour % 24 < 12) {
            (true, true) => 5,
            (true, false) => 15,
            (false, true) => 2,
            (false, false) => 8,
        })
        .collect();
    for window in weekly.windows(168) {
        assert_eq!(window.iter().sum::<i64>(), 1440);
    }
    assert_eq!(weekly[4 * 24..5 * 24].iter().sum::<i64>(), 240);
    assert_eq!(weekly[5 * 24..6 * 24].iter().sum::<i64>(), 120);
    assert_eq!(evaluated(120, 240), Status::Active);
    assert_eq!(evaluated(120, 120), Status::Healthy);
}
