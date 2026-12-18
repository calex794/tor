//! Fixed-seed, paired-policy replay; independent of production runtime.
use super::super::dependence::Rng;
use super::super::poisson;
use super::Policy;

pub(super) const PATHS: usize = 448;
pub(super) const DAYS: usize = 28;

#[derive(Clone, Copy)]
struct Profile {
    weekday: f64,
    weekend: f64,
    mix: f64,
    switch: f64,
}

const PROFILES: [Profile; 4] = [
    Profile {
        weekday: 240.0,
        weekend: 120.0,
        mix: 0.0,
        switch: 0.25,
    },
    Profile {
        weekday: 100.0,
        weekend: 50.0,
        mix: 0.0,
        switch: 0.25,
    },
    Profile {
        weekday: 240.0,
        weekend: 120.0,
        mix: 0.2,
        switch: 0.25,
    },
    Profile {
        weekday: 240.0,
        weekend: 120.0,
        mix: 0.4,
        switch: 0.2,
    },
];

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Score {
    pub(super) paths: usize,
    pub(super) early: usize,
    pub(super) unknown: usize,
}

impl Score {
    pub(super) fn values(self) -> [usize; 3] {
        [self.paths, self.early, self.unknown]
    }
}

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

fn tables(profile: Profile, drop: f64) -> [Vec<f64>; 8] {
    std::array::from_fn(|index| {
        let daily = if index % 2 == 0 {
            profile.weekday
        } else {
            profile.weekend
        };
        let multiplier = if index & 2 == 0 {
            1.0 - profile.mix
        } else {
            1.0 + profile.mix
        };
        let effect = if index & 4 == 0 { 1.0 } else { 1.0 - drop };
        cumulative(daily * multiplier * effect)
    })
}

fn trajectory(
    rng: &mut Rng,
    profile: Profile,
    tables: &[Vec<f64>; 8],
    start: usize,
    length: usize,
) -> Vec<usize> {
    let mut prefix = vec![0];
    let mut high = rng.uniform() < 0.5;
    for day in 0..length {
        if rng.uniform() < profile.switch {
            high = !high;
        }
        let index =
            usize::from(day % 7 >= 5) + 2 * usize::from(high) + 4 * usize::from(day >= start);
        let draw = rng.uniform();
        let count = tables[index].partition_point(|&p| p < draw);
        assert!(count < tables[index].len());
        prefix.push(prefix.last().unwrap() + count);
    }
    prefix
}

fn scenario(
    policies: &[Policy],
    profile: Profile,
    drop: f64,
    warmup: usize,
    seed: u32,
) -> Vec<Score> {
    let mut scores = vec![Score::default(); policies.len()];
    let tables = tables(profile, drop);
    let mut rng = Rng(seed);
    for path in 0..PATHS {
        let start = warmup + path % 7;
        let prefix = trajectory(&mut rng, profile, &tables, start, warmup + 6 + DAYS);
        let mut streak = vec![0; policies.len()];
        let mut first = vec![0; policies.len()];
        for day in start..start + DAYS {
            for (index, policy) in policies.iter().enumerate() {
                match policy.flag(&prefix, day + 1) {
                    None => {
                        scores[index].unknown += 1;
                        streak[index] = 0;
                    }
                    Some(false) => streak[index] = 0,
                    Some(true) => {
                        streak[index] += 1;
                        if streak[index] >= policy.persistence && first[index] == 0 {
                            first[index] = day - start + 1;
                        }
                    }
                }
            }
        }
        for (index, &day) in first.iter().enumerate() {
            scores[index].paths += usize::from(day > 0);
            scores[index].early += usize::from((1..=7).contains(&day));
        }
    }
    scores
}

pub(super) fn run(policies: &[Policy], warmup: usize, seed: u32) -> [[Vec<Score>; 3]; 4] {
    std::array::from_fn(|profile| {
        std::array::from_fn(|effect| {
            let derived = seed
                .wrapping_add(
                    u32::try_from(profile + 1)
                        .unwrap()
                        .wrapping_mul(0x9e37_79b9),
                )
                .wrapping_add(u32::try_from(effect + 1).unwrap().wrapping_mul(0x85eb_ca6b));
            scenario(
                policies,
                PROFILES[profile],
                [0.0, 0.4, 0.5][effect],
                warmup,
                derived,
            )
        })
    })
}
