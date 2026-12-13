//! Persistent diagnostic Rust index, with exact epoch and clock fences.
use crate::model::{Book, Viewer};
use crate::pg_bridge::{book_row, fields};
use crate::ranked::RankedIndex;
use std::io::{self, BufRead, Write};
use std::mem::size_of;
use std::time::Instant;

struct Generation {
    token: [u64; 3],
    books: Vec<Book>,
    index: RankedIndex,
}

impl Generation {
    fn permits(&self, revision: u64, stamp: u64) -> bool {
        self.token[0] == revision && self.token[1] <= stamp && stamp < self.token[2]
    }

    fn bytes(&self) -> usize {
        self.books.capacity() * size_of::<Book>() + self.index.bytes()
    }

    fn query(&self, args: &[u64], hidden: &[u64], out: &mut impl Write) {
        let [revision, stamp, valid, level, bucket] = args[..] else {
            panic!("bad query")
        };
        assert!(valid <= 1 && level <= 2);
        if !self.permits(revision, stamp) {
            writeln!(out, "MISS").unwrap();
            return;
        }
        assert!(hidden.windows(2).all(|p| p[0] < p[1]));
        let hidden = hidden.iter().filter_map(|id| {
            self.books.binary_search_by_key(id, |b| b.id).ok()
        }).collect();
        let viewer = Viewer {
            label: "resident", level: level as u8, valid: valid == 1,
            all_hidden: false, hidden, bucket,
        };
        let start = Instant::now();
        let chosen = self.index.select(&self.books, &viewer);
        let ns = start.elapsed().as_nanos();
        writeln!(out, "OK {revision} {ns} {}", chosen.editorial.len() + chosen.organic.len()).unwrap();
        for i in chosen.editorial {
            writeln!(out, "E {} {}", self.books[i].id, self.books[i].campaign).unwrap();
        }
        for i in chosen.organic {
            writeln!(out, "O {} 0", self.books[i].id).unwrap();
        }
    }
}

pub fn run() {
    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut current: Option<Generation> = None;
    while let Some(line) = lines.next() {
        let line = line.expect("command");
        let (command, args) = line.split_once(' ').unwrap_or((&line, ""));
        match command {
            "LOAD" => {
                let args = fields(args);
                let [rev, lower, upper, count] = args[..] else {
                    panic!("bad load")
                };
                assert!(rev > 0 && lower < upper && count <= 1_001_000);
                let books: Vec<_> = (0..count)
                    .map(|_| book_row(&lines.next().expect("missing book").expect("book row")))
                    .collect();
                assert!(books.windows(2).all(|p| p[0].id < p[1].id));
                let start = Instant::now();
                let index = RankedIndex::build(&books);
                let next = Generation { token: [rev, lower, upper], books, index };
                let bytes = next.bytes();
                let peak_payload = bytes + current.as_ref().map_or(0, Generation::bytes);
                let ns = start.elapsed().as_nanos();
                current = Some(next);
                writeln!(out, "LOADED {rev} {ns} {bytes} {peak_payload}").unwrap();
            }
            "QUERY" => {
                let args = fields(args);
                let hidden = fields(&lines.next().expect("missing Hide row").expect("Hide row"));
                if let Some(generation) = &current {
                    generation.query(&args, &hidden, &mut out);
                } else {
                    writeln!(out, "MISS").unwrap();
                }
            }
            "QUIT" => break,
            _ => panic!("unknown command"),
        }
        out.flush().unwrap();
    }
}
