//! Real PG/MinIO proof for the inactive same-edition manual tariff command.
use super::*;
use tor_books::{
    repositories::paid_storage::{ManualTariffChange, TariffCandidate},
    services::authoring::AuthorError,
};
use tor_web::paid_author_publish::switch_verified_manual_tariff;

fn identity(url: &str, member: &EncryptedPackMember) -> (i64, i64) {
    let chapter = member.pinned.chapter_id.get();
    let book = scalar(
        url,
        &format!("SELECT book_id FROM chapters WHERE id={chapter}"),
    );
    let owner = scalar(
        url,
        &format!("SELECT owner_user_id FROM books WHERE id={book}"),
    );
    (book, owner)
}

pub(super) async fn single(url: &str, member: &EncryptedPackMember) -> TariffCandidate {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool().clone());
    let (book, owner) = identity(url, member);
    let load = || books.inspect_owned_tariff_candidate(owner, book, member.pinned);
    let before = load().await.unwrap().unwrap();
    assert_eq!(before.pinned, member.pinned);
    assert_eq!(before.price_amount, 0);
    assert_eq!(before.object_id, member.object.object_id);
    assert_eq!(before.ciphertext_sha256, member.object.sha256_ciphertext);
    assert_eq!(before.placement_generation, 4);
    assert!(before.pack_id.is_none());
    assert!(books
        .inspect_owned_tariff_candidate(owner + 1, book, member.pinned)
        .await
        .unwrap()
        .is_none());
    let stale = ChapterVersionRef {
        version_id: PositiveId::new(member.pinned.version_id.get() + 1).unwrap(),
        ..member.pinned
    };
    assert!(books
        .inspect_owned_tariff_candidate(owner, book, stale)
        .await
        .unwrap()
        .is_none());
    assert_eq!(load().await.unwrap().unwrap(), before);
    before
}

pub(super) async fn selected(
    url: &str,
    member: &EncryptedPackMember,
    pack_id: &ObjectId,
    mut single: TariffCandidate,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool().clone());
    let (book, owner) = identity(url, member);
    let load = || books.inspect_owned_tariff_candidate(owner, book, member.pinned);
    let selected = load().await.unwrap().unwrap();
    single.placement_generation = 5;
    single.pack_id = Some(pack_id.clone());
    assert_eq!(selected, single);

    // Raw SQL only in this disposable fixture. The future B writer still
    // needs live authority, G verification, CAS and transactional replay.
    let chapter = member.pinned.chapter_id.get();
    let mut paid = selected;
    paid.price_amount = 175;
    paid.chapter_revision += 1;
    let paid_key = generate_session_token();
    let paid_receipt = receipt_sql(book, owner, &paid, 0, &paid_key);
    denied(
        url,
        &paid_receipt,
        "tariff receipt requires exact current encrypted metadata",
    );
    let to_paid = format!(
        "UPDATE chapters SET access_level='paid',price_amount=175,edit_revision=edit_revision+1 WHERE id={chapter}"
    );
    pg(url, &format!("BEGIN; {to_paid}; {paid_receipt}; COMMIT;"));
    assert_eq!(load().await.unwrap().unwrap(), paid);
    denied(
        url,
        &paid_receipt,
        "duplicate key value violates unique constraint",
    );
    let mut free = paid.clone();
    free.price_amount = 0;
    free.chapter_revision += 1;
    let to_free = format!(
        "UPDATE chapters SET access_level='free',price_amount=0,edit_revision=edit_revision+1 WHERE id={chapter}"
    );
    // Reusing an old command for a new transition must roll back the update.
    let replay = receipt_sql(book, owner, &free, 175, &paid_key);
    denied(
        url,
        &format!("BEGIN; {to_free}; {replay}; COMMIT;"),
        "duplicate key value violates unique constraint",
    );
    assert_eq!(load().await.unwrap().unwrap(), paid);
    let mut wrong = free.clone();
    wrong.placement_generation += 1;
    let free_key = generate_session_token();
    let wrong = receipt_sql(book, owner, &wrong, 175, &free_key);
    denied(
        url,
        &format!("BEGIN; {to_free}; {wrong}; COMMIT;"),
        "tariff receipt requires exact current encrypted metadata",
    );
    assert_eq!(load().await.unwrap().unwrap(), paid);
    let free_receipt = receipt_sql(book, owner, &free, 175, &free_key);
    pg(url, &format!("BEGIN; {to_free}; {free_receipt}; COMMIT;"));
    assert_eq!(load().await.unwrap().unwrap(), free);
    check_receipts(url, &free, &paid_key, &free_key);
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}")
        ),
        1
    );
    println!("DROP_U_TARIFF_CANDIDATE_OK");
    println!("DROP_U_TARIFF_RECEIPT_OK");
}

fn receipt_sql(
    book: i64,
    owner: i64,
    current: &TariffCandidate,
    old_price: i64,
    key: &str,
) -> String {
    let chapter = current.pinned.chapter_id.get();
    let version = current.pinned.version_id.get();
    let object = current.object_id.as_str();
    let committed = current.chapter_revision;
    let expected = committed - 1;
    let price = current.price_amount;
    let plain = hex::encode(current.plaintext_sha256);
    let cipher = hex::encode(current.ciphertext_sha256);
    let bytes = current.ciphertext_bytes;
    let generation = current.placement_generation;
    let pack = current
        .pack_id
        .as_ref()
        .map_or_else(|| "NULL".to_owned(), |id| format!("'{}'", id.as_str()));
    format!(
        "INSERT INTO chapter_tariff_transition_receipts
          (book_id,owner_user_id,ownership_revision,chapter_id,version_id,object_id,
           expected_revision,committed_revision,old_price_amount,new_price_amount,
           plaintext_sha256,ciphertext_sha256,ciphertext_bytes,placement_generation,pack_id,command_key)
         VALUES({book},{owner},
            (SELECT COALESCE(MAX(id)+1,1) FROM book_owner_transfer_events WHERE book_id={book}),
            {chapter},{version},'{object}',{expected},{committed},{old_price},{price},
            decode('{plain}','hex'),decode('{cipher}','hex'),{bytes},{generation},{pack},'{key}')"
    )
}

fn check_receipts(url: &str, current: &TariffCandidate, paid_key: &str, free_key: &str) {
    let chapter = current.pinned.chapter_id.get();
    let version = current.pinned.version_id.get();
    let object = current.object_id.as_str();
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM chapter_tariff_transition_receipts
                 WHERE chapter_id={chapter} AND version_id={version} AND object_id='{object}'
                   AND ((command_key='{paid_key}' AND old_price_amount=0 AND new_price_amount=175)
                     OR (command_key='{free_key}' AND old_price_amount=175 AND new_price_amount=0))"
            )
        ),
        2
    );
    for sql in [
        format!("UPDATE chapter_tariff_transition_receipts SET new_price_amount=1 WHERE chapter_id={chapter}"),
        format!("DELETE FROM chapter_tariff_transition_receipts WHERE chapter_id={chapter}"),
    ] {
        denied(url, &sql, "immutable chapter tariff receipt");
    }
    // Runtime has no TRUNCATE privilege. Verify that defense first, and
    // independently require the enabled BEFORE TRUNCATE guard in the schema.
    denied(
        url,
        "TRUNCATE chapter_tariff_transition_receipts",
        "permission denied for table chapter_tariff_transition_receipts",
    );
    assert_eq!(
        scalar(
            url,
            "SELECT count(*) FROM pg_trigger
             WHERE tgrelid='chapter_tariff_transition_receipts'::regclass
               AND tgname='chapter_tariff_receipt_no_truncate'
               AND tgenabled IN ('O','A') AND tgtype=34
               AND tgfoid='reject_chapter_tariff_receipt_mutation()'::regprocedure"
        ),
        1
    );
}

/// Real selected G reads, followed by the inactive B transaction kernel.
pub(super) async fn atomic(
    url: &str,
    member: &EncryptedPackMember,
    source: &PgSelectedChapterSource<S3PrivateStore>,
    failed: &PgSelectedChapterSource<S3PrivateStore>,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool().clone());
    let (book, owner) = identity(url, member);
    let load = || books.inspect_owned_tariff_candidate(owner, book, member.pinned);
    let initial = load().await.unwrap().unwrap();
    let paid_key = generate_session_token();
    let free_key = generate_session_token();
    let command = ManualTariffChange {
        actor: owner,
        book,
        expected: &initial,
        new_price: 175,
        command_key: &paid_key,
    };
    assert!(books
        .commit_manual_tariff_after_verified_read(command, "wrong")
        .await
        .is_err());
    let mut stale = initial.clone();
    stale.placement_generation += 1;
    let stale_command = ManualTariffChange {
        expected: &stale,
        ..command
    };
    assert!(switch_verified_manual_tariff(&books, source, stale_command)
        .await
        .is_err());
    let outsider = ManualTariffChange {
        actor: owner + 1,
        ..command
    };
    assert!(switch_verified_manual_tariff(&books, source, outsider)
        .await
        .is_err());
    assert!(switch_verified_manual_tariff(&books, failed, command)
        .await
        .is_err());
    assert_eq!(load().await.unwrap().unwrap(), initial);
    let receipt = switch_verified_manual_tariff(&books, source, command)
        .await
        .unwrap();
    let paid = load().await.unwrap().unwrap();
    let mut expected = initial.clone();
    expected.price_amount = 175;
    expected.chapter_revision += 1;
    assert_eq!(paid, expected);
    let duplicate = ManualTariffChange {
        new_price: 200,
        ..command
    };
    assert!(switch_verified_manual_tariff(&books, failed, duplicate)
        .await
        .is_err());
    let opening = ManualTariffChange {
        expected: &paid,
        new_price: 0,
        command_key: &free_key,
        ..command
    };
    assert!(switch_verified_manual_tariff(&books, failed, opening)
        .await
        .is_err());
    assert_eq!(load().await.unwrap().unwrap(), paid);
    let second = switch_verified_manual_tariff(&books, source, opening)
        .await
        .unwrap();
    assert_ne!(receipt, second);
    expected.price_amount = 0;
    expected.chapter_revision += 1;
    assert_eq!(load().await.unwrap().unwrap(), expected);
    assert_eq!(
        switch_verified_manual_tariff(&books, failed, command)
            .await
            .unwrap(),
        receipt
    );
    assert_eq!(load().await.unwrap().unwrap(), expected);
    check_receipts(url, &expected, &paid_key, &free_key);
    let chapter = member.pinned.chapter_id.get();
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}")
        ),
        1
    );
    println!("DROP_U_MANUAL_TARIFF_CAS_OK");
    println!("DROP_U_VERIFIED_TARIFF_COMMAND_OK");
}

fn receipt_count(url: &str, member: &EncryptedPackMember) -> i64 {
    let chapter = member.pinned.chapter_id.get();
    scalar(
        url,
        &format!(
            "SELECT count(*) FROM chapter_tariff_transition_receipts WHERE chapter_id={chapter}"
        ),
    )
}

async fn race_close(
    books: &PgPaidStorage,
    source: &PgSelectedChapterSource<S3PrivateStore>,
    command: ManualTariffChange<'_>,
) {
    let other_key = generate_session_token();
    let other = ManualTariffChange {
        command_key: &other_key,
        ..command
    };
    let (left, right) = tokio::join!(
        switch_verified_manual_tariff(books, source, command),
        switch_verified_manual_tariff(books, source, other),
    );
    let (winner, loser, receipt) = match (left, right) {
        (Ok(id), Err(AuthorError::Conflict)) => (command, other, id),
        (Err(AuthorError::Conflict), Ok(id)) => (other, command, id),
        actual => panic!("expected exactly one committed transition: {actual:?}"),
    };
    assert_eq!(
        books.replay_manual_tariff(winner).await.unwrap(),
        Some(receipt)
    );
    assert_eq!(books.replay_manual_tariff(loser).await.unwrap(), None);
    assert_eq!(
        switch_verified_manual_tariff(books, source, loser).await,
        Err(AuthorError::Conflict)
    );
}

/// Two concurrent identical commands must converge on one receipt, while
/// competing command keys with one expected revision have exactly one winner.
/// Run against both selected PACK and explicitly restored SINGLE.
pub(super) async fn concurrent_switches(
    url: &str,
    member: &EncryptedPackMember,
    source: &PgSelectedChapterSource<S3PrivateStore>,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool().clone());
    let (book, owner) = identity(url, member);
    let load = || books.inspect_owned_tariff_candidate(owner, book, member.pinned);
    let before = load().await.unwrap().unwrap();
    assert_eq!(before.price_amount, 0);
    let count = receipt_count(url, member);
    let paid_key = generate_session_token();
    let command = ManualTariffChange {
        actor: owner,
        book,
        expected: &before,
        new_price: 175,
        command_key: &paid_key,
    };
    let (left, right) = tokio::join!(
        switch_verified_manual_tariff(&books, source, command),
        switch_verified_manual_tariff(&books, source, command),
    );
    assert_eq!(left.unwrap(), right.unwrap());
    let paid = load().await.unwrap().unwrap();
    let mut expected = before.clone();
    expected.price_amount = 175;
    expected.chapter_revision += 1;
    assert_eq!(paid, expected);
    assert_eq!(receipt_count(url, member), count + 1);
    let close_key = generate_session_token();
    race_close(
        &books,
        source,
        ManualTariffChange {
            expected: &paid,
            new_price: 0,
            command_key: &close_key,
            ..command
        },
    )
    .await;
    expected.price_amount = 0;
    expected.chapter_revision += 1;
    assert_eq!(load().await.unwrap().unwrap(), expected);
    assert_eq!(receipt_count(url, member), count + 2);
    let chapter = member.pinned.chapter_id.get();
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}")
        ),
        1
    );
}

/// Real Range read changes generation twice (PACK -> SINGLE -> PACK).
/// Even equal object/hash/range cannot authorize a stale tariff write.
pub(super) async fn reject_moving(
    url: &str,
    member: &EncryptedPackMember,
    source: &PgSelectedChapterSource<S3PrivateStore>,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool().clone());
    let (book, owner) = identity(url, member);
    let load = || books.inspect_owned_tariff_candidate(owner, book, member.pinned);
    let before = load().await.unwrap().unwrap();
    assert_eq!(before.price_amount, 0);
    assert!(before.pack_id.is_some());
    let count = receipt_count(url, member);
    let key = generate_session_token();
    let command = ManualTariffChange {
        actor: owner,
        book,
        expected: &before,
        new_price: 175,
        command_key: &key,
    };
    assert_eq!(
        switch_verified_manual_tariff(&books, source, command).await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(books.replay_manual_tariff(command).await.unwrap(), None);
    let mut after = before;
    after.placement_generation += 2;
    assert_eq!(load().await.unwrap().unwrap(), after);
    assert_eq!(receipt_count(url, member), count);
}
