//! Compare exact selected IDs and winning campaigns to existing RankedIndex.
use super::*;
use super::super::{model::Viewer, ranked::RankedIndex};
use std::time::Instant;

pub(super) fn book(id: u64) -> Book {
    Book {
        id,
        created: (id.wrapping_mul(7919))%100003,
        campaign: if id%17==0 { id+10_000_000 } else { 0 },
        tier: (id%3) as u8,
        audience: if id%11==0 { 1 } else { 0 },
        public: id%13!=0,
        pending_deletion: id%29==0,
    }
}

pub(super) fn baseline(books: &[Book], ranked: &RankedIndex, level: usize, bucket: u64,
            hidden: &[u64], valid: bool, all_hidden: bool) -> (Vec<u64>,Vec<u64>) {
    let viewer=Viewer {
        level: level as u8, valid, all_hidden, bucket,
        hidden: hidden.iter().filter_map(|id| books.binary_search_by_key(id,|b| b.id).ok()).collect(),
    };
    let s=ranked.select(books,&viewer);
    (s.editorial.iter().map(|&i| books[i].id).collect(),
     s.organic.iter().map(|&i| books[i].id).collect())
}

fn compare(books: &[Book], ranked: &RankedIndex, block: &BlockIndex,
           exhaustive: bool) -> usize {
    let mut hides = vec![vec![],vec![1,17,34,51,1000000000],
        books.iter().filter(|b| b.campaign!=0).take(64).map(|b| b.id).collect(),
        books.iter().filter(|b| b.campaign!=0).take(65).map(|b| b.id).collect(),
        books.iter().rev().take(4096).map(|b| b.id).collect()];
    for h in &mut hides { h.sort_unstable(); h.dedup(); }
    let buckets: &[u64]=if exhaustive { &[0,1,7,1000,u64::MAX] } else { &[0,7,u64::MAX] };
    let mut cases=0;
    for level in 0..3 {
        for &bucket in buckets {
            for hidden in &hides {
                let actual=block.select(level,bucket,hidden,true,false);
                let expected=baseline(books,ranked,level,bucket,hidden,true,false);
                assert_eq!(actual,expected,"level={level} bucket={bucket} hidden={}",hidden.len());
                for id in actual.0.iter().chain(&actual.1) {
                    let old=books[books.binary_search_by_key(id,|b| b.id).unwrap()];
                    let current=block.source.get(entry_key(*id)).unwrap().0;
                    assert_eq!((current.id,current.created,current.campaign,current.tier,current.audience,
                                current.public,current.pending_deletion),
                               (old.id,old.created,old.campaign,old.tier,old.audience,old.public,old.pending_deletion));
                }
                cases+=1;
            }
        }
    }
    for (valid,all_hidden) in [(false,false),(true,true)] {
        assert_eq!(block.select(2,7,&[],valid,all_hidden),
                   baseline(books,ranked,2,7,&[],valid,all_hidden));
        cases+=1;
    }
    cases
}

pub(super) fn apply(books: &mut Vec<Book>, changes: &[(u64,Option<Book>)]) {
    for &(id,new) in changes {
        match (books.binary_search_by_key(&id,|b| b.id),new) {
            (Ok(i),Some(b)) => books[i]=b,
            (Ok(i),None) => { books.remove(i); }
            (Err(i),Some(b)) => books.insert(i,b),
            (Err(_),None) => {}
        }
    }
}

fn source_equal(books: &[Book], block: &BlockIndex) {
    assert_eq!(books.len(),block.source.len);
    for (i,b) in books.iter().enumerate() {
        let a=block.source.at(i).0;
        assert_eq!((a.id,a.created,a.campaign,a.tier,a.audience,a.public,a.pending_deletion),
                   (b.id,b.created,b.campaign,b.tier,b.audience,b.public,b.pending_deletion));
    }
}

pub(super) fn changes(books: &[Book], n: usize, step: usize) -> Vec<(u64,Option<Book>)> {
    let mut result=Vec::new();
    for i in 0..n {
        let pos=(i*books.len()/n+step*17)%books.len();
        let mut b=books[pos];
        match i%7 {
            0 => b.created=b.created.saturating_add(100001+step as u64),
            1 => b.public=!b.public,
            2 => b.tier=(b.tier+1)%3,
            3 => b.campaign=if b.campaign==0 { b.id+10_000_000 } else { 0 },
            4 => b.audience=(b.audience+1)%3,
            5 => b.pending_deletion=!b.pending_deletion,
            _ => { result.push((b.id,None)); continue; }
        }
        result.push((b.id,Some(b)));
    }
    result.sort_unstable_by_key(|r| r.0);
    assert_eq!(result.len(),n);
    assert!(result.windows(2).all(|p| p[0].0<p[1].0));
    result
}

fn guard() -> usize {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(),Ok("true"));
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(),Ok("pull_request"));
    assert_eq!(std::env::var("GITHUB_REPOSITORY").as_deref(),Ok("calex794/tor"));
    assert_eq!(std::env::var("GITHUB_HEAD_REF").as_deref(),Ok("i/tor-home-index-blocks-01"));
    let n=std::env::var("HOME_INDEX_BOOKS").unwrap().parse().unwrap();
    assert!([100_000,1_000_000].contains(&n));
    n
}

#[test]
#[ignore = "only exact diagnostic branch, 100k/1M fixture"]
fn exact_stable_ids_and_bounded_updates() {
    let n=guard();
    let mut books: Vec<_>=(1..=n as u64).map(|i| book(i*3)).collect();
    let start=Instant::now();
    let mut ranked=RankedIndex::build(&books);
    let original_build=start.elapsed().as_micros();
    let start=Instant::now();
    let mut block=BlockIndex::build(&books);
    let block_build=start.elapsed().as_micros();
    block.check();
    let mut cases=compare(&books,&ranked,&block,true);
    println!("HOME_BLOCK_BUILD books={n} original_us={original_build} block_us={block_build} original_payload_bytes={} block_estimated_bytes={}",
             ranked.bytes()+books.capacity()*size_of::<Book>(),block.bytes());
    let mut max_single=0;
    let mut update_count=0;
    for (step, size) in [1,1,1,64,512,1024,1,1,1].into_iter().enumerate() {
        let edits=changes(&books,size,step+1);
        let old=block.clone();
        let old_expected=old.select(2,7,&[],true,false);
        let start=Instant::now();
        let (next,work)=block.updated(&edits);
        let update_us=start.elapsed().as_micros();
        let start=Instant::now();
        apply(&mut books,&edits);
        ranked=RankedIndex::build(&books);
        let rebuild_us=start.elapsed().as_micros();
        next.check();
        assert_eq!(old.select(2,7,&[],true,false),old_expected,"retained generation changed");
        // Source equality is deliberately outside timings.
        source_equal(&books,&next);
        cases+=compare(&books,&ranked,&next,false);
        if size==1 { max_single=max_single.max(work.touched); }
        println!("HOME_BLOCK_UPDATE books={n} step={step} keys={size} update_us={update_us} rebuild_us={rebuild_us} touched_entries={} directory_slots={} original_payload_bytes={} block_estimated_bytes={}",
                 work.touched,work.directory,ranked.bytes()+books.capacity()*size_of::<Book>(),next.bytes());
        update_count+=1;
        block=next;
    }
    // Insert and delete public ID extrema, including sparse high IDs.
    let mut first=book(1); first.public=true; first.campaign=0;
    let mut last=book(n as u64*3+100000); last.public=true; last.campaign=0;
    let edits=vec![(first.id,Some(first)),(last.id,Some(last))];
    let (next,_)=block.updated(&edits);
    apply(&mut books,&edits);
    ranked=RankedIndex::build(&books);
    source_equal(&books,&next);
    cases+=compare(&books,&ranked,&next,true);
    let deletes=vec![(first.id,None),(last.id,None)];
    let (next,_)=next.updated(&deletes);
    apply(&mut books,&deletes);
    ranked=RankedIndex::build(&books);
    source_equal(&books,&next);
    cases+=compare(&books,&ranked,&next,true);

    // Empty and all-campaign catalogues; no organic fallback or pivot panic.
    for small in [vec![],(1..=300).map(|id| Book {
        id,created:id,campaign:id+1000,tier:0,audience:0,public:true,pending_deletion:false
    }).collect::<Vec<_>>()] {
        let old=RankedIndex::build(&small);
        let new=BlockIndex::build(&small);
        cases+=compare(&small,&old,&new,true);
    }
    println!("HOME_BLOCK_PARITY_OK books={n} cases={cases} updates={update_count} max_single_touched={max_single}");
    assert!(max_single<=16384,"single update touched too many entries");
}

// Force leaf splits, adjacent merges, repeated deletes and rank shifts. The
// previous generations must remain valid while the new generation changes.
#[test]
#[ignore = "only exact diagnostic branch"]
fn local_block_churn() {
    let _=guard();
    let mut x=Blocks::build((0_u64..2048).map(|v| v*2).collect());
    let old=x.clone();
    let mut reference=(0_u64..2048).map(|v| v*2).collect::<Vec<_>>();
    let mut work=Work::default();
    for k in 0..1024_u64 {
        x.insert(k*2+1,&mut work);
        let pos=reference.binary_search(&(k*2+1)).unwrap_err();
        reference.insert(pos,k*2+1);
    }
    for k in 0..1536_u64 {
        x.remove(k*2,&mut work);
        let pos=reference.binary_search(&(k*2)).unwrap();
        reference.remove(pos);
    }
    x.finish();
    x.check();
    assert_eq!(x.len,reference.len());
    for (i,&key) in reference.iter().enumerate() {
        assert_eq!(x.at(i),key);
        assert_eq!(x.rank(key),i);
    }
    for i in 0..old.len { assert_eq!(old.at(i),i as u64*2); }
    println!("HOME_BLOCK_CHURN_OK entries={} leaves={} touched={}",x.len,x.leaves.len(),work.touched);
}
