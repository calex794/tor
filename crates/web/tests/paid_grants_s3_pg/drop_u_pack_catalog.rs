//! Real isolated PG18 and MinIO: candidate rows cannot substitute logical
//! identity, become partial, overlap, or alter existing SINGLE references.
use super::*;

#[path = "drop_u_pack_direct_browser.rs"]
mod pack_direct_browser;
#[path = "drop_u_paid_asset_source.rs"]
mod paid_asset_source;
#[path = "drop_u_paid_source.rs"]
mod paid_source;
#[path = "drop_u_pack_source.rs"]
mod selected_source;
#[path = "drop_u_pack_selection.rs"]
mod selection;
use tor_books::services::authoring::{save_chapter, SaveChapterRequest};
use tor_storage::{
    domain::provider::StorageError,
    repositories::{
        encrypted_pack_catalog::PgEncryptedPackCatalog, encrypted_pack_s3::S3EncryptedPackStore,
    },
    services::encrypted_pack::{prepare_encrypted_pack, EncryptedPackMember},
};
use tor_web::PgPaidAuthorPublisher;

const PACK: &str = "a18bf0c4-2026-4050-8354-00000000b001";
const WRONG: &str = "a18bf0c4-2026-4050-8354-00000000b002";
const INCOMPLETE: &str = "a18bf0c4-2026-4050-8354-00000000b003";
const OVERLAP: &str = "a18bf0c4-2026-4050-8354-00000000b004";

fn denied(url: &str, sql: &str, message: &str) {
    let output = Command::new("psql")
        .args([
            "-X",
            "-v",
            "ON_ERROR_STOP=1",
            "--dbname",
            url,
            "--command",
            sql,
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(message),
        "expected {message:?}; got {stderr}"
    );
}

fn copy_header(id: &str) -> String {
    format!(
        "INSERT INTO encrypted_storage_packs
            (id,bucket,object_key,pack_bytes,pack_sha256,member_count)
         SELECT '{id}',bucket,'private/encrypted-packs/{id}.bin',
                pack_bytes,pack_sha256,member_count
         FROM encrypted_storage_packs WHERE id='{PACK}'"
    )
}

pub(super) async fn verify(
    url: &str,
    (owner, session): (i64, &str),
    (registry, store, kek): (&PgStorageRegistry, &S3PrivateStore, &Arc<ContentKek>),
    base_app: &Router,
) {
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(env::var("TOR_TEST_S3_ENDPOINT").as_deref(), Ok(ENDPOINT));
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    let client = Client::from_conf(
        aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new("us-east-1"))
            .credentials_provider(Credentials::new(
                env::var("TOR_TEST_S3_ACCESS_KEY").unwrap(),
                env::var("TOR_TEST_S3_SECRET_KEY").unwrap(),
                None,
                None,
                "drop-u-pack-catalog-ci",
            ))
            .endpoint_url(ENDPOINT)
            .force_path_style(true)
            .retry_config(RetryConfig::standard().with_max_attempts(1))
            .build(),
    );
    let packs = S3EncryptedPackStore::new(client.clone());
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool().clone();
    let candidate = PgEncryptedPackCatalog::new(pool.clone());
    let books = PgPaidStorage::new(pool.clone());
    let publisher = PgPaidAuthorPublisher::new(
        catalog,
        store.clone(),
        Arc::new(ContentKeyring::v1_only(kek.clone())),
        STORE.to_owned(),
    )
    .unwrap();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-pack-catalog','ru','Encrypted PACK catalog','public',{owner},'basic')
             RETURNING id"
        ),
    );
    let mut sources = Vec::new();
    for number in [1, 2] {
        let body = format!("PACK catalog member {number} 😀");
        let entry = save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number,
            expected_revision: 0,
            title: "PACK candidate",
            body: &body,
            access: "paid",
            price_amount: 175,
            command_key: &generate_session_token(),
        })
        .unwrap();
        publisher.publish_bodyless(owner, &entry).await.unwrap();
        let chapter = scalar(
            url,
            &format!("SELECT id FROM chapters WHERE book_id={book} AND chapter_no={number}"),
        );
        let version = scalar(
            url,
            &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
        );
        let pinned = ChapterVersionRef {
            chapter_id: PositiveId::new(chapter).unwrap(),
            version_id: PositiveId::new(version).unwrap(),
        };
        let encrypted = books.encrypted_chapter(pinned).await.unwrap().unwrap();
        let bytes = store.get_verified(&encrypted.object).await.unwrap();
        sources.push((
            EncryptedPackMember {
                pinned,
                object: encrypted.object,
            },
            bytes,
        ));
    }
    let id = ObjectId::parse(PACK).unwrap();
    let prepared = prepare_encrypted_pack(STORE, &id, &sources).unwrap();
    let proof = packs.upload_and_verify(&prepared).await.unwrap();
    candidate.record_candidate(&proof).await.unwrap();
    candidate.record_candidate(&proof).await.unwrap();
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM encrypted_storage_pack_members WHERE pack_id='{PACK}'")
        ),
        2
    );
    for (member, original) in &sources {
        assert_eq!(
            packs
                .fetch_frame(proof.frame(member).unwrap())
                .await
                .unwrap(),
            *original
        );
        assert_eq!(store.get_verified(&member.object).await.unwrap(), *original);
    }

    // Real Chromium witness on the independent candidate before any PACK
    // activation. Only one synthetic chapter key enters the test browser.
    let encrypted = books
        .encrypted_chapter(sources[1].0.pinned)
        .await
        .unwrap()
        .unwrap();
    let delivery =
        PgPrivateDelivery::new(pool, store.clone(), kek.clone(), STORE.to_owned()).unwrap();
    pack_direct_browser::verify(
        &client,
        &delivery,
        &encrypted,
        proof.frame(&sources[1].0).unwrap(),
    )
    .await;

    // Provider proof alone does not let a wrong B version use a real G object.
    let mut wrong = sources[0].clone();
    wrong.0.pinned = sources[1].0.pinned;
    let wrong = prepare_encrypted_pack(STORE, &ObjectId::parse(WRONG).unwrap(), &[wrong]).unwrap();
    let wrong = packs.upload_and_verify(&wrong).await.unwrap();
    assert_eq!(
        candidate.record_candidate(&wrong).await,
        Err(StorageError::Conflict)
    );
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM encrypted_storage_packs WHERE id='{WRONG}'")
        ),
        0
    );

    denied(url, &copy_header(INCOMPLETE), "complete byte range");
    denied(
        url,
        &format!(
            "BEGIN; {}; INSERT INTO encrypted_storage_pack_members
              (pack_id,ordinal,chapter_id,version_id,object_id,frame_offset,frame_bytes,ciphertext_sha256)
             SELECT '{OVERLAP}',ordinal,chapter_id,version_id,object_id,0,frame_bytes,ciphertext_sha256
             FROM encrypted_storage_pack_members WHERE pack_id='{PACK}'; COMMIT;",
            copy_header(OVERLAP)
        ),
        "complete byte range",
    );
    denied(
        url,
        &format!("UPDATE encrypted_storage_packs SET member_count=1 WHERE id='{PACK}'"),
        "immutable encrypted PACK candidate",
    );
    denied(
        url,
        &format!("DELETE FROM encrypted_storage_pack_members WHERE pack_id='{PACK}'"),
        "immutable encrypted PACK candidate",
    );

    // A real catalog proof is tariff-neutral. Only the disposable fixture
    // changes tariff directly; no production transition is enabled here.
    let chapter = sources[0].0.pinned.chapter_id.get();
    pg(
        url,
        &format!("UPDATE chapters SET access_level='free',price_amount=0,edit_revision=edit_revision+1 WHERE id={chapter}"),
    );
    candidate.record_candidate(&proof).await.unwrap();
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}")
        ),
        1
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT object_key FROM storage_objects WHERE id='{}'",
                sources[0].0.object.object_id.as_str()
            )
        ),
        format!(
            "private/chapter-versions/{}.enc",
            sources[0].0.object.object_id.as_str()
        )
    );
    assert_eq!(
        store.get_verified(&sources[0].0.object).await.unwrap(),
        sources[0].1
    );
    selection::verify(url, &candidate, &packs, store, &sources, &id).await;
    selected_source::verify(url, store, kek, (&packs, &client), &sources[0].0, &id).await;
    super::super::drop_u_tariff_scheduled::verify_pack(
        url,
        (owner, session),
        book,
        (store, kek, &packs),
        &sources[0].0,
        &id,
    )
    .await;
    paid_source::verify(url, owner, book, (store, kek, &packs), &sources[1].0, &id).await;
    Box::pin(super::illustrated_pack::verify(
        url,
        (owner, session),
        (registry, store, kek, &packs),
        base_app,
    ))
    .await;
    println!("DROP_U_ENCRYPTED_PACK_CATALOG_OK");
    Box::pin(paid_asset_source::verify(
        url,
        owner,
        (registry, store, kek),
        base_app,
    ))
    .await;
}
