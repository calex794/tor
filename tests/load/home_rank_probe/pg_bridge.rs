//! Offline replay of a disposable PostgreSQL snapshot; no live access grants.
use crate::model::{Book, Viewer};
use crate::ranked::RankedIndex;
use std::io::{self, Read};
use std::time::Instant;

fn fields(line: &str) -> Vec<u64> {
    line.split_ascii_whitespace()
        .map(|field| field.parse().expect("invalid snapshot field"))
        .collect()
}

pub fn run() {
    let mut input = String::new();
    io::stdin()
        .take(128 * 1024 * 1024)
        .read_to_string(&mut input)
        .expect("snapshot read");
    let mut lines = input.lines();
    let header = fields(lines.next().expect("missing viewer"));
    let [valid, level, bucket, count] = header[..] else {
        panic!("invalid header")
    };
    assert!(valid <= 1 && level <= 2 && count <= 1_001_000);
    let hidden: Vec<usize> = fields(lines.next().expect("missing exclusions"))
        .into_iter()
        .map(|i| usize::try_from(i).expect("ordinal"))
        .collect();
    assert!(hidden.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(hidden.iter().all(|&i| i < count as usize));
    let viewer = Viewer {
        label: "postgres-replay",
        level: level as u8,
        valid: valid == 1,
        all_hidden: false,
        hidden,
        bucket,
    };
    let books: Vec<_> = lines
        .map(|line| {
            let f = fields(line);
            let [id, created, campaign, tier, public] = f[..] else {
                panic!("invalid book row")
            };
            assert!(id > 0 && tier <= 3 && public <= 1);
            Book {
                id,
                created,
                campaign,
                tier: tier as u8,
                // Canonical SQL view already applies audience and lifecycle.
                audience: 0,
                public: public == 1,
                pending_deletion: false,
            }
        })
        .collect();
    assert_eq!(books.len(), count as usize);
    assert!(books.windows(2).all(|pair| pair[0].id < pair[1].id));
    let start = Instant::now();
    let index = RankedIndex::build(&books);
    let build_ns = start.elapsed().as_nanos();
    let start = Instant::now();
    let chosen = index.select(&books, &viewer);
    let select_ns = start.elapsed().as_nanos();
    println!("T\t{build_ns}\t{select_ns}\t{}", index.bytes());
    for (i, book) in books.iter().enumerate() {
        if book.eligible(viewer.level) && viewer.allows(i) {
            println!("V\t{}", book.id);
        }
    }
    for i in chosen.editorial {
        println!("E\t{}\t{}", books[i].id, books[i].campaign);
    }
    for i in chosen.organic {
        println!("O\t{}\t0", books[i].id);
    }
}
