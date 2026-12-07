//! DROP-U1: real PG/MinIO current FREE authorization for the unchanged cipher.
//! A synthetic tariff update is confined to this disposable fixture.
use super::*;
use tor_books::services::authoring::{save_chapter, SaveChapterRequest};
use tor_contracts::paid_delivery::{ChapterVersionPort, DeliveryError};
use tor_reading::{
    repositories::free_s3_ref::PgFreeS3Ref,
    services::paid_delivery::{
        issue_current_encrypted_free_grant, CurrentEncryptedFreePort, CurrentFreeAccess,
    },
};
use tor_web::PgPaidAuthorPublisher;

pub(super) async fn verify(
    url: &str,
    owner: i64,
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool().clone();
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
             VALUES('ci:drop-u-current-cipher','ru','DROP-U','public',{owner},'basic') RETURNING id"
        ),
    );
    let entry = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Current immutable ciphertext",
        body: TEXT_V2,
        access: "paid",
        price_amount: 175,
        command_key: &generate_session_token(),
    })
    .unwrap();
    publisher.publish_bodyless(owner, &entry).await.unwrap();
    let chapter = scalar(
        url,
        &format!("SELECT id FROM chapters WHERE book_id={book}"),
    );
    let version = scalar(
        url,
        &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
    );
    let pinned = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).unwrap(),
        version_id: PositiveId::new(version).unwrap(),
    };
    let before = PgPaidStorage::new(pool.clone())
        .encrypted_chapter(pinned)
        .await
        .unwrap()
        .unwrap();
    let authority = PgFreeS3Ref::new(pool.clone());
    let signer =
        PgPrivateDelivery::new(pool, store.clone(), kek.clone(), STORE.to_owned()).unwrap();
    let grant = || issue_current_encrypted_free_grant(&authority, &signer, pinned.chapter_id, None);
    assert_eq!(grant().await.unwrap_err(), DeliveryError::Hidden);
    pg(
        url,
        &format!(
            "UPDATE chapters SET access_level='free',price_amount=0,edit_revision=edit_revision+1
             WHERE id={chapter}"
        ),
    );
    let authorized = authority
        .current_encrypted_free(pinned.chapter_id, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(authorized.pinned, pinned);
    assert_eq!(authorized.encrypted, before);
    assert_eq!(authorized.access, CurrentFreeAccess::Open);
    let issued = grant().await.unwrap();
    assert_eq!(issued.pinned, pinned);
    assert_eq!(issued.plaintext_sha256, authorized.plaintext_sha256);
    decrypt_current(serde_json::to_value(issued.content).unwrap());
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT p.version_id,v.body_markdown IS NULL,v.storage_object_id,
                    (SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}),
                    (SELECT count(*) FROM free_chapter_storage_objects WHERE chapter_id={chapter})
                 FROM chapter_publications p JOIN chapter_versions v ON v.id=p.version_id
                 WHERE p.chapter_id={chapter}"
            ),
        ),
        format!("{version}|t|{}|1|0", before.object.object_id.as_str())
    );
    pg(
        url,
        &format!("UPDATE books SET admin_hold=true WHERE id={book}"),
    );
    assert_eq!(grant().await.unwrap_err(), DeliveryError::Hidden);
    pg(
        url,
        &format!(
            "UPDATE books SET admin_hold=false WHERE id={book};
             UPDATE chapters SET access_level='paid',price_amount=175,edit_revision=edit_revision+1
             WHERE id={chapter}"
        ),
    );
    assert_eq!(grant().await.unwrap_err(), DeliveryError::Hidden);
    writeln!(
        std::io::stdout().lock(),
        "DROP_U_CURRENT_FREE_REUSES_VERIFIED_CIPHERTEXT_WITHOUT_NEW_EDITION_OK"
    )
    .unwrap();
}

fn decrypt_current(content: Value) {
    const VERIFY: &str = r#"
const {readFileSync}=require('node:fs');
const {webcrypto,createHash}=require('node:crypto');
const {gunzipSync}=require('node:zlib');
const norm=x=>Buffer.from(x,'base64url');
(async()=>{
  const {content:c,text}=JSON.parse(readFileSync(0,'utf8'));
  if(new URL(c.ciphertext_url).origin!=='http://127.0.0.1:9000') throw 0;
  const r=await fetch(c.ciphertext_url);
  if(!r.ok) throw 0;
  const bytes=Buffer.from(await r.arrayBuffer());
  if(createHash('sha256').update(bytes).digest('hex')!==c.object_sha256) throw 0;
  const key=await webcrypto.subtle.importKey('raw',norm(c.dek_b64u),'AES-GCM',false,['decrypt']);
  const clear=Buffer.from(await webcrypto.subtle.decrypt(
    {name:'AES-GCM',iv:norm(c.nonce_b64u),additionalData:norm(c.aad_b64u)},key,bytes));
  if(c.codec!=='gzip' || !gunzipSync(clear).equals(Buffer.from(text))) throw 0;
})().catch(()=>process.exitCode=1);
"#;
    let mut child = Command::new("node")
        .args(["-e", VERIFY])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    {
        let mut input = child.stdin.take().unwrap();
        serde_json::to_writer(&mut input, &json!({"content":content,"text":TEXT_V2})).unwrap();
    }
    assert!(
        child.wait().unwrap().success(),
        "current exact ciphertext must decrypt"
    );
}
