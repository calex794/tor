//! DROP-U2d2: the actual tariff writer must preserve a legitimately saved
//! encrypted FREE edition, not grant access to an unconfirmed open intent.
use super::*;
use tor_books::repositories::paid_storage::{ManualTariffChange, TariffCandidate};
use tor_reading::{
    repositories::{free_open_capture::PgFreeOpenCapture, PgLibrary},
    services::paid_delivery::{read_saved_encrypted_free_asset_body, SavedEncryptedFreePort},
};
use tor_web::paid_author_publish::switch_verified_manual_tariff;

struct Fixture<'a> {
    url: &'a str,
    books: PgPaidStorage,
    authority: PgFreeS3Ref,
    source: &'a PgSelectedChapterSource<S3PrivateStore>,
    pinned: ChapterVersionRef,
    owner: i64,
    book: i64,
}

impl Fixture<'_> {
    async fn candidate(&self) -> TariffCandidate {
        self.books
            .inspect_owned_tariff_candidate(self.owner, self.book, self.pinned)
            .await
            .unwrap()
            .unwrap()
    }

    async fn saved(&self, digest: &[u8; 32]) -> Result<Option<(String, [u8; 32])>, DeliveryError> {
        read_saved_encrypted_free_asset_body(&self.authority, self.source, self.pinned, digest)
            .await
    }

    async fn switch(&self, before: &TariffCandidate, price: i64) -> TariffCandidate {
        let key = generate_session_token();
        let command = ManualTariffChange {
            actor: self.owner,
            book: self.book,
            expected: before,
            new_price: price,
            command_key: &key,
        };
        let receipt = switch_verified_manual_tariff(&self.books, self.source, command)
            .await
            .unwrap();
        assert_eq!(
            switch_verified_manual_tariff(&self.books, self.source, command)
                .await
                .unwrap(),
            receipt
        );
        let mut expected = before.clone();
        expected.price_amount = price;
        expected.chapter_revision += 1;
        let current = self.candidate().await;
        assert_eq!(current, expected);
        current
    }

    async fn issue_verified_intent(
        &self,
        capture: &PgFreeOpenCapture,
        actor: i64,
        digest: &[u8; 32],
        expected: &TariffCandidate,
    ) {
        let current = read_current_encrypted_free_source(
            &self.authority,
            self.source,
            self.pinned,
            Some(digest),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(current, "PACK catalog member 1 😀");
        capture
            .issue_intent(
                actor,
                self.pinned.chapter_id.get(),
                self.pinned.version_id.get(),
                expected.plaintext_sha256,
            )
            .await
            .unwrap();
    }
}

pub(super) async fn verify(
    url: &str,
    member: &EncryptedPackMember,
    source: &PgSelectedChapterSource<S3PrivateStore>,
    unavailable_pack: Option<&PgSelectedChapterSource<S3PrivateStore>>,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool().clone();
    let chapter = member.pinned.chapter_id.get();
    let book = scalar(
        url,
        &format!("SELECT book_id FROM chapters WHERE id={chapter}"),
    );
    let owner = scalar(
        url,
        &format!("SELECT owner_user_id FROM books WHERE id={book}"),
    );
    let fixture = Fixture {
        url,
        books: PgPaidStorage::new(pool.clone()),
        authority: PgFreeS3Ref::new(pool.clone()),
        source,
        pinned: member.pinned,
        owner,
        book,
    };
    let accounts = PgAccounts::from_pool(pool.clone());
    let library = PgLibrary::new(pool.clone());
    let capture = PgFreeOpenCapture::new(pool);
    let initial = fixture.candidate().await;
    assert_eq!(initial.price_amount, 0);
    let placement = if initial.pack_id.is_some() {
        "pack"
    } else {
        "single"
    };
    let (reader, token) = user(
        &accounts,
        &format!("drop-u-saved-{placement}@tor-ci.example"),
    )
    .await;
    let (other, other_token) = user(
        &accounts,
        &format!("drop-u-saved-late-{placement}@tor-ci.example"),
    )
    .await;
    let (retaining, retained_token) = user(
        &accounts,
        &format!("drop-u-saved-retain-{placement}@tor-ci.example"),
    )
    .await;
    let retained_digest = session_token_digest(&retained_token);
    let digest = session_token_digest(&token);
    let foreign = session_token_digest(&other_token);
    library.add_book(reader, book).await.unwrap();
    library.add_book(other, book).await.unwrap();
    library.add_book(retaining, book).await.unwrap();
    assert!(fixture.saved(&digest).await.unwrap().is_none());
    fixture
        .issue_verified_intent(&capture, reader, &digest, &initial)
        .await;
    fixture
        .issue_verified_intent(&capture, other, &foreign, &initial)
        .await;
    fixture
        .issue_verified_intent(&capture, retaining, &retained_digest, &initial)
        .await;
    let version = member.pinned.version_id.get();
    let hash = hex::encode(initial.plaintext_sha256);
    assert!(capture
        .record_confirmed_for_session(reader, chapter, version, &hash, Some(&digest))
        .await
        .unwrap());
    assert!(capture
        .record_confirmed_for_session(retaining, chapter, version, &hash, Some(&retained_digest))
        .await
        .unwrap());
    let retained_pin = fixture
        .authority
        .saved_encrypted_free(member.pinned, &retained_digest)
        .await
        .unwrap()
        .unwrap();
    let pin = fixture
        .authority
        .saved_encrypted_free(member.pinned, &digest)
        .await
        .unwrap()
        .unwrap();
    let paid = fixture.switch(&initial, 175).await;
    assert_eq!(
        fixture
            .authority
            .saved_encrypted_free(member.pinned, &digest)
            .await
            .unwrap(),
        Some(pin)
    );
    let retained = Some((
        "PACK catalog member 1 😀".to_owned(),
        initial.plaintext_sha256,
    ));
    assert_eq!(fixture.saved(&digest).await.unwrap(), retained);
    assert_eq!(fixture.saved(&retained_digest).await.unwrap(), retained);
    assert!(fixture.saved(&foreign).await.unwrap().is_none());
    assert!(!capture
        .record_confirmed_for_session(other, chapter, version, &hash, Some(&foreign))
        .await
        .unwrap());
    assert!(fixture.saved(&foreign).await.unwrap().is_none());
    assert!(read_current_encrypted_free_source(
        &fixture.authority,
        source,
        member.pinned,
        Some(&digest),
    )
    .await
    .unwrap()
    .is_none());
    let wrong = ChapterVersionRef {
        version_id: PositiveId::new(version + 1).unwrap(),
        ..member.pinned
    };
    assert!(fixture
        .authority
        .saved_encrypted_free(wrong, &digest)
        .await
        .unwrap()
        .is_none());
    if let Some(failed) = unavailable_pack {
        assert_eq!(
            read_saved_encrypted_free_asset_body(
                &fixture.authority,
                failed,
                member.pinned,
                &digest,
            )
            .await,
            Err(DeliveryError::Unavailable)
        );
    }
    pg(
        fixture.url,
        &format!("UPDATE books SET admin_hold=true WHERE id={book}"),
    );
    assert!(fixture.saved(&digest).await.unwrap().is_none());
    pg(
        fixture.url,
        &format!("UPDATE books SET admin_hold=false WHERE id={book}"),
    );
    assert_eq!(fixture.saved(&digest).await.unwrap(), retained);
    library.remove_book(reader, book).await.unwrap();
    assert!(fixture.saved(&digest).await.unwrap().is_none());
    fixture.switch(&paid, 0).await;
    assert!(fixture.saved(&digest).await.unwrap().is_none());
    assert!(fixture.saved(&foreign).await.unwrap().is_none());
    assert_eq!(fixture.saved(&retained_digest).await.unwrap(), retained);
    assert_eq!(
        fixture
            .authority
            .saved_encrypted_free(member.pinned, &retained_digest)
            .await
            .unwrap(),
        Some(retained_pin)
    );
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM chapter_purchase_facts WHERE user_id IN ({reader},{other},{retaining})"
            ),
        ),
        0
    );
    pg(
        url,
        &format!("UPDATE sessions SET revoked_at=now() WHERE user_id={retaining}"),
    );
    assert!(fixture.saved(&retained_digest).await.unwrap().is_none());
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM reader_saved_free_chapters
                 WHERE user_id={retaining} AND chapter_id={chapter} AND version_id={version}"
            ),
        ),
        1
    );
    library.remove_book(retaining, book).await.unwrap();
    library.remove_book(other, book).await.unwrap();
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}")
        ),
        1
    );
}
