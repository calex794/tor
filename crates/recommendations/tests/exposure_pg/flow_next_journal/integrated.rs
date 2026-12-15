//! Test-only integration of actual wire, authenticated witness and logged journal.
//! Deliberately organic-only: editorial admission requires the web owner's guard.
use super::super::{wire_model, witness_model};
use super::*;
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256};
use witness_model::{Key, Keyring, Tag, Witness};

// Reuse the installed actor discovery predicate; the sibling constant in this
// source is for recommendation selection, not observation admission.
#[allow(dead_code)]
#[path = "../../../src/repositories/feedback/discovery.rs"]
mod discovery;

const PAGE_LIMIT: i64 = 4;
const PENDING_LIMIT: i64 = 2;

async fn install_signed(owner: &mut PgConnection) {
    for statement in [
        "CREATE TABLE fn_witness (
           page bigint PRIMARY KEY REFERENCES fn_page(id),
           digest bytea UNIQUE NOT NULL CHECK(octet_length(digest)=32),
           nonce bytea NOT NULL CHECK(octet_length(nonce)=32),
           key_id bigint NOT NULL CHECK(key_id>0),
           manifest bytea NOT NULL CHECK(octet_length(manifest) BETWEEN 11 AND 3202)
         )",
        "CREATE TABLE fn_capacity (singleton boolean PRIMARY KEY CHECK(singleton))",
        "INSERT INTO fn_capacity VALUES(true)",
        "GRANT SELECT,INSERT,UPDATE ON fn_witness,fn_capacity TO tor_app",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut *owner)
            .await
            .unwrap();
    }
}

async fn app(schema: &str) -> PgConnection {
    let mut conn = recovery::app(schema).await;
    // Private experimental relations first, real read-only policy sources second.
    sqlx::query("SELECT set_config('search_path',$1,false)")
        .bind(format!("{schema},public"))
        .execute(&mut conn)
        .await
        .unwrap();
    conn
}

async fn clock(tx: &mut Transaction<'_, Postgres>) -> i64 {
    sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())*1000)::bigint")
        .fetch_one(&mut **tx)
        .await
        .unwrap()
}

// Count under a serialized admission lock for a tiny experiment. Production
// needs a measured counter/reservation protocol instead of repeated COUNTs.
async fn capacity(tx: &mut Transaction<'_, Postgres>, pending: bool) -> bool {
    sqlx::query("SELECT singleton FROM fn_capacity FOR UPDATE")
        .execute(&mut **tx)
        .await
        .unwrap();
    let (sql, cap) = if pending {
        (
            "SELECT count(*) FROM fn_batch b JOIN fn_witness w ON w.page=b.page WHERE NOT b.applied",
            PENDING_LIMIT,
        )
    } else {
        ("SELECT count(*) FROM fn_witness", PAGE_LIMIT)
    };
    let used: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .fetch_one(&mut **tx)
        .await
        .unwrap();
    used < cap
}

async fn issue_signed(
    conn: &mut PgConnection,
    keys: &Keyring,
    page: i64,
    ids: &[i64],
    historical_age_ms: i64,
) -> Option<Tag> {
    let mut tx = conn.begin().await.unwrap();
    if !capacity(&mut tx, false).await {
        tx.rollback().await.unwrap();
        return None;
    }
    let eligible: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM unnest($1::bigint[]) AS x(book_id)
         WHERE EXISTS(SELECT 1 FROM rec_materializable_books b WHERE b.id=x.book_id)",
    )
    .bind(ids)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(eligible, i64::try_from(ids.len()).unwrap());
    let issued = clock(&mut tx).await - historical_age_ms;
    let mut nonce = [0; 32];
    OsRng.try_fill_bytes(&mut nonce).unwrap();
    let (tag, row) = keys
        .issue(nonce, issued, witness_model::organic(ids))
        .unwrap();
    sqlx::query(
        "INSERT INTO fn_page(id,cards,issued_at,expires_at)
         SELECT $1,$2,t,t+interval '15 minutes'
         FROM (SELECT timestamptz 'epoch'+$3::bigint*interval '1 millisecond' AS t) s",
    )
    .bind(page)
    .bind(i16::try_from(ids.len()).unwrap())
    .bind(issued)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO fn_count(page,slot) SELECT $1,s FROM generate_series(0,$2) s")
        .bind(page)
        .bind(i32::try_from(ids.len()).unwrap() - 1)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO fn_witness(page,digest,nonce,key_id,manifest) VALUES($1,$2,$3,$4,$5)")
        .bind(page)
        .bind(row.digest.as_slice())
        .bind(row.nonce.as_slice())
        .bind(i64::from(row.key_id))
        .bind(&row.manifest)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    Some(tag)
}

fn organic_ids(manifest: &[u8], count: u8) -> Option<Vec<i64>> {
    let n = usize::from(count);
    if manifest.len() != 2 + 9 * n {
        return None;
    }
    manifest[2..]
        .as_chunks::<9>()
        .0
        .iter()
        .map(|item| {
            if item[8] > 4 {
                return None;
            }
            Some(i64::from_be_bytes(item[..8].try_into().ok()?))
        })
        .collect()
}

async fn allowed(tx: &mut Transaction<'_, Postgres>, ids: &[i64], actor: Option<i64>) -> u128 {
    let sql = format!(
        "{} SELECT x.ord FROM unnest($2::bigint[]) WITH ORDINALITY AS x(book_id,ord)
         JOIN rec_actor_books b ON b.id=x.book_id
         WHERE NOT EXISTS(SELECT 1 FROM rec_book_preferences p WHERE p.user_id=$1
           AND p.book_id=b.id AND p.hidden AND p.expires_at>now())",
        discovery::ACTOR_DISCOVERY_CTE
    );
    let ordinals: Vec<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(actor)
        .bind(ids)
        .fetch_all(&mut **tx)
        .await
        .unwrap();
    ordinals.into_iter().fold(0, |mask, i| {
        mask | (1_u128 << u32::try_from(i - 1).unwrap())
    })
}

type StoredWitness = (i64, i16, i64, i64, bool, i64, Vec<u8>, Vec<u8>);

async fn append_wire(
    conn: &mut PgConnection,
    keys: &Keyring,
    bytes: &[u8],
    actor: Option<i64>,
) -> Ack {
    if bytes.len() > 596 {
        return Ack::Invalid;
    }
    let Some(tag) = bytes.get(4..36) else {
        return Ack::Invalid;
    };
    let digest: Tag = Sha256::digest(tag).into();
    let mut tx = conn.begin().await.unwrap();
    let stored: Option<StoredWitness> = sqlx::query_as(
        "SELECT p.id,p.cards,(extract(epoch FROM p.issued_at)*1000)::bigint,
           (extract(epoch FROM p.expires_at)*1000)::bigint,p.closed,w.key_id,w.nonce,w.manifest
         FROM fn_witness w JOIN fn_page p ON p.id=w.page WHERE w.digest=$1 FOR UPDATE OF p",
    )
    .bind(digest.as_slice())
    .fetch_optional(&mut *tx)
    .await
    .unwrap();
    let Some((page, cards, issued, expires, closed, key, nonce, manifest)) = stored else {
        tx.rollback().await.unwrap();
        return Ack::Missing;
    };
    let row = Witness {
        key_id: u32::try_from(key).unwrap(),
        nonce: nonce.try_into().unwrap(),
        issued_ms: issued,
        expires_ms: expires,
        manifest,
        digest,
    };
    // Authenticate immutable fields even for an old receipt. No new admission
    // after TTL; an existing receipt may be retrieved during retention grace.
    let Some(count) = keys.verify(tag, &row, issued) else {
        tx.rollback().await.unwrap();
        return Ack::Invalid;
    };
    if i16::from(count) != cards {
        tx.rollback().await.unwrap();
        return Ack::Invalid;
    }
    let Some((sequence, slots)) = wire_model::decode(bytes, count) else {
        tx.rollback().await.unwrap();
        return Ack::Invalid;
    };
    let Some(ids) = organic_ids(&row.manifest, count) else {
        tx.rollback().await.unwrap();
        return Ack::Invalid;
    };
    let batch = i64::from(sequence);
    // Persist only the digest of the canonical full request, not the bearer tag.
    let request: Tag = Sha256::digest(bytes).into();
    let old: Option<(Vec<u8>, String, String, String)> = sqlx::query_as(
        "SELECT request,rendered::text,viewed::text,clicked::text
         FROM fn_batch WHERE page=$1 AND batch=$2",
    )
    .bind(page)
    .bind(batch)
    .fetch_optional(&mut *tx)
    .await
    .unwrap();
    if let Some((old, rendered, viewed, clicked)) = old {
        tx.commit().await.unwrap();
        return if old == request {
            Ack::Existing([parse(&rendered), parse(&viewed), parse(&clicked)])
        } else {
            Ack::Conflict
        };
    }
    if closed || !(issued..expires).contains(&clock(&mut tx).await) {
        tx.rollback().await.unwrap();
        return Ack::Expired;
    }
    if !capacity(&mut tx, true).await {
        tx.rollback().await.unwrap();
        return Ack::Capacity;
    }
    let mut masks = [0_u128; 3];
    for (i, flags) in slots.iter().enumerate() {
        for (kind, flag) in flags.iter().enumerate() {
            if *flag {
                masks[kind] |= 1_u128 << i;
            }
        }
    }
    let authority = allowed(&mut tx, &ids, actor).await;
    let mut accepted = masks.map(|mask| mask & authority);
    if clock(&mut tx).await - issued < 1000 {
        accepted[1] = 0;
    }
    let inserted = sqlx::query(
        "WITH stamp AS MATERIALIZED (SELECT clock_timestamp() AS ts)
         INSERT INTO fn_batch(page,batch,request,rendered,viewed,clicked,accepted_at)
         SELECT p.id,$2,$3,$4::text::bit(128),$5::text::bit(128),$6::text::bit(128),s.ts
         FROM fn_page p CROSS JOIN stamp s WHERE p.id=$1 AND NOT p.closed
           AND s.ts>=p.issued_at AND s.ts<p.expires_at",
    )
    .bind(page)
    .bind(batch)
    .bind(request.as_slice())
    .bind(wire(accepted[0]))
    .bind(wire(accepted[1]))
    .bind(wire(accepted[2]))
    .execute(&mut *tx)
    .await
    .unwrap();
    if inserted.rows_affected() != 1 {
        tx.rollback().await.unwrap();
        return Ack::Expired;
    }
    tx.commit().await.unwrap();
    Ack::Stored(accepted)
}

fn frame(tag: Tag) -> Vec<u8> {
    let source = include_str!("../../../../../tests/load/flow_next_wire/vector.hex").trim();
    let mut bytes: Vec<u8> = (0..source.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&source[i..i + 2], 16).unwrap())
        .collect();
    bytes[4..36].copy_from_slice(&tag);
    bytes
}

pub(super) async fn compare(f: &Fixture, owner: &mut PgConnection, schema: &str) {
    install_signed(owner).await;
    retention::install(owner).await;
    let old = Key {
        id: 7,
        bytes: [7; 32],
    };
    let keys = Keyring {
        active: old,
        previous: None,
    };
    let rotated = Keyring {
        active: Key {
            id: 8,
            bytes: [8; 32],
        },
        previous: Some(old),
    };
    let mut writer = app(schema).await;
    let mut ids = vec![f.books[0]; 65];
    ids[64] = f.books[1];
    let tag = issue_signed(&mut writer, &keys, 1000, &ids, 2000)
        .await
        .unwrap();
    let mut request = frame(tag);
    let hold = "UPDATE public.books SET admin_hold=$2 WHERE id=$1";
    sqlx::query(hold)
        .bind(ids[64])
        .bind(true)
        .execute(&f.pool)
        .await
        .unwrap();
    let first = [1, 0, 1 << 7];
    assert_eq!(
        append_wire(&mut writer, &keys, &request, None).await,
        Ack::Stored(first)
    );
    writer.close().await.unwrap();
    // Lost ACK; live rights changed. The original committed disposition wins.
    sqlx::query(hold)
        .bind(ids[64])
        .bind(false)
        .execute(&f.pool)
        .await
        .unwrap();
    let mut writer = app(schema).await;
    assert_eq!(
        append_wire(&mut writer, &rotated, &request, None).await,
        Ack::Existing(first)
    );
    let mut changed = request.clone();
    changed[64] ^= 1;
    assert_eq!(
        append_wire(&mut writer, &rotated, &changed, None).await,
        Ack::Conflict
    );
    request[2] = 18;
    let high = 1_u128 << 64;
    let accepted = [1 | high, high, 1 << 7];
    assert_eq!(
        append_wire(&mut writer, &rotated, &request, None).await,
        Ack::Stored(accepted)
    );
    request[2] = 19;
    assert_eq!(
        append_wire(&mut writer, &rotated, &request, None).await,
        Ack::Capacity
    );
    let mut tx = writer.begin().await.unwrap();
    assert_eq!(project_many(&mut tx, 1000, 8).await, 2);
    tx.rollback().await.unwrap();
    assert_eq!(counts(&mut writer, 1000).await, (65, 0, 0, 0, 0));
    let mut tx = writer.begin().await.unwrap();
    assert_eq!(project_many(&mut tx, 1000, 8).await, 2);
    tx.commit().await.unwrap();
    assert_eq!(
        append_wire(&mut writer, &rotated, &request, None).await,
        Ack::Stored(accepted)
    );
    let mut tx = writer.begin().await.unwrap();
    assert!(project(&mut tx, 1000).await);
    tx.commit().await.unwrap();
    assert_eq!(counts(&mut writer, 1000).await, (65, 3, 1, 1, 0));
    let mut forged = request.clone();
    forged[4] ^= 1;
    assert_eq!(
        append_wire(&mut writer, &rotated, &forged, None).await,
        Ack::Missing
    );
    assert_eq!(
        append_wire(&mut writer, &rotated, &request[..66], None).await,
        Ack::Invalid
    );

    for page in [1001, 1002] {
        assert!(issue_signed(&mut writer, &rotated, page, &ids, 2000)
            .await
            .is_some());
    }
    let expired = issue_signed(&mut writer, &rotated, 1003, &ids, 960_000)
        .await
        .unwrap();
    assert_eq!(
        append_wire(&mut writer, &rotated, &frame(expired), None).await,
        Ack::Expired
    );
    assert!(issue_signed(&mut writer, &rotated, 1004, &ids, 2000)
        .await
        .is_none());
    assert!(close_expired(&mut writer, 1003).await);
    let mut tx = writer.begin().await.unwrap();
    assert_eq!(retention::reap(&mut tx, 1).await, vec![1003]);
    tx.commit().await.unwrap();
    assert!(issue_signed(&mut writer, &rotated, 1004, &ids, 2000)
        .await
        .is_some());
    writer.close().await.unwrap();
    evidence("FLOW_NEXT_INTEGRATED_OK signed=true exact_wire=true live_hold=true retry=true rollback=true pending_cap=2 page_cap=4 capacity_reclaimed=true");
}
