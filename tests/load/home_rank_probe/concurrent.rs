//! Immutable generations. Synthetic snapshot parity, not a live authorization protocol.
use crate::bitmap::{BitIndex, CompactIndex};
use crate::model::{Book, Selection, Viewer, catalogue, viewers_with_small_hides};
use crate::ranked::RankedIndex;
use crate::select::{Orders, reference};
use std::mem::size_of;
use std::sync::{Arc, Barrier, RwLock};
use std::thread;
use std::time::Instant;

#[derive(Clone, Copy)]
enum Arm {
    Orders,
    Bitmap,
    Compact,
    Ranked,
}

impl Arm {
    fn name(self) -> &'static str {
        match self {
            Self::Orders => "m5-orders",
            Self::Bitmap => "m7-bitmap",
            Self::Compact => "m9a-compact",
            Self::Ranked => "m9b-rank",
        }
    }
}

enum Index {
    Orders(Orders),
    Bitmap(Box<BitIndex>),
    Compact(Box<CompactIndex>),
    Ranked(Box<RankedIndex>),
}

struct Generation {
    id: usize,
    books: Vec<Book>,
    index: Index,
}

impl Generation {
    fn build(id: usize, source: &[Book], arm: Arm) -> Self {
        let books = source.to_vec();
        let index = match arm {
            Arm::Orders => Index::Orders(Orders::build(&books, 2)),
            Arm::Bitmap => Index::Bitmap(Box::new(BitIndex::build(&books))),
            Arm::Compact => Index::Compact(Box::new(CompactIndex::build(&books))),
            Arm::Ranked => Index::Ranked(Box::new(RankedIndex::build(&books))),
        };
        Self { id, books, index }
    }

    fn select(&self, viewer: &Viewer) -> Selection {
        match &self.index {
            Index::Orders(index) => index.select(&self.books, viewer),
            Index::Bitmap(index) => index.select(&self.books, viewer),
            Index::Compact(index) => index.select(&self.books, viewer),
            Index::Ranked(index) => index.select(&self.books, viewer),
        }
    }

    fn bytes(&self) -> usize {
        self.books.capacity() * size_of::<Book>()
            + match &self.index {
                Index::Orders(index) => index.bytes(),
                Index::Bitmap(index) => index.bytes(),
                Index::Compact(index) => index.bytes(),
                Index::Ranked(index) => index.bytes(),
            }
    }
}

struct Fixture {
    before: Vec<Book>,
    after: Vec<Book>,
    viewers: Vec<Viewer>,
    expected: [Vec<Selection>; 2],
}

impl Fixture {
    fn new(n: usize) -> Self {
        let before = catalogue(n, false);
        let viewers = viewers_with_small_hides(&before);
        let old: Vec<_> = viewers.iter().map(|v| reference(&before, v)).collect();
        let mut after = before.clone();
        for k in 0..1000.min(n) {
            let i = k * 7919 % n;
            match k % 5 {
                0 => after[i].public = false,
                1 => after[i].public = true,
                2 => after[i].campaign = n as u64 + i as u64 + 1,
                3 => after[i].tier = (after[i].tier + 1) % 4,
                _ => after[i].created += 4096,
            }
        }
        // Guarantee that an actual candidate changes, not merely a cold row.
        if let Some(&i) = old[0].organic.first() {
            after[i].public = false;
        }
        if let Some(&i) = old[0].editorial.first() {
            after[i].campaign = 0;
        }
        let new: Vec<_> = viewers.iter().map(|v| reference(&after, v)).collect();
        assert_ne!(old, new);
        Self { before, after, viewers, expected: [old, new] }
    }
}

struct Sample {
    phase: &'static str,
    profile: usize,
    generation: usize,
    ns: u128,
}

fn pin(current: &RwLock<Arc<Generation>>) -> Arc<Generation> {
    Arc::clone(&*current.read().unwrap())
}

fn read_phase(
    current: &RwLock<Arc<Generation>>,
    fixture: &Fixture,
    worker: usize,
    phase: &'static str,
) -> (Vec<Sample>, usize) {
    let requests = fixture.viewers.len() * 8;
    let mut samples = Vec::with_capacity(requests);
    let mut errors = 0;
    for step in 0..requests {
        let profile = (step + worker * 3) % fixture.viewers.len();
        let start = Instant::now();
        let generation = pin(current);
        let selected = generation.select(&fixture.viewers[profile]);
        let ns = start.elapsed().as_nanos();
        if selected != fixture.expected[generation.id][profile]
            || (phase == "after" && generation.id != 1)
        {
            errors += 1;
        }
        samples.push(Sample { phase, profile, generation: generation.id, ns });
    }
    (samples, errors)
}

fn trial(fixture: &Fixture, arm: Arm, clients: usize, round: usize) {
    let n = fixture.before.len();
    let name = arm.name();
    let old = Arc::new(Generation::build(0, &fixture.before, arm));
    let old_bytes = old.bytes();
    let weak_old = Arc::downgrade(&old);
    let current = RwLock::new(old);
    let started = Barrier::new(clients + 1);
    let published = Barrier::new(clients + 1);

    thread::scope(|scope| {
        let mut jobs = Vec::with_capacity(clients);
        for worker in 0..clients {
            let (current, started, published) = (&current, &started, &published);
            jobs.push(scope.spawn(move || {
                // Pin the original generation through publication, even if
                // the worker finishes its first batch before the rebuild.
                let pinned = pin(current);
                started.wait();
                let (mut samples, mut errors) = read_phase(current, fixture, worker, "refresh");
                published.wait();
                if pinned.id != 0 || pinned.select(&fixture.viewers[0]) != fixture.expected[0][0] {
                    errors += 1;
                }
                drop(pinned);
                let (fresh, fresh_errors) = read_phase(current, fixture, worker, "after");
                samples.extend(fresh);
                (samples, errors + fresh_errors)
            }));
        }
        started.wait();
        let start = Instant::now();
        let next = Arc::new(Generation::build(1, &fixture.after, arm));
        let refresh_ns = start.elapsed().as_nanos();
        let retained_bytes = old_bytes + next.bytes();
        let start = Instant::now();
        let previous = {
            let mut slot = current.write().unwrap();
            std::mem::replace(&mut *slot, next)
        };
        let publish_ns = start.elapsed().as_nanos();
        drop(previous);
        // Every reader still owns its old pin until this barrier releases.
        assert!(weak_old.upgrade().is_some());
        published.wait();
        for (worker, job) in jobs.into_iter().enumerate() {
            let (samples, errors) = job.join().unwrap();
            assert_eq!(errors, 0, "generation parity: {n} {name} {clients} {round}");
            for s in samples {
                println!("read,{n},{name},{clients},{round},{worker},{},{},{},{},-,", s.phase, fixture.viewers[s.profile].label, s.generation, s.ns);
            }
        }
        assert!(weak_old.upgrade().is_none(), "old generation leaked");
        println!("refresh,{n},{name},{clients},{round},-,-,-,1,{refresh_ns},{retained_bytes},true");
        println!("publish,{n},{name},{clients},{round},-,-,-,1,{publish_ns},-,true");
    });
}

pub fn run() {
    println!("kind,n,variant,clients,round,worker,phase,profile,generation,ns,bytes,reclaimed");
    for n in [100_000, 1_000_000] {
        let fixture = Fixture::new(n);
        for clients in [1, 4, 12] {
            for round in 0..2 {
                let arms = if round == 0 {
                    [Arm::Orders, Arm::Bitmap, Arm::Compact, Arm::Ranked]
                } else {
                    [Arm::Ranked, Arm::Compact, Arm::Bitmap, Arm::Orders]
                };
                for arm in arms {
                    trial(&fixture, arm, clients, round);
                }
            }
        }
    }
}
