//! Real author writes between selected-byte retrieval and tariff commit.
use super::fences::{fenced_source, Fence};
use super::*;
use std::future::Future;
use tokio::sync::Barrier;
use tor_accounts::{
    repositories::book_step_up::{BookStepUpScope, BOOK_TRANSFER_SCOPE},
    services::security::verify_password_for_step_up,
};
use tor_books::repositories::owner_transfer::{
    owner_transfer_payload_digest, OwnerTransferPrecondition, PgOwnerTransfer,
};

async fn setup<'a>(
    url: &'a str,
    (owner, session): (i64, &str),
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    label: &str,
) -> (Fixture<'a>, TariffCandidate, PaidOpeningSlotClaim) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-author-race-{label}','ru','Scheduled author race','public',{owner},'basic') RETURNING id"
        ),
    );
    let reads = Arc::new(AtomicUsize::new(0));
    let failed_reads = Arc::new(AtomicUsize::new(0));
    let fixture = Fixture {
        url,
        book,
        owner,
        books: PgPaidStorage::new(catalog.pool()),
        source: source(&catalog, store, kek, false, reads.clone()),
        failed: source(&catalog, store, kek, true, failed_reads.clone()),
        catalog,
        reads,
        failed_reads,
    };
    let candidate = publish(&fixture, store, kek, 1).await;
    let claim = prepare_book(url, &fixture.catalog, book, session, 1).await;
    assert_eq!(fixture.counters(), "1|0|f|0|0|1");
    (fixture, candidate, claim)
}

async fn reject_after(
    fixture: &Fixture<'_>,
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    opening: ScheduledTariffOpening<'_>,
    mutation: impl Future<Output = ()>,
) {
    let arrived = Arc::new(Barrier::new(2));
    let resume = Arc::new(Barrier::new(2));
    let source = fenced_source(
        fixture,
        store,
        kek,
        Fence::Pause(arrived.clone(), resume.clone()),
    );
    let (result, ()) = tokio::time::timeout(Duration::from_secs(60), async {
        tokio::join!(
            open_verified_scheduled_tariff(&fixture.books, &source, opening),
            async {
                arrived.wait().await;
                mutation.await;
                resume.wait().await;
            }
        )
    })
    .await
    .expect("bounded author mutation rendezvous");
    assert_eq!(result, Err(AuthorError::Conflict));
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 1);
    assert_eq!(
        open_verified_scheduled_tariff(&fixture.books, &fixture.source, opening).await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 1);
}

// Keep later legacy global-claim witnesses independent of these abandoned
// bound occurrences. Retire only the exact disposable slot after assertions.
fn retire(fixture: &Fixture<'_>, claim: &PaidOpeningSlotClaim) {
    pg(
        fixture.url,
        &format!(
            "BEGIN; SELECT id FROM books WHERE id={} FOR UPDATE;
             UPDATE book_paid_free_opening_slots SET policy_invalidated_at=clock_timestamp()
             WHERE book_id={} AND policy_revision={}
               AND target_at=to_timestamp({}::double precision)
               AND closed_at IS NULL AND policy_invalidated_at IS NULL; COMMIT",
            fixture.book, fixture.book, claim.policy_revision, claim.target_unix
        ),
    );
}

async fn disable(fixture: &Fixture<'_>, session: &str) {
    let authoring = PgAuthoring::new(fixture.catalog.pool());
    let digest = session_token_digest(session);
    let form = authoring
        .owned_paid_opening_form(&digest, fixture.book)
        .await
        .unwrap();
    assert_eq!(
        authoring
            .save_paid_opening_book_settings(
                &digest,
                fixture.book,
                (form.ownership_revision, form.revision),
                PaidOpeningWrite::Off,
            )
            .await,
        Ok(form.revision + 1)
    );
    assert_eq!(
        authoring
            .owned_paid_opening_form(&digest, fixture.book)
            .await
            .unwrap()
            .selection,
        PaidOpeningWrite::Off
    );
}

async fn edit(url: &str, actor: (i64, &str), storage: (&S3PrivateStore, &Arc<ContentKek>)) {
    let (fixture, old, claim) = setup(url, actor, storage, "edit").await;
    let publisher = PgPaidAuthorPublisher::new(
        PgCatalog::connect(url).await.unwrap(),
        storage.0.clone(),
        Arc::new(ContentKeyring::v1_only(storage.1.clone())),
        STORE.to_owned(),
    )
    .unwrap();
    let chapter = old.pinned.chapter_id.get();
    let request = save_chapter(SaveChapterRequest {
        book_id: fixture.book as u64,
        chapter_id: Some(chapter as u64),
        number: 1,
        expected_revision: old.chapter_revision,
        title: "Same edition scheduled opening",
        body: "New paid chapter text after verified read",
        access: "paid",
        price_amount: 175,
        command_key: &generate_session_token(),
    })
    .unwrap();
    let opening = ScheduledTariffOpening {
        owner: actor.0,
        claim: &claim,
        expected: &old,
    };
    reject_after(&fixture, storage, opening, async {
        publisher
            .publish_edit_bodyless(actor.0, &request)
            .await
            .unwrap();
    })
    .await;
    let version = scalar(
        url,
        &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
    );
    let live = fixture
        .candidate(ChapterVersionRef {
            chapter_id: old.pinned.chapter_id,
            version_id: PositiveId::new(version).unwrap(),
        })
        .await;
    assert_ne!(live.pinned.version_id, old.pinned.version_id);
    assert_ne!(live.object_id, old.object_id);
    assert_eq!(live.price_amount, old.price_amount);
    assert_eq!(fixture.counters(), "1|0|f|0|0|2");
    disable(&fixture, actor.1).await;
    retire(&fixture, &claim);
}

async fn policy(url: &str, actor: (i64, &str), storage: (&S3PrivateStore, &Arc<ContentKek>)) {
    let (fixture, old, claim) = setup(url, actor, storage, "policy").await;
    let opening = ScheduledTariffOpening {
        owner: actor.0,
        claim: &claim,
        expected: &old,
    };
    reject_after(&fixture, storage, opening, disable(&fixture, actor.1)).await;
    assert_eq!(fixture.candidate(old.pinned).await, old);
    assert_eq!(fixture.counters(), "1|0|f|0|0|1");
    retire(&fixture, &claim);
}

async fn transfer(url: &str, storage: (&S3PrivateStore, &Arc<ContentKek>)) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool());
    let password = "DropU3cSyntheticOwnerPassword2026";
    let hash = hash_password(password).unwrap();
    let session = generate_session_token();
    let owner = accounts
        .register_with_session(
            "drop-u-race-owner@tor-ci.example",
            "Drop U race owner",
            &hash,
            &session_token_digest(&session),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let recipient_name = "Drop U race recipient";
    let recipient = accounts
        .register_with_session(
            "drop-u-race-recipient@tor-ci.example",
            recipient_name,
            &hash,
            &session_token_digest(&generate_session_token()),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let (fixture, old, claim) = setup(url, (owner, &session), storage, "owner").await;
    let digest = session_token_digest(&session);
    let proof = verify_password_for_step_up(password, &hash).unwrap();
    let payload = owner_transfer_payload_digest(owner, fixture.book, owner, recipient_name);
    let token = accounts
        .issue_book_mutation_step_up(
            owner,
            &digest,
            &proof,
            fixture.book,
            old.ownership_revision,
            BookStepUpScope {
                name: BOOK_TRANSFER_SCOPE,
                payload_digest: &payload,
            },
        )
        .await
        .unwrap();
    let ownership = PgOwnerTransfer::new(fixture.catalog.pool());
    let opening = ScheduledTariffOpening {
        owner,
        claim: &claim,
        expected: &old,
    };
    reject_after(&fixture, storage, opening, async {
        ownership
            .transfer(
                owner,
                fixture.book,
                OwnerTransferPrecondition {
                    owner_id: owner,
                    revision: old.ownership_revision,
                },
                recipient_name,
                &digest,
                &token,
            )
            .await
            .unwrap();
    })
    .await;
    assert!(fixture
        .books
        .inspect_owned_tariff_candidate(owner, fixture.book, old.pinned)
        .await
        .unwrap()
        .is_none());
    let live = fixture
        .books
        .inspect_owned_tariff_candidate(recipient, fixture.book, old.pinned)
        .await
        .unwrap()
        .unwrap();
    assert!(live.ownership_revision > old.ownership_revision);
    let mut expected = old.clone();
    expected.ownership_revision = live.ownership_revision;
    assert_eq!(live, expected);
    assert_eq!(fixture.counters(), "1|0|f|0|0|1");
    retire(&fixture, &claim);
}

pub(super) async fn verify(
    url: &str,
    actor: (i64, &str),
    storage: (&S3PrivateStore, &Arc<ContentKek>),
) {
    edit(url, actor, storage).await;
    policy(url, actor, storage).await;
    transfer(url, storage).await;
    println!("DROP_U_TARIFF_SCHEDULED_AUTHOR_RACES_OK");
}
