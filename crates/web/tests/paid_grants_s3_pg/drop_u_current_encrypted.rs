//! DROP-U1: real PG/MinIO current FREE authorization for the unchanged cipher.
//! A synthetic tariff update is confined to this disposable fixture.
use super::*;

#[path = "drop_u_guest_prefix.rs"]
mod guest_prefix;
#[path = "drop_u_live_chromium.rs"]
mod live_chromium;
#[path = "seo_encrypted_rebuild.rs"]
mod seo_load;
#[path = "drop_u_seo_source.rs"]
mod seo_source;
#[path = "drop_u_server_source.rs"]
mod server_source;
pub(super) use server_source::fixture_policy_fence;
use tor_books::services::authoring::{save_chapter, SaveChapterRequest};
use tor_contracts::paid_delivery::{ChapterVersionPort, DeliveryError};
use tor_reading::{
    repositories::{free_s3_ref::PgFreeS3Ref, PgLibrary, PgReadingSync},
    services::{
        paid_delivery::{
            issue_current_encrypted_free_grant, issue_saved_encrypted_free_grant,
            CurrentEncryptedFreePort, CurrentFreeAccess,
        },
        progress::ReadingPlace,
    },
};
use tor_web::PgPaidAuthorPublisher;

pub(super) async fn verify(
    url: &str,
    owner: i64,
    (store, kek, legacy_store): (&S3PrivateStore, &Arc<ContentKek>, &S3FreeChapterStore),
    (base_app, shared): (&Router, &PgAccounts),
) {
    // All guest checks, storage reads and the SEO worker share the same pool.
    let pool = shared.pool().clone();
    let catalog = PgCatalog::new(pool.clone());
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
    let accounts = PgAccounts::from_pool(pool.clone());
    let library = PgLibrary::new(pool.clone());
    let sync = PgReadingSync::new(pool.clone());
    let (reader_id, reader_token) = user(&accounts, "drop-u-saved-reader@tor-ci.example").await;
    let (other_id, other_token) = user(&accounts, "drop-u-saved-other@tor-ci.example").await;
    let (browser_id, browser_token) = user(&accounts, "drop-u-browser-reader@tor-ci.example").await;
    let (_, source_token) = user(&accounts, "drop-u-source-reader@tor-ci.example").await;
    let browser_digest = session_token_digest(&browser_token);
    let reader_digest = session_token_digest(&reader_token);
    let other_digest = session_token_digest(&other_token);
    let signer = Arc::new(
        PgPrivateDelivery::new(pool, store.clone(), kek.clone(), STORE.to_owned()).unwrap(),
    );
    let app = tor_web::free_reader_http::with_encrypted_single_reader_and_source(
        base_app.clone(),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
        signer.clone(),
        ENDPOINT.to_owned(),
        signer.clone(),
    )
    .unwrap();
    let current_path = format!("/api/v1/chapters/{chapter}/free-cipher-grant?version_id={version}");
    let saved_path = format!("{current_path}&mode=saved");
    let page_path = format!("/reader/{chapter}");
    let archive_path = format!("/me/library/saved/{chapter}");
    let grant =
        || issue_current_encrypted_free_grant(&authority, signer.as_ref(), pinned.chapter_id, None);
    assert_eq!(grant().await.unwrap_err(), DeliveryError::Hidden);
    assert_eq!(
        private_get(&app, &current_path, None).await.status(),
        StatusCode::NOT_FOUND
    );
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
    let flow_authority = format!(
        "SELECT public.flow_reading_current_free({version},decode('{}','hex'))",
        hex::encode(reader_digest)
    );
    // Real C-owned publication, encrypted manifest and authenticated login.
    // No issue from the same edition without an actual current live scope.
    assert_eq!(pg(url, &flow_authority), "t");
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT public.flow_reading_current_free({version},decode('{}','hex'))",
                "00".repeat(32)
            )
        ),
        "f"
    );
    server_source::verify(
        url,
        book,
        pinned,
        &authority,
        signer.as_ref(),
        (&app, &source_token),
        legacy_store,
    )
    .await;
    seo_source::verify(url, book, pinned, &authority, signer.as_ref(), &accounts).await;
    let issued = grant().await.unwrap();
    assert_eq!(issued.pinned, pinned);
    assert_eq!(issued.plaintext_sha256, authorized.plaintext_sha256);
    decrypt_current(issued.content);
    let page = private_get(&app, &page_path, None).await;
    assert_cipher_page(page, version, false).await;
    // The guest shell and the signed-in browser must use the actual reader JS.
    library.add_book(browser_id, book).await.unwrap();
    assert_eq!(
        issue_saved_encrypted_free_grant(&authority, signer.as_ref(), pinned, &browser_digest)
            .await
            .unwrap_err(),
        DeliveryError::Hidden
    );
    // Use the actual encrypted reader, not a synthetic delivery response.
    // The existing FLOW worker supplies a live epoch and the browser must
    // receive its signed offer from the real post-render confirmation.
    use tor_recommendations::domain::flow_engine::witness::{Key, Keyring};
    let (runtime, mut worker) =
        tor_web::flow_exposure::Runtime::new(accounts.clone(), ORIGIN.to_owned(), false, None);
    worker.prepare().await.unwrap();
    let runtime =
        runtime.with_compact_engine(Keyring::new(Key::new(1, [23; 32]).unwrap(), None).unwrap());
    let flow_app = runtime.attach(app.clone());
    let collector = worker.spawn_managed();
    live_chromium::verify_flow(&flow_app, chapter, version, &browser_token).await;
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT count(DISTINCT g.sid) FROM flow_reading_grants g
                 JOIN flow_reading_editions e ON e.sid=g.sid AND e.edition=g.edition
                 WHERE g.edition={version} AND e.segments<>0"
            )
        ),
        "2"
    );
    // Exercise the same immutable encrypted edition under login-preview.
    // Reuse the one-book test fence; production rollout remains closed.
    server_source::fixture_policy_fence(Some(book));
    pg(
        url,
        &format!(
            "UPDATE books SET guest_read_mode='login_preview',
             guest_open_through_chapter_no=0,guest_policy_revision=guest_policy_revision+1
             WHERE id={book}"
        ),
    );
    assert_eq!(pg(url, &flow_authority), "t");
    live_chromium::verify_restricted(&flow_app, chapter, version, &source_token).await;
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT count(DISTINCT g.sid) FROM flow_reading_grants g
                 JOIN flow_reading_editions e ON e.sid=g.sid AND e.edition=g.edition
                 WHERE g.edition={version} AND e.segments<>0"
            )
        ),
        "3"
    );
    pg(
        url,
        &format!(
            "UPDATE books SET guest_read_mode='open',
             guest_policy_revision=guest_policy_revision+1 WHERE id={book}"
        ),
    );
    server_source::fixture_policy_fence(None);
    assert_eq!(
        issue_saved_encrypted_free_grant(&authority, signer.as_ref(), pinned, &browser_digest)
            .await
            .unwrap()
            .pinned,
        pinned
    );
    let guest = private_get(&app, &current_path, None).await;
    assert_eq!(guest.status(), StatusCode::OK);
    assert_eq!(guest.headers()[header::CACHE_CONTROL], "no-store");
    let guest = decode(guest).await;
    assert_eq!(guest["schema"], "tor.free-encrypted-single-grant.v1");
    assert_eq!(guest["chapter_id"], chapter.to_string());
    assert_eq!(guest["version_id"], version.to_string());
    assert_eq!(
        guest["plaintext_sha256"],
        hex::encode(authorized.plaintext_sha256)
    );
    decrypt_wire(guest, chapter, version);
    let wrong = format!(
        "/api/v1/chapters/{chapter}/free-cipher-grant?version_id={}",
        version + 1
    );
    assert_eq!(
        private_get(&app, &wrong, None).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        private_get(&app, &saved_path, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    for (name, value) in [
        ("origin", "https://foreign.example"),
        ("range", "bytes=0-15"),
        ("sec-purpose", "prefetch"),
        ("sec-fetch-site", "same-site"),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(&current_path)
                    .header(name, value)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    // Saving a book alone never grants an edition. Only a verified open
    // followed by C-08 capture creates an actor-specific pin.
    library.add_book(reader_id, book).await.unwrap();
    library.add_book(other_id, book).await.unwrap();
    let saved =
        || issue_saved_encrypted_free_grant(&authority, signer.as_ref(), pinned, &reader_digest);
    assert_eq!(saved().await.unwrap_err(), DeliveryError::Hidden);
    assert_eq!(
        private_get(&app, &saved_path, Some(&reader_token))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    // Current HTTP grant issues the real exact C-08 intent, not the pin.
    let response = private_get(&app, &current_path, Some(&reader_token)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = decode(response).await;
    decrypt_current(&response["content"]);
    assert_eq!(saved().await.unwrap_err(), DeliveryError::Hidden);
    let csrf = generate_session_token();
    let ack = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/chapters/{chapter}/free-open"))
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/json")
                .header(
                    header::COOKIE,
                    format!("tor-dev-session={reader_token}; tor-dev-csrf={csrf}"),
                )
                .header("x-csrf-token", &csrf)
                .body(Body::from(
                    json!({
                        "version_id":version.to_string(),
                        "sha256":hex::encode(authorized.plaintext_sha256)
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ack.status(), StatusCode::NO_CONTENT);
    assert_eq!(saved().await.unwrap().pinned, pinned);
    assert_eq!(
        issue_saved_encrypted_free_grant(&authority, signer.as_ref(), pinned, &other_digest)
            .await
            .unwrap_err(),
        DeliveryError::Hidden
    );
    let position = ReadingPlace {
        block_index: 1,
        char_offset: 1,
    };
    assert_eq!(
        sync.free_source_position(chapter, version, position)
            .await
            .unwrap(),
        (true, false)
    );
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
    assert_eq!(pg(url, &flow_authority), "f");
    assert_eq!(saved().await.unwrap_err(), DeliveryError::Hidden);
    assert_eq!(
        private_get(&app, &saved_path, Some(&reader_token))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    pg(
        url,
        &format!(
            "UPDATE books SET admin_hold=false WHERE id={book};
             UPDATE chapters SET access_level='paid',price_amount=175,edit_revision=edit_revision+1
             WHERE id={chapter}"
        ),
    );
    assert_eq!(grant().await.unwrap_err(), DeliveryError::Hidden);
    assert_eq!(pg(url, &flow_authority), "f");
    // The historical pin remains readable even when the chapter is PAID.
    let retained = saved().await.unwrap();
    assert_eq!(retained.pinned, pinned);
    assert_eq!(retained.plaintext_sha256, authorized.plaintext_sha256);
    decrypt_current(retained.content);
    assert_eq!(
        private_get(&app, &current_path, None).await.status(),
        StatusCode::NOT_FOUND
    );
    live_chromium::verify(&flow_app, chapter, version, &browser_token, true).await;
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT count(DISTINCT g.sid) FROM flow_reading_grants g
                 JOIN flow_reading_editions e ON e.sid=g.sid AND e.edition=g.edition
                 WHERE g.edition={version} AND e.segments<>0 AND g.source=1"
            )
        ),
        "1"
    );
    // All fixture browser contexts and the loopback HTTP listener are gone.
    assert!(collector.shutdown_after_http_drained().await);
    let archived = private_get(&app, &archive_path, Some(&reader_token)).await;
    assert_cipher_page(archived, version, true).await;
    assert_eq!(
        private_get(&app, &archive_path, Some(&other_token))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let historical = private_get(&app, &saved_path, Some(&reader_token)).await;
    assert_eq!(historical.status(), StatusCode::OK);
    let historical = decode(historical).await;
    assert_eq!(historical["version_id"], version.to_string());
    decrypt_wire(historical, chapter, version);
    assert_eq!(
        private_get(&app, &saved_path, Some(&other_token))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        sync.free_source_position(chapter, version, position)
            .await
            .unwrap(),
        (true, false)
    );
    assert_eq!(
        issue_saved_encrypted_free_grant(&authority, signer.as_ref(), pinned, &other_digest)
            .await
            .unwrap_err(),
        DeliveryError::Hidden
    );
    pg(
        url,
        &format!("UPDATE sessions SET revoked_at=now() WHERE user_id={reader_id}"),
    );
    assert_eq!(saved().await.unwrap_err(), DeliveryError::Hidden);
    assert_eq!(
        private_get(&app, &saved_path, Some(&reader_token))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    writeln!(
        std::io::stdout().lock(),
        "DROP_U_ENCRYPTED_FREE_HTTP_CURRENT_AND_SAVED_EXACT_GRANTS_OK"
    )
    .unwrap();
    writeln!(
        std::io::stdout().lock(),
        "DROP_U_SAVED_FREE_PIN_AND_SOURCE_POSITION_SURVIVE_PAID_TARIFF_OK"
    )
    .unwrap();
    writeln!(
        std::io::stdout().lock(),
        "DROP_U_CURRENT_FREE_REUSES_VERIFIED_CIPHERTEXT_WITHOUT_NEW_EDITION_OK"
    )
    .unwrap();
    Box::pin(seo_load::verify(
        url,
        owner,
        &app,
        &accounts,
        &publisher,
        legacy_store,
        signer.clone(),
    ))
    .await;
}

async fn assert_cipher_page(response: Response, version: i64, saved: bool) {
    assert_eq!(response.status(), StatusCode::OK);
    let csp = response.headers()["content-security-policy"]
        .to_str()
        .unwrap();
    assert!(csp.contains(&format!("connect-src 'self' {ENDPOINT};")));
    assert!(!csp.contains("unsafe-inline"));
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let html = html_body(response).await;
    assert!(html.contains(&format!("data-free-cipher-origin=\"{ENDPOINT}\"")));
    assert!(html.contains(&format!("data-free-s3-version=\"{version}\"")));
    assert_eq!(html.contains("data-free-s3-saved=\"1\""), saved);
    assert!(!html.contains("data-free-pack-reader=\"1\""));
    assert!(!html.contains("data-free-same-origin=\"1\""));
    assert_eq!(html.contains("free-grant?format=source"), !saved);
    assert!(!html.contains(TEXT_V2));
    assert!(!html.contains("dek_b64u"));
    assert!(!html.contains("ciphertext_url"));
}

/// Exercise the actual browser module, not a second hand-written decoder.
fn decrypt_wire(grant: Value, chapter: i64, version: i64) {
    #[derive(serde::Serialize)]
    struct Input {
        grant: Value,
        chapter: String,
        version: String,
        text: &'static str,
        origin: &'static str,
    }
    const VERIFY: &str = r#"
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { webcrypto } from 'node:crypto';
import { pathToFileURL } from 'node:url';
globalThis.crypto ??= webcrypto;
const { decryptFreeGrant } = await import(pathToFileURL(process.argv[1]).href);
const { grant, chapter, version, text, origin } = JSON.parse(readFileSync(0,'utf8'));
const decode = (value, id = version, host = origin, retrieve = fetch) =>
  decryptFreeGrant(value, chapter, id, host, retrieve);
const opened = await decode(grant);
assert.equal(opened.versionId, version);
assert.equal(opened.text, text);
assert.equal(opened.plaintextSha256, grant.plaintext_sha256);
let requests = 0;
const never = async () => { requests++; throw Error('unexpected GET'); };
for (const changed of [
  {...grant, schema:'tor.paid_delivery.v1'},
  {...grant, version_id:String(BigInt(version)+1n)},
  {...grant, plaintext_sha256:'0'.repeat(64)},
  {...grant, expires_at:'2000-01-01T00:00:00Z'},
]) await assert.rejects(() => decode(changed, version, origin, never));
await assert.rejects(() => decode(grant, version, 'https://wrong.example', never));
assert.equal(requests, 0);
await assert.rejects(() => decode(grant, version, origin, async (url, opts) => {
  const reply = await fetch(url, opts);
  const bytes = new Uint8Array(await reply.arrayBuffer());
  bytes[bytes.length-1] ^= 1;
  return new Response(bytes);
}));
"#;
    let module =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/newboo-paid-reader.mjs");
    let mut child = Command::new("node")
        .args(["--input-type=module", "-e", VERIFY])
        .arg(module)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    {
        let mut input = child.stdin.take().unwrap();
        serde_json::to_writer(
            &mut input,
            &Input {
                grant,
                chapter: chapter.to_string(),
                version: version.to_string(),
                text: TEXT_V2,
                origin: ENDPOINT,
            },
        )
        .unwrap();
    }
    assert!(
        child.wait().unwrap().success(),
        "the real FREE browser decoder must verify the exact edition and reject tampering"
    );
}

fn decrypt_current<T: serde::Serialize>(content: T) {
    #[derive(serde::Serialize)]
    struct Input<T> {
        content: T,
        text: &'static str,
    }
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
        serde_json::to_writer(
            &mut input,
            &Input {
                content,
                text: TEXT_V2,
            },
        )
        .unwrap();
    }
    assert!(
        child.wait().unwrap().success(),
        "current exact ciphertext must decrypt"
    );
}
