//! Test-only adjacent encrypted PACK transport experiment; no reader grant.
use super::{test_client, ByteStream};
use aws_sdk_s3::Client;
use std::{
    fmt::Write,
    io::Write as _,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, task::JoinSet};
use tor_contracts::paid_delivery::{
    ChapterVersionRef, EncryptedObjectKind, ObjectId, ObjectRef, PositiveId,
};
use tor_storage::{
    domain::provider::StorageError,
    repositories::encrypted_pack_s3::S3EncryptedPackStore,
    services::{
        crypto::{seal_chapter, ContentKek},
        encrypted_pack::{
            prepare_encrypted_pack, EncryptedPackFrame, EncryptedPackMember, VerifiedEncryptedPack,
        },
    },
};

const BUCKET: &str = "tor-private-adjacent-pack-ci";
const CHAPTERS: usize = 64;
const TRIALS: usize = 20;
const MAX_BATCH_BYTES: u64 = 1024 * 1024;
const EXTRA_DELAY_MS: [u64; 2] = [10, 40];

#[derive(Clone, Copy, Debug)]
enum Mode {
    SingleSerial,
    SingleParallel,
    PackSerial,
    PackParallel,
    PackCombined,
}

const MODES: [Mode; 5] = [
    Mode::SingleSerial,
    Mode::SingleParallel,
    Mode::PackSerial,
    Mode::PackParallel,
    Mode::PackCombined,
];

fn synthetic_chapter(n: i64) -> String {
    let mut text = String::new();
    for i in 0..(96 + n % 13 * 16) {
        writeln!(
            text,
            "Глава {n}, абзац {i}: путь через лес и город, 中文 😀, запись {}.",
            n * 79 + i * 31
        )
        .unwrap();
    }
    text
}

fn sealed_sources() -> Vec<(EncryptedPackMember, Vec<u8>)> {
    let kek = ContentKek::from_bytes([32; 32]);
    (1..=i64::try_from(CHAPTERS).unwrap())
        .map(|n| {
            let pinned = ChapterVersionRef {
                chapter_id: PositiveId::new(n).unwrap(),
                version_id: PositiveId::new(n).unwrap(),
            };
            let id = ObjectId::parse(&format!("bd000000-0000-4000-8000-{n:012}")).unwrap();
            let sealed = seal_chapter(pinned, id, &synthetic_chapter(n), &kek).unwrap();
            let object = ObjectRef::new(
                sealed.object_id.clone(),
                EncryptedObjectKind::Chapter,
                sealed.ciphertext_sha256,
                u64::try_from(sealed.ciphertext.len()).unwrap(),
            )
            .unwrap();
            (EncryptedPackMember { pinned, object }, sealed.ciphertext)
        })
        .collect()
}

#[derive(Clone, Copy)]
struct Span {
    start: u64,
    end: u64,
    total: u64,
}

impl Span {
    fn len(self) -> u64 {
        assert!(self.start < self.end && self.end <= self.total);
        self.end - self.start
    }

    fn header(self) -> String {
        format!("bytes={}-{}", self.start, self.end - 1)
    }

    fn response(self) -> String {
        format!("bytes {}-{}/{}", self.start, self.end - 1, self.total)
    }
}

// Laboratory helper only. Verify provider metadata and bound the response
// body from the trusted fixture size, never from a provider-supplied length.
async fn get_exact(client: &Client, key: &str, size: u64, span: Option<Span>) -> Vec<u8> {
    assert!((1..=MAX_BATCH_BYTES).contains(&size));
    let mut request = client.get_object().bucket(BUCKET).key(key);
    if let Some(range) = span {
        assert_eq!(size, range.len());
        request = request.range(range.header());
    }
    let response = request.send().await.unwrap();
    let expected = span.map(Span::response);
    assert_eq!(response.content_range(), expected.as_deref());
    assert_eq!(
        response.content_length(),
        Some(i64::try_from(size).unwrap())
    );
    assert!(response.content_encoding().is_none());
    let mut bytes = Vec::new();
    response
        .body
        .into_async_read()
        .take(size.checked_add(1).unwrap())
        .read_to_end(&mut bytes)
        .await
        .unwrap();
    assert_eq!(u64::try_from(bytes.len()).unwrap(), size);
    bytes
}

struct Fixture {
    client: Client,
    store: S3EncryptedPackStore,
    pack: VerifiedEncryptedPack,
    members: Vec<EncryptedPackMember>,
    offsets: Vec<u64>,
    original: Vec<u8>,
}

impl Fixture {
    async fn seed() -> Self {
        let (client, _) = test_client();
        client.create_bucket().bucket(BUCKET).send().await.unwrap();
        let sources = sealed_sources();
        let mut offsets = vec![0_u64];
        for (index, (member, bytes)) in sources.iter().enumerate() {
            client
                .put_object()
                .bucket(BUCKET)
                .key(format!("single/{index}.bin"))
                .if_none_match("*")
                .body(ByteStream::from(bytes.clone()))
                .send()
                .await
                .unwrap();
            offsets.push(
                offsets[index]
                    .checked_add(member.object.size_bytes)
                    .unwrap(),
            );
        }
        let id = ObjectId::parse("bd000000-0000-4000-8000-000000000099").unwrap();
        let prepared = prepare_encrypted_pack(BUCKET, &id, &sources).unwrap();
        let store = S3EncryptedPackStore::new(client.clone());
        let pack = store.upload_and_verify(&prepared).await.unwrap();
        let original = prepared.bytes().to_vec();
        let members = sources.into_iter().map(|(member, _)| member).collect();
        Self {
            client,
            store,
            pack,
            members,
            offsets,
            original,
        }
    }

    fn frame(&self, index: usize) -> &EncryptedPackFrame {
        self.pack.frame(&self.members[index]).unwrap()
    }

    fn span(&self, start: usize, count: usize) -> Span {
        Span {
            start: self.offsets[start],
            end: self.offsets[start.checked_add(count).unwrap()],
            total: self.pack.target().size(),
        }
    }

    async fn read_one(&self, index: usize, single: bool, delay: Duration) -> u64 {
        let frame = self.frame(index);
        pause_before_get(delay).await;
        let bytes = if single {
            let bytes = get_exact(
                &self.client,
                &format!("single/{index}.bin"),
                frame.size(),
                None,
            )
            .await;
            frame.verify_ciphertext(&bytes).unwrap();
            bytes
        } else {
            self.store.fetch_frame(frame).await.unwrap()
        };
        u64::try_from(bytes.len()).unwrap()
    }

    // Only an exact contiguous window in this one verified, immutable PACK.
    // No gaps, browser input, decryption, authorization or production wiring.
    async fn combined(
        &self,
        start: usize,
        count: usize,
        delay: Duration,
    ) -> Result<u64, StorageError> {
        let span = self.span(start, count);
        pause_before_get(delay).await;
        let bytes = get_exact(
            &self.client,
            self.pack.target().key(),
            span.len(),
            Some(span),
        )
        .await;
        for index in start..start + count {
            let frame = self.frame(index);
            let one = self.span(index, 1);
            assert_eq!(frame.gateway_range(), one.header());
            let lo = usize::try_from(one.start - span.start).unwrap();
            let hi = usize::try_from(one.end - span.start).unwrap();
            frame.verify_ciphertext(&bytes[lo..hi])?;
        }
        Ok(u64::try_from(bytes.len()).unwrap())
    }

    async fn separate(
        self: &Arc<Self>,
        mode: Mode,
        start: usize,
        count: usize,
        delay: Duration,
    ) -> u64 {
        let single = matches!(mode, Mode::SingleSerial | Mode::SingleParallel);
        let parallel = matches!(mode, Mode::SingleParallel | Mode::PackParallel);
        let mut jobs = JoinSet::new();
        let mut bytes = 0_u64;
        for index in start..start + count {
            if parallel {
                let fixture = Arc::clone(self);
                jobs.spawn(async move { fixture.read_one(index, single, delay).await });
            } else {
                bytes += self.read_one(index, single, delay).await;
            }
        }
        while let Some(result) = jobs.join_next().await {
            bytes += result.unwrap();
        }
        bytes
    }

    async fn sample(
        self: &Arc<Self>,
        mode: Mode,
        start: usize,
        count: usize,
        delay: Duration,
    ) -> u64 {
        match mode {
            Mode::PackCombined => self.combined(start, count, delay).await.unwrap(),
            _ => self.separate(mode, start, count, delay).await,
        }
    }

    async fn check_corruption(&self) {
        let mut corrupt = self.original.clone();
        let index = usize::try_from(self.offsets[2]).unwrap();
        corrupt[index] ^= 1;
        self.client
            .put_object()
            .bucket(BUCKET)
            .key(self.pack.target().key())
            .metadata("sha256", hex::encode(self.pack.target().sha256()))
            .body(ByteStream::from(corrupt))
            .send()
            .await
            .unwrap();
        assert_eq!(
            self.combined(1, 5, Duration::ZERO).await,
            Err(StorageError::Corrupt)
        );
        assert_eq!(
            self.combined(0, 1, Duration::ZERO).await.unwrap(),
            self.frame(0).size()
        );
    }
}

// Artificial request delay, not packet-level emulation or observed cloud RTT.
// Applied once per real GET; parallel GET delays may overlap.
async fn pause_before_get(delay: Duration) {
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
}

fn report(mode: Mode, count: usize, bytes: u64, mut times: Vec<u128>, delay: Duration) {
    times.sort_unstable();
    let gets = if matches!(mode, Mode::PackCombined) {
        TRIALS
    } else {
        TRIALS * count
    };
    let label = if delay.is_zero() {
        "PACK_RANGE_BENCH"
    } else {
        "PACK_DELAY_BENCH"
    };
    // Direct stdout keeps the numeric evidence in the default captured CI lane.
    writeln!(
        std::io::stdout().lock(),
        "{label} mode={mode:?} batch={count} trials={TRIALS} logical_gets={gets} payload_bytes={bytes} extra_delay_ms={} p50_us={} p95_us={}",
        delay.as_millis(),
        times[TRIALS.div_ceil(2) - 1],
        times[(TRIALS * 95).div_ceil(100) - 1]
    )
    .unwrap();
}

async fn compare(fixture: &Arc<Fixture>, count: usize, delay: Duration) {
    let mut times: [Vec<u128>; MODES.len()] = std::array::from_fn(|_| Vec::new());
    let mut bytes = [0_u64; MODES.len()];
    for trial in 0..TRIALS {
        let start = (trial * 7) % (CHAPTERS - count + 1);
        let expected = fixture.span(start, count).len();
        for shift in 0..MODES.len() {
            let index = (trial + shift) % MODES.len();
            let started = Instant::now();
            let observed = tokio::time::timeout(
                Duration::from_secs(10),
                fixture.sample(MODES[index], start, count, delay),
            )
            .await
            .unwrap();
            times[index].push(started.elapsed().as_micros());
            assert_eq!(observed, expected);
            bytes[index] += observed;
        }
    }
    for (index, samples) in times.into_iter().enumerate() {
        assert_eq!(bytes[index], bytes[0]);
        report(MODES[index], count, bytes[index], samples, delay);
    }
}

#[tokio::test]
#[ignore = "requires disposable loopback MinIO, no remote provider"]
async fn encrypted_pack_adjacent_range_comparison() {
    let fixture = Arc::new(Fixture::seed().await);
    // Warm up each mode before measuring; all ciphertext is identical.
    for mode in MODES {
        assert_eq!(
            fixture
                .sample(mode, CHAPTERS - 10, 10, Duration::ZERO)
                .await,
            fixture.span(CHAPTERS - 10, 10).len()
        );
    }
    for count in [1, 5, 10] {
        compare(&fixture, count, Duration::ZERO).await;
    }
    for delay_ms in EXTRA_DELAY_MS {
        for count in [5, 10] {
            compare(&fixture, count, Duration::from_millis(delay_ms)).await;
        }
    }
    fixture.check_corruption().await;
    writeln!(std::io::stdout().lock(), "PACK_DELAY_SENSITIVITY_OK").unwrap();
    writeln!(std::io::stdout().lock(), "PACK_ADJACENT_RANGE_BENCH_OK").unwrap();
}
