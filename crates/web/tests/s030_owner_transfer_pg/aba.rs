use super::*;

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn s030_pg_stale_step_up_cannot_survive_owner_aba_cycle() {
    let url = database();
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool());
    let hash = hash_password(PASSWORD).unwrap();
    let unique = stamp();
    let first_name = format!("S030ABAFirst{unique}");
    let second_name = format!("S030ABASecond{unique}");
    let (first, first_session) = user(
        &accounts,
        &format!("s030-aba-first-{unique}@example.invalid"),
        &first_name,
        &hash,
    )
    .await;
    let second_session_of_first = generate_session_token();
    accounts
        .insert_session(
            first,
            &session_token_digest(&second_session_of_first),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let (second, second_session) = user(
        &accounts,
        &format!("s030-aba-second-{unique}@example.invalid"),
        &second_name,
        &hash,
    )
    .await;
    let book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:s030:{unique}:aba','ru','S030 ownership ABA','draft',{first},'basic')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    // Plan under A. The genuine transfer must fence both the execution
    // budget and the old occurrence without erasing their audit evidence.
    pg(
        &url,
        &format!(
            "INSERT INTO book_paid_opening_execution_caps
                 (book_id,policy_revision,enabled,remaining_openings) VALUES({book},1,true,3);
             INSERT INTO book_paid_free_opening_slots
                 (book_id,policy_revision,target_at,planned_chapters)
             VALUES({book},1,'2030-01-01 09:00:00+00',2);
             UPDATE books SET owner_user_id={first} WHERE id={book}"
        ),
    );
    assert_opening_policy(&url, book, "1|t|3|0");
    let first_epoch = ownership_revision(book);
    let stale_token =
        transfer_token(&accounts, first, book, &second_name, &first_session, &hash).await;
    let fresh_token = transfer_token(
        &accounts,
        first,
        book,
        &second_name,
        &second_session_of_first,
        &hash,
    )
    .await;
    let service = PgOwnerTransfer::new(catalog.pool());
    service
        .transfer(
            first,
            book,
            expected_owner(first, book),
            &second_name,
            &session_token_digest(&second_session_of_first),
            &fresh_token,
        )
        .await
        .unwrap();
    assert_opening_policy(&url, book, "1|f|3|1");
    // Fixture for B explicitly enabling a later policy. An A -> B -> A
    // round trip must not revive either prior occurrence or spend the cap.
    pg(
        &url,
        &format!(
            "UPDATE book_paid_opening_execution_caps
             SET policy_revision=2,enabled=true,remaining_openings=4 WHERE book_id={book};
             INSERT INTO book_paid_free_opening_slots
                 (book_id,policy_revision,target_at,planned_chapters)
             VALUES({book},2,'2030-01-01 10:00:00+00',2)"
        ),
    );
    assert_opening_policy(&url, book, "2|t|4|1");
    let second_token =
        transfer_token(&accounts, second, book, &first_name, &second_session, &hash).await;
    service
        .transfer(
            second,
            book,
            expected_owner(second, book),
            &first_name,
            &session_token_digest(&second_session),
            &second_token,
        )
        .await
        .unwrap();
    assert!(ownership_revision(book) > first_epoch);
    assert_opening_policy(&url, book, "2|f|4|2");
    assert_eq!(
        service
            .transfer(
                first,
                book,
                OwnerTransferPrecondition {
                    owner_id: first,
                    revision: first_epoch,
                },
                &second_name,
                &session_token_digest(&first_session),
                &stale_token,
            )
            .await,
        Err(AuthorError::Conflict),
        "an unconsumed old password proof must not survive A-B-A ownership changes",
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT owner_user_id FROM books WHERE id={book}")
        ),
        first.to_string(),
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT COUNT(*) FROM book_owner_transfer_events WHERE book_id={book}")
        ),
        "2",
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT current_revision FROM revenue_share_states WHERE book_id={book}")
        ),
        "1",
    );
}

fn assert_opening_policy(url: &str, book: i64, expected: &str) {
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT policy_revision,enabled,remaining_openings,
                   (SELECT count(*) FROM book_paid_free_opening_slots
                    WHERE book_id={book} AND policy_invalidated_at IS NOT NULL AND closed_at IS NULL)
                 FROM book_paid_opening_execution_caps WHERE book_id={book}"
            )
        ),
        expected
    );
}
