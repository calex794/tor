//! Live Layer terms across actual same-edition tariff and placement CAS.
use super::*;
use tor_books::repositories::paid_storage::{ManualTariffChange, TariffCandidate};
use tor_commerce::{
    domain::{
        layers::LayerCheckoutCommand,
        money::{IdempotencyKey, MoneyMinor, WalletId},
    },
    repositories::{layer_entitlements::PgLayerChapterEntitlements, layers::PgLayers},
};
use tor_contracts::paid_delivery::Actor;
use tor_reading::services::paid_delivery::read_paid_encrypted_chapter_source;
use tor_web::paid_author_publish::switch_verified_manual_tariff;

const EXPECTED: &str = "PACK catalog member 1 😀";

struct Fixture {
    books: PgPaidStorage,
    rights: PgLayerChapterEntitlements,
    authority: PgFreeS3Ref,
    pinned: ChapterVersionRef,
    owner: i64,
    book: i64,
}

impl Fixture {
    async fn candidate(&self) -> TariffCandidate {
        self.books
            .inspect_owned_tariff_candidate(self.owner, self.book, self.pinned)
            .await
            .unwrap()
            .unwrap()
    }

    async fn switch(&self, source: &PgSelectedChapterSource<S3PrivateStore>, price: i64) {
        let before = self.candidate().await;
        let key = generate_session_token();
        let command = ManualTariffChange {
            actor: self.owner,
            book: self.book,
            expected: &before,
            new_price: price,
            command_key: &key,
        };
        let receipt = switch_verified_manual_tariff(&self.books, source, command)
            .await
            .unwrap();
        assert_eq!(
            switch_verified_manual_tariff(&self.books, source, command)
                .await
                .unwrap(),
            receipt
        );
        let mut expected = before;
        expected.price_amount = price;
        expected.chapter_revision += 1;
        assert_eq!(self.candidate().await, expected);
    }

    async fn read(
        &self,
        source: &PgSelectedChapterSource<S3PrivateStore>,
        actor: i64,
        purchase: Option<PositiveId>,
    ) -> Result<String, DeliveryError> {
        let proof = read_paid_encrypted_chapter_source(
            &self.rights,
            &self.books,
            source,
            Actor {
                user_id: PositiveId::new(actor).unwrap(),
            },
            self.pinned.chapter_id,
            purchase,
        )
        .await?;
        assert_eq!(proof.pinned, self.pinned);
        Ok(proof.text)
    }

    async fn free(&self, source: &PgSelectedChapterSource<S3PrivateStore>) {
        assert_eq!(
            read_current_encrypted_free_source(&self.authority, source, self.pinned, None)
                .await
                .unwrap()
                .as_deref(),
            Some(EXPECTED)
        );
    }

    async fn paid(
        &self,
        source: &PgSelectedChapterSource<S3PrivateStore>,
        active: i64,
        revoked: i64,
        outsider: i64,
    ) {
        assert_eq!(self.read(source, active, None).await.unwrap(), EXPECTED);
        for actor in [revoked, outsider] {
            assert_eq!(
                self.read(source, actor, None).await,
                Err(DeliveryError::Denied)
            );
        }
        assert!(
            read_current_encrypted_free_source(&self.authority, source, self.pinned, None)
                .await
                .unwrap()
                .is_none()
        );
    }
}

pub(super) async fn verify(
    url: &str,
    member: &EncryptedPackMember,
    pack_id: &ObjectId,
    source: &PgSelectedChapterSource<S3PrivateStore>,
    failed: &PgSelectedChapterSource<S3PrivateStore>,
    selections: &PgEncryptedPackCatalog,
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
    let accounts = PgAccounts::from_pool(pool.clone());
    let layers = PgLayers::new(pool.clone());
    let fixture = Fixture {
        books: PgPaidStorage::new(pool.clone()),
        rights: PgLayerChapterEntitlements::new(pool.clone()),
        authority: PgFreeS3Ref::new(pool),
        pinned: member.pinned,
        owner,
        book,
    };
    let initial = fixture.candidate().await;
    assert_eq!(initial.price_amount, 0);
    assert!(initial.pack_id.is_none());
    let generation = initial.placement_generation;
    assert!(selections
        .compare_and_select(member, STORE, generation, Some(pack_id))
        .await
        .unwrap());
    fixture.switch(source, 175).await;

    let owner_id = PositiveId::new(owner).unwrap();
    let layer = PositiveId::new(
        layers
            .create_layer(owner_id, "DROP-U tariff Layer")
            .await
            .unwrap(),
    )
    .unwrap();
    let version = layers
        .add_book(owner_id, layer, PositiveId::new(book).unwrap())
        .await
        .unwrap();
    let offer = layers
        .publish_offer(owner_id, layer, 90, false)
        .await
        .unwrap();
    let (active, _) = user(&accounts, "drop-u-tariff-layer-active@tor-ci.example").await;
    let (revoked, _) = user(&accounts, "drop-u-tariff-layer-revoked@tor-ci.example").await;
    let (outsider, _) = user(&accounts, "drop-u-tariff-layer-outsider@tor-ci.example").await;
    let mut terms = Vec::new();
    for actor in [active, revoked] {
        assert_eq!(
            fixture.read(source, actor, None).await,
            Err(DeliveryError::Denied)
        );
        pg(
            url,
            &format!(
                "INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency)
                 VALUES({actor},300,'RUB')"
            ),
        );
        let receipt = layers
            .buy(&LayerCheckoutCommand {
                actor: PositiveId::new(actor).unwrap(),
                wallet: WalletId::new(actor).unwrap(),
                layer,
                offer: PositiveId::new(offer).unwrap(),
                version: PositiveId::new(version).unwrap(),
                expected_price: MoneyMinor::new(90).unwrap(),
                key: IdempotencyKey::parse(&generate_session_token()).unwrap(),
            })
            .await
            .unwrap();
        assert!(!receipt.replayed);
        assert_eq!(receipt.balance_after_minor, 210);
        terms.push(receipt.term_id);
        assert_eq!(fixture.read(source, actor, None).await.unwrap(), EXPECTED);
    }
    let snapshot = || {
        pg(
            url,
            &format!(
                "SELECT jsonb_agg(to_jsonb(t) ORDER BY t.id)::text
                 FROM commerce_layer_terms t WHERE t.id IN ({},{})",
                terms[0], terms[1]
            ),
        )
    };
    let term_facts = snapshot();
    assert_eq!(
        fixture
            .read(source, active, Some(PositiveId::new(terms[0]).unwrap()))
            .await,
        Err(DeliveryError::Denied)
    );
    assert_eq!(
        fixture.read(failed, active, None).await,
        Err(DeliveryError::Unavailable)
    );
    pg(
        url,
        &format!("UPDATE books SET admin_hold=true WHERE id={book}"),
    );
    assert_eq!(
        fixture.read(source, active, None).await,
        Err(DeliveryError::Hidden)
    );
    pg(
        url,
        &format!("UPDATE books SET admin_hold=false WHERE id={book}"),
    );
    // Legal revocation is fixture evidence only, not a financial Layer refund.
    pg(
        url,
        &format!(
            "INSERT INTO commerce_layer_term_revocations(term_id,reason,reversal_reference)
             VALUES({},'legal_block','ci:drop-u-tariff-layer:{}')",
            terms[1], terms[1]
        ),
    );
    fixture.paid(source, active, revoked, outsider).await;
    fixture.switch(source, 0).await;
    fixture.free(source).await;
    for actor in [active, revoked, outsider] {
        assert_eq!(
            fixture.read(source, actor, None).await,
            Err(DeliveryError::Hidden)
        );
    }
    fixture.switch(source, 175).await;
    fixture.paid(source, active, revoked, outsider).await;

    // The same terms survive explicit SINGLE; the unused PACK must not matter.
    assert!(selections
        .compare_and_select(member, STORE, generation + 1, None)
        .await
        .unwrap());
    fixture.paid(failed, active, revoked, outsider).await;
    fixture.switch(failed, 0).await;
    fixture.free(failed).await;
    for actor in [active, revoked, outsider] {
        assert_eq!(
            fixture.read(failed, actor, None).await,
            Err(DeliveryError::Hidden)
        );
    }
    fixture.switch(failed, 175).await;
    fixture.paid(failed, active, revoked, outsider).await;
    fixture.switch(failed, 0).await;
    fixture.free(failed).await;
    let mut expected = initial;
    expected.chapter_revision += 6;
    expected.placement_generation += 2;
    assert_eq!(fixture.candidate().await, expected);
    assert_eq!(snapshot(), term_facts);
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM commerce_layer_terms WHERE user_id IN ({active},{revoked})"
            ),
        ),
        2
    );
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT sum(balance_minor) FROM reader_wallet_accounts
                 WHERE user_id IN ({active},{revoked})"
            ),
        ),
        420
    );
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM chapter_purchase_facts WHERE user_id IN ({active},{revoked})"
            ),
        ),
        0
    );
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}"),
        ),
        1
    );
    println!("DROP_U_TARIFF_LAYER_SINGLE_PACK_OK");
}
