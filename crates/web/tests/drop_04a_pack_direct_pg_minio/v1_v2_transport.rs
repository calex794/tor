//! DROP-06b: isolated true PG18/MinIO PACK V1 -> SINGLE V2 transition.
//! The published edition may move without overwriting a historical free pin.
use super::{pg, BUCKET};
use aws_sdk_s3::Client;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use sha2::{Digest, Sha256};
use tor_contracts::reader_manifest::reader_blocks;
use tor_reading::repositories::free_s3_ref::PgFreeS3Ref;
use tor_storage::{
    repositories::free_chapter_s3::S3FreeChapterStore,
    services::free_chapter::{upload_and_verify, FreeChapterObject},
};
use tower::ServiceExt;

#[path = "../support/state02_pending.rs"]
mod state02_pending;

pub(super) async fn assert_no_script_open(
    url: &str,
    app: &Router,
    actor: i64,
    (chapter, version): (i64, i64),
    (session, digest_hex): (&str, &str),
) {
    pg(
        url,
        &format!(
            "INSERT INTO sessions(user_id,token_hash,expires_at)
             VALUES({actor},decode('{digest_hex}','hex'),now()+interval '1 hour')"
        ),
    );
    let opened_version = || {
        pg(
            url,
            &format!(
                "SELECT version_id FROM reader_free_opened_editions
                 WHERE user_id={actor} AND chapter_id={chapter}"
            ),
        )
    };
    for (method, endpoint, prefetch, expected) in [
        ("GET", "free-pack-source", false, StatusCode::OK),
        ("GET", "free-source", true, StatusCode::FORBIDDEN),
        ("HEAD", "free-source", false, StatusCode::OK),
        ("GET", "free-source", false, StatusCode::OK),
    ] {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("/api/v1/chapters/{chapter}/{endpoint}"))
            .header("cookie", format!("tor-dev-session={session}"));
        if prefetch {
            request = request.header("sec-purpose", "prefetch");
        }
        let response = app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{method} {endpoint}");
        if (method, endpoint, prefetch) == ("GET", "free-source", false) {
            assert_eq!(opened_version(), version.to_string());
        } else {
            assert!(
                opened_version().is_empty(),
                "{method} {endpoint} recorded a premature open"
            );
        }
    }
    let sql = |statement: &str| pg(url, statement);
    let book: i64 = sql(&format!("SELECT book_id FROM chapters WHERE id={chapter}"))
        .parse()
        .unwrap();
    let revision = state02_pending::enter(sql, book);
    for endpoint in ["free-source-plan", "free-pack-source", "free-source"] {
        let uri = format!("/api/v1/chapters/{chapter}/{endpoint}");
        let denied = app
            .clone()
            .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::NOT_FOUND);
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(&uri)
                    .header("cookie", format!("tor-dev-session={session}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{endpoint}");
        let bytes = to_bytes(response.into_body(), 200_001).await.unwrap();
        if endpoint == "free-source-plan" {
            let plan: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(plan["transport"], "gateway");
            assert_eq!(plan["version_id"], version.to_string());
            assert!(plan.get("url").is_none());
        } else {
            assert_eq!(
                hex::encode(Sha256::digest(&bytes)),
                sql(&format!(
                    "SELECT encode(content_sha256,'hex') FROM chapter_versions WHERE id={version}"
                ))
            );
        }
    }
    state02_pending::withdraw(sql, book, revision);
}

pub(super) async fn assert_cross_transport_v1_v2(
    url: &str,
    client: &Client,
    app: &Router,
    c: &PgFreeS3Ref,
    edition: (i64, i64, &str),
    reader: (&str, &[u8; 32]),
) {
    let (chapter_id, version_id, old_body) = edition;
    let (session, session_digest) = reader;
    // DROP-06b: V1 is pinned inside the immutable PACK. A legitimate
    // independently verified SINGLE V2 becomes the publication pointer.
    // The default reader must select V2; the saved reader must still select
    // the original V1 PACK, without manufacturing a SINGLE for old bytes.
    // Author-editing PACK-direct is a separate cutover precondition: this
    // isolated test only sets up a fully verified B/S349 publication switch.
    let v2_body = format!("{}\n\nV2_ONLY_MARKER", old_body);
    let v2_hash: [u8; 32] = Sha256::digest(v2_body.as_bytes()).into();
    let v2_hash_hex = hex::encode(v2_hash);
    let v2_id: i64 = pg(
        url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,content_sha256)
             VALUES({},2,decode('{v2_hash_hex}','hex')) RETURNING id",
            chapter_id
        ),
    )
    .parse()
    .unwrap();
    let blocks = reader_blocks(&v2_body);
    let lengths: Vec<i32> = blocks
        .iter()
        .map(|block| i32::try_from(block.encode_utf16().count()).unwrap())
        .collect();
    let (last_index, last_offset) = blocks
        .iter()
        .rposition(|block| !block.trim().is_empty())
        .map_or((0, 0), |index| {
            (i32::try_from(index + 1).unwrap(), lengths[index])
        });
    let lengths_sql = lengths
        .iter()
        .map(i32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    pg(
        url,
        &format!(
            "INSERT INTO chapter_version_content_shapes
              (chapter_id,version_id,content_sha256,block_utf16_lengths,
               last_readable_block_index,last_readable_char_offset)
             VALUES({},{v2_id},decode('{v2_hash_hex}','hex'),
                    ARRAY[{lengths_sql}]::integer[],{last_index},{last_offset})",
            chapter_id
        ),
    );
    let v2_object = FreeChapterObject::for_markdown(chapter_id, v2_id, &v2_body).unwrap();
    let single_store = S3FreeChapterStore::new((*client).clone(), BUCKET.into()).unwrap();
    upload_and_verify(&single_store, &v2_object, &v2_body)
        .await
        .unwrap();
    pg(
        url,
        &format!(
            "INSERT INTO free_chapter_storage_objects
              (chapter_id,version_id,bucket,object_key,sha256,size_bytes)
             VALUES({},{v2_id},'{BUCKET}','{}',
                    decode('{v2_hash_hex}','hex'),{})",
            chapter_id,
            v2_object.key(),
            v2_body.len()
        ),
    );
    pg(
        url,
        &format!(
            "UPDATE chapter_publications SET version_id={v2_id} WHERE chapter_id={}",
            chapter_id
        ),
    );

    let current_plan = (*app)
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/chapters/{}/free-source-plan", chapter_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(current_plan.status(), StatusCode::OK);
    let current_json: serde_json::Value =
        serde_json::from_slice(&to_bytes(current_plan.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(current_json["transport"], "signed-single");
    assert_eq!(current_json["version_id"], v2_id.to_string());
    assert_eq!(current_json["sha256"], v2_hash_hex);
    assert_eq!(current_json["size_bytes"], v2_body.len() as u64);
    assert!(
        c.for_active_pack_session(chapter_id, None)
            .await
            .unwrap()
            .is_none(),
        "the publication pointer must not silently select old PACK V1"
    );
    let current_no_js = (*app)
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/chapters/{}/free-source", chapter_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(current_no_js.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        current_no_js.headers()["location"].to_str().unwrap(),
        format!("/api/v1/chapters/{}/free-grant?format=source", chapter_id)
    );

    let saved_uri = format!(
        "/api/v1/chapters/{}/free-source?mode=saved&version_id={}",
        chapter_id, version_id
    );
    let old_after_v2 = (*app)
        .clone()
        .oneshot(
            Request::builder()
                .uri(&saved_uri)
                .header("cookie", format!("tor-dev-session={session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(old_after_v2.status(), StatusCode::OK);
    assert_eq!(
        old_after_v2.headers()["x-tor-free-version-id"],
        version_id.to_string()
    );
    let old_bytes = to_bytes(old_after_v2.into_body(), 200_001).await.unwrap();
    assert_eq!(old_bytes.as_ref(), old_body.as_bytes());
    assert!(!String::from_utf8_lossy(&old_bytes).contains("V2_ONLY_MARKER"));
    assert!(
        c.for_saved_active_pack_session(chapter_id, version_id, Some(session_digest))
            .await
            .unwrap()
            .is_some(),
        "a new SINGLE V2 publication cannot revoke a reader's pinned PACK V1"
    );
}
