//! CLIENT-PERF-05c: actual immutable paid edition with ten real MinIO rasters.
use super::*;
use std::io::Cursor;

const COUNT: usize = 10;
const SIDE: u32 = 2048;
const BODY: &str = "b18bf0c4-2026-4050-8354-000000000001";

fn png(index: u8) -> Vec<u8> {
    let raster = image::GrayImage::from_pixel(SIDE, SIDE, image::Luma([index]));
    let mut buffer = Cursor::new(Vec::new());
    image::DynamicImage::ImageLuma8(raster)
        .write_to(&mut buffer, image::ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

async fn publish(
    fixture: &Fixture<'_>,
    (registry, store, kek): (&PgStorageRegistry, &S3PrivateStore, &Arc<ContentKek>),
    assets: &[String],
) -> ChapterVersionRef {
    let catalog = PgCatalog::connect(fixture.url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool().clone());
    let owner = fixture.owner;
    let book = scalar(
        fixture.url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:client-perf-paid-media','ru','Client performance illustrated','public',{owner},'basic') RETURNING id"
        ),
    );
    let mut markdown = String::from("CLIENT-PERF-REAL-PAID\n\n");
    let separator = "Текст между иллюстрациями ".repeat(120);
    for (index, id) in assets.iter().enumerate() {
        markdown.push_str(&format!("![Image {}](asset:{id})\n\n", index + 1));
        markdown.push_str(separator.trim_end());
        markdown.push_str("\n\n");
    }
    markdown.truncate(markdown.trim_end().len());
    assert!(markdown.chars().count() <= 50_000);
    let entry = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Illustrated resource acceptance",
        body: &markdown,
        access: "paid",
        price_amount: 175,
        command_key: &generate_session_token(),
    })
    .unwrap();
    let prepared = books
        .prepare_new_paid_chapter_bodyless(owner, &entry)
        .await
        .unwrap();
    let pinned = ChapterVersionRef {
        chapter_id: PositiveId::new(prepared.chapter_id).unwrap(),
        version_id: PositiveId::new(prepared.version_id).unwrap(),
    };
    let body = ObjectId::parse(BODY).unwrap();
    let sealed = seal_chapter(pinned, body.clone(), &markdown, kek).unwrap();
    let object = registry.reserve_pending(&sealed, kek, STORE).await.unwrap();
    let receipt = upload_and_verify(store, &object, &sealed.ciphertext)
        .await
        .unwrap();
    registry.mark_ready(&receipt).await.unwrap();

    let ring = ContentKeyring::v1_only(kek.clone());
    let repository = PgPaidAssets::new(catalog.pool().clone());
    for (index, id) in assets.iter().enumerate() {
        let ordinal = i16::try_from(index + 1).unwrap();
        let asset = ObjectId::parse(id).unwrap();
        let bytes = png(u8::try_from(ordinal).unwrap());
        let sealed = seal_asset(pinned, asset.clone(), &bytes, "image/png", kek).unwrap();
        let object = registry
            .reserve_pending_asset(&sealed, &ring, STORE)
            .await
            .unwrap();
        let receipt = upload_and_verify(store, &object, &sealed.ciphertext)
            .await
            .unwrap();
        registry.mark_ready(&receipt).await.unwrap();
        repository
            .attach_prepared(owner, pinned, ordinal, "image/png", &asset)
            .await
            .unwrap();
    }
    books
        .attach_verified_and_publish_bodyless(
            owner,
            book,
            pinned,
            &body,
            PaidPublication::Publish {
                expected_current: None,
            },
            &markdown,
        )
        .await
        .unwrap();
    pinned
}

// Real neighboring metadata, like the existing mixed TOC fixture.
// The first edition is the actual encrypted/purchased anchor, while locked
// neighboring bodies are synthetic legacy rows, not deliverable S3 objects.
fn seed_toc(url: &str, pinned: ChapterVersionRef) -> Vec<Value> {
    let book = scalar(
        url,
        &format!(
            "SELECT book_id FROM chapters WHERE id={}",
            pinned.chapter_id.get()
        ),
    );
    pg(
        url,
        &format!(
            "BEGIN;
             INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount,reader_released_at)
             SELECT {book},n,
               CASE WHEN n=1001 THEN 'CLIENT-PERF-HIDDEN-DRAFT'
                    WHEN n=1002 THEN 'CLIENT-PERF-HIDDEN-FUTURE'
                    ELSE 'TOC fixture '||n END,
               CASE WHEN n=1001 THEN 'draft' ELSE 'public' END,
               CASE WHEN n%3=0 AND n<=1000 THEN 'paid' ELSE 'free' END,
               CASE WHEN n%3=0 AND n<=1000 THEN 175 ELSE 0 END,
               CASE WHEN n=1002 THEN now()+interval '3 days' ELSE NULL END
             FROM generate_series(2,1002) n;
             INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             SELECT id,1,'CLIENT-PERF-TOC-BODY-NOT-METADATA'
             FROM chapters WHERE book_id={book} AND chapter_no>1;
             INSERT INTO chapter_publications(chapter_id,version_id)
             SELECT c.id,v.id FROM chapters c JOIN chapter_versions v ON v.chapter_id=c.id
             WHERE c.book_id={book} AND c.chapter_no>1;
             COMMIT;"
        ),
    );
    let rows: Vec<Value> = serde_json::from_str(&pg(
        url,
        &format!(
            "SELECT json_agg(json_build_object('id',id::text,'number',chapter_no,
                 'state',CASE WHEN chapter_no=1 THEN 'current'
                              WHEN access_level='paid' THEN 'locked' ELSE 'free' END)
                 ORDER BY chapter_no)
             FROM chapters WHERE book_id={book} AND chapter_no<=1000"
        ),
    ))
    .unwrap();
    assert_eq!(rows.len(), 1000);
    assert_eq!(rows[0]["id"], pinned.chapter_id.wire());
    rows
}

pub(super) async fn verify(
    fixture: &Fixture<'_>,
    storage: (&PgStorageRegistry, &S3PrivateStore, &Arc<ContentKek>),
) {
    let assets: Vec<String> = (1..=COUNT)
        .map(|index| format!("b18bf0c4-2026-4050-8354-{:012x}", 0x1000 + index))
        .collect();
    let pinned = publish(fixture, storage, &assets).await;
    let toc = seed_toc(fixture.url, pinned);
    let catalog = PgCatalog::connect(fixture.url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool().clone());
    let (buyer, token) = user(&accounts, "client-perf-paid-media@tor-ci.example").await;
    pg(
        fixture.url,
        &format!(
            "INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency)
             VALUES({buyer},600,'RUB')"
        ),
    );
    let purchase = PgCheckout::new(catalog.pool().clone())
        .checkout_once(
            &PurchaseCommand::new(
                PositiveId::new(buyer).unwrap(),
                WalletId::new(buyer).unwrap(),
                pinned,
                MoneyMinor::new(175).unwrap(),
                IdempotencyKey::parse(&generate_session_token()).unwrap(),
            )
            .unwrap(),
        )
        .await
        .unwrap()
        .purchase_id
        .get();
    browser::verify_scale(fixture, pinned, &token, purchase, &assets, &toc).await;
}
