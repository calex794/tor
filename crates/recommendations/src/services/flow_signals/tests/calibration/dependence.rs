//! Stationary hourly count stress models, not empirical production traffic.
//! No permanent rate shift is injected; temporary latent-rate shifts are real.
use super::super::{transition, Episode, EventKind};
use super::exact::critical_counts;
use super::{complete, evaluate, Rule, Status};

const PATHS: usize = 512;
const HOURS: usize = 720;
const WINDOW: usize = 24;
const HOUR_MS: i64 = 3_600_000;

#[derive(Clone, Copy, Debug)]
enum Model {
    Poisson,
    IndependentMix,
    PersistentMix,
}

pub(super) struct Rng(pub(super) u32);

impl Rng {
    pub(super) fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (f64::from(self.0) + 0.5) / 4_294_967_296.0
    }
}

fn cdf(mean: f64) -> Vec<f64> {
    let mut mass = (-mean).exp();
    let mut result = vec![mass];
    for k in 1_u32..=128 {
        mass *= mean / f64::from(k);
        result.push(result.last().unwrap() + mass);
    }
    assert!((result.last().unwrap() - 1.0).abs() < 1e-10);
    *result.last_mut().unwrap() = 1.0;
    result
}

fn series(rng: &mut Rng, model: Model, mean: u32) -> Vec<usize> {
    let hourly = f64::from(mean) / 24.0;
    let tables = [cdf(hourly), cdf(hourly * 0.25), cdf(hourly * 1.75)];
    let mut high = rng.uniform() < 0.5;
    let mut prefix = vec![0];
    for _ in 0..HOURS {
        let index = match model {
            Model::Poisson => 0,
            Model::IndependentMix => {
                high = rng.uniform() < 0.5;
                if high {
                    2
                } else {
                    1
                }
            }
            Model::PersistentMix => {
                if rng.uniform() < 0.1 {
                    high = !high;
                }
                if high {
                    2
                } else {
                    1
                }
            }
        };
        let draw = rng.uniform();
        let count = tables[index].iter().position(|&p| p >= draw).unwrap();
        prefix.push(prefix.last().unwrap() + count);
    }
    prefix
}

#[derive(Default, Debug)]
struct Summary {
    looks: usize,
    active: usize,
    unknown: usize,
    candidate_c: usize,
    candidate_d: usize,
    opened: usize,
    paths_with_opening: usize,
    episodes: usize,
}

impl Summary {
    fn values(&self) -> [usize; 8] {
        [
            self.looks,
            self.active,
            self.unknown,
            self.candidate_c,
            self.candidate_d,
            self.opened,
            self.paths_with_opening,
            self.episodes,
        ]
    }
}

fn simulate(
    mean: u32,
    rule: Rule,
    model: Model,
    c: &[Option<usize>],
    d: &[Option<usize>],
) -> [Summary; 2] {
    let minimum = if rule == Rule::ReadingStarts { 50 } else { 100 };
    let mut rng = Rng(0x9e37_79b9);
    let mut summaries = [Summary::default(), Summary::default()];
    for _ in 0..PATHS {
        let prefix = series(&mut rng, model, mean);
        let mut episodes = [Episode::default(); 2];
        let mut emitted = [false; 2];
        for hour in (2 * WINDOW + 1)..=HOURS {
            let current = prefix[hour] - prefix[hour - WINDOW];
            let previous = prefix[hour - WINDOW] - prefix[hour - 2 * WINDOW];
            let total = current + previous;
            assert!(total < c.len() && total < d.len());
            let e = complete(
                Some(i64::try_from(current).unwrap()),
                Some(i64::try_from(previous).unwrap()),
            );
            let result = evaluate(rule, e).unwrap();
            let expected = if previous < minimum {
                Status::Unknown
            } else if current <= 7 * previous / 10 {
                Status::Active
            } else {
                Status::Healthy
            };
            assert_eq!(result.status, expected);
            for (index, summary) in summaries.iter_mut().enumerate() {
                if index == 1 && hour % WINDOW != 0 {
                    continue;
                }
                summary.looks += 1;
                if result.status == Status::Unknown {
                    summary.unknown += 1;
                }
                if result.status == Status::Active {
                    summary.active += 1;
                    summary.candidate_c += usize::from(c[total].is_some_and(|k| current <= k));
                    summary.candidate_d += usize::from(d[total].is_some_and(|k| current <= k));
                }
                let now = i64::try_from(hour).unwrap() * HOUR_MS;
                let next = transition(episodes[index], result, now);
                if next.event == Some(EventKind::Opened) {
                    summary.opened += 1;
                    emitted[index] = true;
                }
                episodes[index] = next.episode;
            }
        }
        for (index, summary) in summaries.iter_mut().enumerate() {
            summary.paths_with_opening += usize::from(emitted[index]);
            summary.episodes += usize::try_from(episodes[index].sequence).unwrap();
        }
    }
    summaries
}

#[test]
fn stationary_processes_and_repeated_looks_match_reference_replay() {
    // Identical fixed seeds for the two cadences in each scenario. Daily looks
    // are a subset of hourly looks on the same simulated 28-day trajectory.
    let c = critical_counts(0.5, 0.01);
    let d = critical_counts(7.0 / 17.0, 0.05);
    let cases = [
        (
            50,
            Rule::ReadingStarts,
            Model::Poisson,
            [344064, 12947, 164710, 2527, 59, 2426, 511, 3917],
            [14336, 501, 6903, 108, 2, 463, 332, 463],
        ),
        (
            50,
            Rule::ReadingStarts,
            Model::IndependentMix,
            [344064, 36748, 170075, 16904, 3044, 4484, 512, 8249],
            [14336, 1546, 7088, 692, 128, 1255, 499, 1255],
        ),
        (
            50,
            Rule::ReadingStarts,
            Model::PersistentMix,
            [344064, 75684, 172940, 63380, 39219, 4608, 512, 5955],
            [14336, 3164, 7216, 2648, 1650, 1935, 512, 1935],
        ),
        (
            200,
            Rule::HtmlChange,
            Model::Poisson,
            [344064, 57, 0, 57, 0, 27, 26, 31],
            [14336, 2, 0, 2, 0, 2, 2, 2],
        ),
        (
            200,
            Rule::HtmlChange,
            Model::IndependentMix,
            [344064, 24840, 249, 24840, 5345, 3773, 512, 6914],
            [14336, 1075, 11, 1075, 230, 1071, 467, 1071],
        ),
        (
            200,
            Rule::HtmlChange,
            Model::PersistentMix,
            [344064, 95735, 48562, 95724, 68310, 5634, 512, 6823],
            [14336, 3988, 2045, 3988, 2851, 3123, 512, 3123],
        ),
    ];
    println!("mean,model,cadence,looks,active,unknown,C,D,opened,paths,episodes");
    for (mean, rule, model, hourly, daily) in cases {
        let result = simulate(mean, rule, model, &c, &d);
        for (index, (summary, expected)) in result.iter().zip([hourly, daily]).enumerate() {
            assert_eq!(summary.values(), expected, "{mean}, {model:?}, {index}");
            assert!(summary.candidate_c <= summary.active);
            assert!(summary.candidate_d <= summary.active);
            assert!(summary.opened <= summary.episodes);
            assert!(summary.paths_with_opening <= PATHS);
            println!("{mean},{model:?},{index},{:?}", summary.values());
        }
    }
}
