//! E-07 / S009 disposable PG acceptance. No production DB access.
#![forbid(unsafe_code)]
use sqlx::{PgPool, Row};
use std::time::{SystemTime, UNIX_EPOCH};
use tor_social::repositories::book_collections::{CollectionError, PgBookCollections};

async fn fixture() -> (PgPool, i64, i64, i64, i64, i64) {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PG");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut users = Vec::new();
    for i in 0..2 {
        let user: i64 = sqlx::query_scalar(
            "INSERT INTO users(email_normalized,display_name,password_hash)
             VALUES($1,$2,'$argon2id$fixture') RETURNING id",
        )
        .bind(format!("e07-{stamp}-{i}@example.invalid"))
        .bind(format!("E07User{stamp}{i}"))
        .fetch_one(&pool)
        .await
        .unwrap();
        users.push(user);
    }
    let mut books = Vec::new();
    for (i, visibility, level) in [
        (0, "public", "basic"),
        (1, "draft", "basic"),
        (2, "public", "adult"),
    ] {
        let book:i64=sqlx::query_scalar(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
             VALUES($1,'ru',$2,$3,$4,$5) RETURNING id"
        ).bind(format!("ci:e07:{stamp}:{i}"))
            .bind(format!("E07 Book {i}"))
            .bind(visibility).bind(level).bind(users[0])
            .fetch_one(&pool).await.unwrap();
        books.push(book);
    }
    (pool, users[0], users[1], books[0], books[1], books[2])
}
fn key(n: u64) -> String {
    format!("{n:043}")
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn e_07_private_collection_owner_cas_and_public_projection() {
    let (pool, owner, other, public_book, draft_book, adult_book) = fixture().await;
    let collections = PgBookCollections::new(pool.clone());
    let idempotency = key(u64::try_from(public_book).unwrap());
    let private = collections
        .create(owner, "My shelf", "private", &idempotency)
        .await
        .unwrap();
    assert_eq!(private.revision, 1);
    assert_eq!(
        collections
            .create(owner, "My shelf", "private", &idempotency)
            .await
            .unwrap()
            .id,
        private.id
    );
    assert_eq!(
        collections
            .create(owner, "Different", "private", &idempotency)
            .await,
        Err(CollectionError::Conflict)
    );
    assert_eq!(
        collections.detail(None, private.id).await.err(),
        Some(CollectionError::NotFound)
    );
    assert_eq!(
        collections.detail(Some(other), private.id).await.err(),
        Some(CollectionError::NotFound)
    );
    assert_eq!(
        collections
            .list(Some(owner))
            .await
            .unwrap()
            .iter()
            .filter(|c| c.id == private.id)
            .count(),
        1
    );
    assert!(collections
        .list(Some(other))
        .await
        .unwrap()
        .iter()
        .all(|c| c.id != private.id));
    assert_eq!(
        collections
            .update_metadata_if_current(other, private.id, 1, "Hi", "public")
            .await,
        Err(CollectionError::NotFound)
    );
    assert_eq!(
        collections.add_book(owner, private.id, 1, draft_book).await,
        Err(CollectionError::NotFound)
    );
    assert_eq!(
        collections.add_book(owner, private.id, 1, adult_book).await,
        Err(CollectionError::NotFound)
    );
    let choices = collections
        .find_addable_books(owner, private.id, "E07 Book 0")
        .await
        .unwrap();
    assert!(choices.iter().any(|b| b.id == public_book));
    assert!(collections
        .find_addable_books(other, private.id, "E07 Book 0")
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        collections.find_addable_books(owner, private.id, "X").await,
        Err(CollectionError::Invalid)
    );
    let revision = collections
        .add_book(owner, private.id, 1, public_book)
        .await
        .unwrap();
    assert_eq!(revision, 2);
    assert!(!collections
        .find_addable_books(owner, private.id, "E07 Book 0")
        .await
        .unwrap()
        .iter()
        .any(|b| b.id == public_book));
    assert_eq!(
        collections
            .add_book(owner, private.id, 1, public_book)
            .await,
        Err(CollectionError::Conflict)
    );
    let detail = collections.detail(Some(owner), private.id).await.unwrap();
    assert!(detail.viewer_is_owner);
    assert_eq!(detail.books.len(), 1);
    assert_eq!(detail.books[0].id, public_book);
    assert_eq!(
        collections
            .update_metadata_if_current(owner, private.id, 1, "Old", "public")
            .await,
        Err(CollectionError::Conflict)
    );
    assert_eq!(
        collections
            .update_metadata_if_current(owner, private.id, 2, "Public shelf", "public")
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        collections
            .detail(None, private.id)
            .await
            .unwrap()
            .books
            .len(),
        1
    );
    sqlx::query("UPDATE books SET visibility='draft' WHERE id=$1")
        .bind(public_book)
        .execute(&pool)
        .await
        .unwrap();
    assert!(collections
        .detail(None, private.id)
        .await
        .unwrap()
        .books
        .is_empty());
    assert_eq!(
        collections
            .delete_owned_collection(other, private.id, 3)
            .await,
        Err(CollectionError::NotFound)
    );
    collections
        .delete_owned_collection(owner, private.id, 3)
        .await
        .unwrap();
    assert_eq!(
        collections.detail(Some(owner), private.id).await.err(),
        Some(CollectionError::NotFound)
    );
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn e_07_racing_owner_mutations_have_one_winner_and_no_entitlements() {
    let (pool, owner, _other, public_book, _draft, _adult) = fixture().await;
    let service = PgBookCollections::new(pool.clone());
    let key = key(u64::try_from(owner).unwrap());
    let col = service
        .create(owner, "Racing", "public", &key)
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        service.add_book(owner, col.id, 1, public_book),
        service.add_book(owner, col.id, 1, public_book)
    );
    assert_eq!([a, b].iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        [a, b]
            .iter()
            .filter(|r| **r == Err(CollectionError::Conflict))
            .count(),
        1
    );
    assert_eq!(service.detail(None, col.id).await.unwrap().books.len(), 1);
    let row = sqlx::query("SELECT revision FROM social_book_collections WHERE id=$1")
        .bind(col.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row.try_get::<i64, _>("revision").unwrap(), 2);
    // This social write must not mint direct or Layer reading rights.
    let has_purchase: i64 =
        sqlx::query_scalar("SELECT count(*) FROM library_purchased_chapters WHERE user_id=$1")
            .bind(owner)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(has_purchase, 0);
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn e_07_rejects_invalid_or_missing_ownership_without_writes() {
    let (pool, owner, other, book, _, _) = fixture().await;
    let service = PgBookCollections::new(pool);
    assert_eq!(
        service.create(owner, "  ", "private", &key(7)).await,
        Err(CollectionError::Invalid)
    );
    assert_eq!(
        service.create(owner, "Good", "hidden", &key(8)).await,
        Err(CollectionError::Invalid)
    );
    assert_eq!(
        service.create(owner, "Good", "private", "bad").await,
        Err(CollectionError::Invalid)
    );
    let col = service
        .create(owner, "Good", "private", &key(9))
        .await
        .unwrap();
    assert_eq!(
        service.add_book(other, col.id, 1, book).await,
        Err(CollectionError::NotFound)
    );
    assert_eq!(
        service
            .update_metadata_if_current(owner, col.id, 0, "X", "public")
            .await,
        Err(CollectionError::Invalid)
    );
    assert_eq!(
        service.remove_book_if_current(other, col.id, 1, book).await,
        Err(CollectionError::NotFound)
    );
    assert_eq!(
        service.detail(None, col.id).await.err(),
        Some(CollectionError::NotFound)
    );
}

#[path = "book_collections_pg/feedback.rs"]
mod feedback;

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn book_page_collection_projection_and_atomic_creation() {
    let (pool, owner, other, public_book, draft_book, adult_book) = fixture().await;
    let collections = PgBookCollections::new(pool.clone());
    let private = collections
        .create_for_book(owner, "Private preview", "private", &key(101), public_book)
        .await
        .unwrap();
    let public = collections
        .create_for_book(other, "Public preview", "public", &key(102), public_book)
        .await
        .unwrap();
    assert_eq!(public.revision, 2);
    assert_eq!(
        collections
            .create_for_book(other, "Public preview", "public", &key(102), public_book)
            .await
            .unwrap(),
        public
    );
    let rows = collections
        .public_containing_book(public_book, None, None)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, public.id);
    assert_eq!(rows[0].visible_books, Some(1));
    assert_eq!(rows[0].cover_book_ids, vec![public_book]);
    assert!(collections
        .public_containing_book(public_book, Some(public.id), None)
        .await
        .unwrap()
        .is_empty());
    assert!(collections
        .own_addable_collections(owner, public_book, None)
        .await
        .unwrap()
        .is_empty());

    let empty = collections
        .create(owner, "Addable", "private", &key(103))
        .await
        .unwrap();
    let choices = collections
        .own_addable_collections(owner, public_book, None)
        .await
        .unwrap();
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].id, empty.id);
    assert_ne!(choices[0].id, private.id);
    assert!(collections
        .own_addable_collections(other, public_book, None)
        .await
        .unwrap()
        .is_empty());
    for denied in [draft_book, adult_book] {
        assert_eq!(
            collections
                .create_for_book(owner, "Denied", "public", &key(104), denied)
                .await,
            Err(CollectionError::NotFound)
        );
        assert!(collections
            .public_containing_book(denied, None, None)
            .await
            .unwrap()
            .is_empty());
        assert!(collections
            .own_addable_collections(owner, denied, None)
            .await
            .unwrap()
            .is_empty());
    }
    let leaked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM social_book_collections WHERE owner_user_id=$1 AND request_key=$2",
    )
    .bind(owner)
    .bind(key(104))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(leaked, 0, "invalid initial book must roll back creation");

    collections
        .update_metadata_if_current(other, public.id, 2, "Private now", "private")
        .await
        .unwrap();
    assert!(collections
        .public_containing_book(public_book, None, None)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn book_page_collection_previews_obey_current_age_rights() {
    let (pool, owner, other, basic, _, adult) = fixture().await;
    let service = PgBookCollections::new(pool.clone());
    let pro: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
         VALUES($1,'ru','E07 Pro Preview','public','pro_adult',$2) RETURNING id",
    )
    .bind(format!("ci:e07:preview:pro:{owner}"))
    .bind(owner)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        service
            .create_for_book(owner, "Restricted", "public", &key(111), adult)
            .await,
        Err(CollectionError::NotFound)
    );
    sqlx::query("UPDATE users SET adult_enabled=TRUE WHERE id=$1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    let collection = service
        .create_for_book(owner, "Mixed shelf", "public", &key(112), adult)
        .await
        .unwrap();
    let rev = service
        .add_book(owner, collection.id, collection.revision, basic)
        .await
        .unwrap();
    assert_eq!(
        service.add_book(owner, collection.id, rev, pro).await,
        Err(CollectionError::NotFound)
    );
    for user in [owner, other] {
        sqlx::query(
            "INSERT INTO user_level_grants(user_id,level,source,is_active)
             VALUES($1,'pro_adult','moderation',TRUE)",
        )
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    }
    service
        .add_book(owner, collection.id, rev, pro)
        .await
        .unwrap();
    for (viewer, expected) in [(None, 1), (Some(other), 2), (Some(owner), 3)] {
        let rows = service
            .public_containing_book(basic, None, viewer)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].visible_books, Some(expected));
        if viewer != Some(owner) {
            assert!(!rows[0].cover_book_ids.contains(&adult));
        }
        if viewer.is_none() {
            assert_eq!(rows[0].cover_book_ids, vec![basic]);
        }
    }
    assert!(service
        .visible_book_title(adult, Some(other))
        .await
        .unwrap()
        .is_none());
    assert!(service
        .public_containing_book(adult, None, Some(other))
        .await
        .unwrap()
        .is_empty());
    assert!(service
        .visible_book_title(pro, Some(other))
        .await
        .unwrap()
        .is_some());
    sqlx::query(
        "UPDATE user_level_grants SET is_active=FALSE WHERE user_id=$1 AND level='pro_adult'",
    )
    .bind(other)
    .execute(&pool)
    .await
    .unwrap();
    let rows = service
        .public_containing_book(basic, None, Some(other))
        .await
        .unwrap();
    assert_eq!(rows[0].visible_books, Some(1));
    assert_eq!(rows[0].cover_book_ids, vec![basic]);
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn e_07_collection_age_grants_are_independent_and_revocable() {
    let (pool, owner, other, basic, draft, adult) = fixture().await;
    let service = PgBookCollections::new(pool.clone());
    let pro: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
         VALUES($1,'ru','E07 Pro Book','public','pro_adult',$2) RETURNING id",
    )
    .bind(format!("ci:e07:pro:{owner}"))
    .bind(owner)
    .fetch_one(&pool)
    .await
    .unwrap();
    let col = service
        .create(owner, "Age shelf", "public", &key(42))
        .await
        .unwrap();
    assert_eq!(
        service.add_book(owner, col.id, 1, adult).await,
        Err(CollectionError::NotFound)
    );
    assert_eq!(
        service.add_book(owner, col.id, 1, pro).await,
        Err(CollectionError::NotFound)
    );
    assert_eq!(
        service.add_book(owner, col.id, 1, draft).await,
        Err(CollectionError::NotFound)
    );
    assert_eq!(service.add_book(owner, col.id, 1, basic).await.unwrap(), 2);
    sqlx::query("UPDATE users SET adult_enabled=TRUE WHERE id=$1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(service.add_book(owner, col.id, 2, adult).await.unwrap(), 3);
    assert_eq!(
        service.add_book(owner, col.id, 3, pro).await,
        Err(CollectionError::NotFound)
    );
    for user in [owner, other] {
        sqlx::query(
            "INSERT INTO user_level_grants(user_id,level,source,is_active)
             VALUES($1,'pro_adult','moderation',TRUE)",
        )
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    }
    assert!(service
        .find_addable_books(owner, col.id, "E07 Pro Book")
        .await
        .unwrap()
        .iter()
        .any(|b| b.id == pro));
    assert_eq!(service.add_book(owner, col.id, 3, pro).await.unwrap(), 4);
    let ids = |detail: tor_social::repositories::book_collections::CollectionDetail| {
        detail.books.into_iter().map(|b| b.id).collect::<Vec<_>>()
    };
    assert_eq!(
        ids(service.detail(None, col.id).await.unwrap()),
        vec![basic]
    );
    assert_eq!(
        ids(service.detail(Some(other), col.id).await.unwrap()),
        vec![basic, pro]
    );
    assert_eq!(
        ids(service.detail(Some(owner), col.id).await.unwrap()),
        vec![basic, adult, pro]
    );
    sqlx::query(
        "UPDATE user_level_grants SET is_active=FALSE WHERE user_id=$1 AND level='pro_adult'",
    )
    .bind(other)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        ids(service.detail(Some(other), col.id).await.unwrap()),
        vec![basic]
    );
    sqlx::query("UPDATE users SET adult_enabled=TRUE WHERE id=$1")
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        ids(service.detail(Some(other), col.id).await.unwrap()),
        vec![basic, adult]
    );
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn home_collection_counts_and_cover_ids_follow_live_session() {
    let (pool, owner, viewer, basic, draft, adult) = fixture().await;
    let service = PgBookCollections::new(pool.clone());
    let pro: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
         VALUES($1,'ru','Home Pro Preview','public','pro_adult',$2) RETURNING id",
    )
    .bind(format!("ci:e07:home:pro:{owner}"))
    .bind(owner)
    .fetch_one(&pool)
    .await
    .unwrap();
    let collection = service
        .create(owner, "Home mixed age fixture", "public", &key(121))
        .await
        .unwrap();
    // Include a legacy draft membership to verify the read projection rejects it.
    for book in [basic, draft, adult, pro] {
        sqlx::query(
            "INSERT INTO social_book_collection_items(collection_id,book_id) VALUES($1,$2)",
        )
        .bind(collection.id)
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    }
    let mut digest = [0_u8; 32];
    digest[..8].copy_from_slice(&owner.to_be_bytes());
    digest[8..16].copy_from_slice(&viewer.to_be_bytes());
    sqlx::query(
        "INSERT INTO sessions(user_id,token_hash,expires_at)
         VALUES($1,$2,now()+interval '1 hour')",
    )
    .bind(viewer)
    .bind(digest.as_slice())
    .execute(&pool)
    .await
    .unwrap();
    let check = |rows: Vec<tor_social::repositories::book_collections::CollectionHomePreview>,
                 expected: &[i64]| {
        let row = rows.iter().find(|row| row.id == collection.id).unwrap();
        assert_eq!(row.visible_count, i64::try_from(expected.len()).unwrap());
        let mut actual = row.book_ids.clone();
        actual.sort_unstable();
        let mut expected = expected.to_vec();
        expected.sort_unstable();
        assert_eq!(actual, expected);
    };
    check(service.home_previews(None).await.unwrap(), &[basic]);
    check(
        service.home_previews(Some(&digest)).await.unwrap(),
        &[basic],
    );
    sqlx::query("UPDATE users SET adult_enabled=TRUE WHERE id=$1")
        .bind(viewer)
        .execute(&pool)
        .await
        .unwrap();
    check(
        service.home_previews(Some(&digest)).await.unwrap(),
        &[basic, adult],
    );
    sqlx::query(
        "INSERT INTO user_level_grants(user_id,level,source,is_active)
         VALUES($1,'pro_adult','moderation',TRUE)",
    )
    .bind(viewer)
    .execute(&pool)
    .await
    .unwrap();
    check(
        service.home_previews(Some(&digest)).await.unwrap(),
        &[basic, adult, pro],
    );
    sqlx::query("UPDATE users SET adult_enabled=FALSE WHERE id=$1")
        .bind(viewer)
        .execute(&pool)
        .await
        .unwrap();
    check(
        service.home_previews(Some(&digest)).await.unwrap(),
        &[basic, pro],
    );
    sqlx::query("UPDATE books SET tags=ARRAY['e07-home-hidden'] WHERE id=$1")
        .bind(pro)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO rec_topic_preferences(user_id,revision,excluded_tags)
         VALUES($1,1,ARRAY['e07-home-hidden'])",
    )
    .bind(viewer)
    .execute(&pool)
    .await
    .unwrap();
    check(
        service.home_previews(Some(&digest)).await.unwrap(),
        &[basic],
    );
    sqlx::query("DELETE FROM rec_topic_preferences WHERE user_id=$1")
        .bind(viewer)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE token_hash=$1")
        .bind(digest.as_slice())
        .execute(&pool)
        .await
        .unwrap();
    check(
        service.home_previews(Some(&digest)).await.unwrap(),
        &[basic],
    );
}
