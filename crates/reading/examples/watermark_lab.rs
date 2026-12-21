//! Offline WM-04 benchmark; never called by the reader or ordinary CI.
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;
use tor_reading::domain::watermark::{Fingerprint, Layout, Limits, MarkedText, Scheme, Scope};

const KEY: [u8; 32] = [42; 32];
const SIZES: [usize; 6] = [1000, 5000, 10_000, 25_000, 50_000, 100_000];

fn scheme(value: &str) -> Scheme {
    match value {
        "single" => Scheme::SingleV1,
        "paired" => Scheme::PairedV1,
        _ => panic!("expected single or paired"),
    }
}

fn fingerprint(account_id: u64, scheme: Scheme) -> Fingerprint {
    Fingerprint::derive(
        &KEY,
        Scope {
            key_version: 1,
            account_id,
            chapter_id: 1,
            version_id: 1,
        },
        scheme,
    )
    .unwrap()
}

fn source(size: usize) -> String {
    let phrase = "В долине был город и дорога домой. Alpha beta gamma delta café. ";
    phrase.chars().cycle().take(size).collect()
}

fn marked(source: &str, account: u64, scheme: Scheme) -> MarkedText {
    let layout = Layout::new(source, scheme, Limits::LAB).unwrap();
    layout.encode(&fingerprint(account, scheme)).unwrap()
}

fn summary(values: &mut [u128]) -> [u128; 3] {
    values.sort_unstable();
    [50, 95, 99].map(|p| values[(values.len() * p).div_ceil(100) - 1])
}

fn measure(source: &str, account: u64, scheme: Scheme, reverse: bool) -> (u128, u128) {
    let control = || {
        let start = Instant::now();
        let text = black_box(source).to_owned();
        black_box(&text);
        start.elapsed().as_nanos()
    };
    let watermark = || {
        let start = Instant::now();
        let text = marked(black_box(source), black_box(account), scheme);
        black_box(&text);
        start.elapsed().as_nanos()
    };
    if reverse {
        let wm = watermark();
        (control(), wm)
    } else {
        (control(), watermark())
    }
}

fn run(samples: usize, scheme: Scheme, dir: &Path) {
    assert!((1..=100_000).contains(&samples));
    std::fs::create_dir_all(dir).unwrap();
    println!("chars,samples,control_p50_ns,control_p95_ns,control_p99_ns,marked_p50_ns,marked_p95_ns,marked_p99_ns");
    for size in SIZES {
        let source = source(size);
        for index in 1..=32 {
            black_box(measure(&source, index, scheme, index % 2 == 0));
        }
        let mut control = Vec::with_capacity(samples);
        let mut watermark = Vec::with_capacity(samples);
        for index in 1..=samples {
            let (a, b) = measure(&source, index as u64, scheme, index % 2 == 0);
            control.push(a);
            watermark.push(b);
        }
        let [a, b, c] = summary(&mut control);
        let [d, e, f] = summary(&mut watermark);
        println!("{size},{samples},{a},{b},{c},{d},{e},{f}");
        // Export independent compression fixtures outside measured intervals.
        std::fs::write(dir.join(format!("{size}-source.txt")), &source).unwrap();
        for account in 1..=32 {
            let text = marked(&source, account, scheme);
            std::fs::write(
                dir.join(format!("{size}-marked-{account}.txt")),
                text.as_str(),
            )
            .unwrap();
        }
    }
}

fn verify(scheme: Scheme, original: &str, observed: &str, account: u64) {
    let source = std::fs::read_to_string(original).unwrap();
    let observed = std::fs::read_to_string(observed).unwrap();
    let layout = Layout::new(&source, scheme, Limits::LAB).unwrap();
    match layout.observe(&observed) {
        Ok(evidence) => {
            println!("capacity={}", layout.capacity().independent_bits);
            println!("positive={}", evidence.positive_observations());
            println!(
                "comparison={:?}",
                evidence.compare_pair(&fingerprint(account, scheme))
            );
        }
        Err(error) => println!("invalid_alignment={error:?}"),
    }
}

fn encode_fixture(scheme: Scheme, original: &str, output: &str, account: u64) {
    let source = std::fs::read_to_string(original).unwrap();
    let text = marked(&source, account, scheme);
    assert_eq!(text.restore(), source);
    std::fs::write(output, text.as_str()).unwrap();
}

fn allocation_profile(scheme: Scheme, arm: &str, samples: usize, size: usize) {
    assert!((1..=100_000).contains(&samples));
    assert!(SIZES.contains(&size));
    let source = source(size);
    for account in 1..=samples as u64 {
        match arm {
            "control" => {
                let text = black_box(source.as_str()).to_owned();
                black_box(&text);
            }
            "marked" => {
                let text = marked(black_box(&source), black_box(account), scheme);
                black_box(&text);
            }
            _ => panic!("expected control or marked"),
        }
    }
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, variant, samples, dir] if cmd == "bench" => {
            run(samples.parse().unwrap(), scheme(variant), Path::new(dir));
        }
        [cmd, variant, source, observed, account] if cmd == "verify" => {
            verify(scheme(variant), source, observed, account.parse().unwrap());
        }
        [cmd, variant, source, output, account] if cmd == "encode" => {
            encode_fixture(scheme(variant), source, output, account.parse().unwrap());
        }
        [cmd, variant, arm, samples, size] if cmd == "alloc" => {
            allocation_profile(
                scheme(variant),
                arm,
                samples.parse().unwrap(),
                size.parse().unwrap(),
            );
        }
        _ => panic!("bench/verify/encode/alloc: see content-protection-core-experiment-v1.md"),
    }
}
