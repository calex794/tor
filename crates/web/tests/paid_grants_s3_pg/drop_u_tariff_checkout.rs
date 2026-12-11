//! DROP-U2c3b: actual D checkout and same-edition B/G tariff command.
//! Force both Book lock orders with live PG blockers, not timing guesses.
use super::*;
use crate::opening_retains_purchase::opening_checkout_race::{waiting_for, RowGate};
use tokio::time::timeout;
use tor_books::{
    repositories::paid_storage::{ManualTariffChange, TariffCandidate},
    services::authoring::AuthorError,
};
use tor_commerce::domain::money::PurchaseReceipt;
use tor_contracts::paid_delivery::Actor;
use tor_reading::services::paid_delivery::read_paid_encrypted_chapter_source;
use tor_web::paid_author_publish::switch_verified_manual_tariff;

type CheckoutResult = Result<PurchaseReceipt, CheckoutError>;
type OpeningResult = Result<i64, AuthorError>;

struct Fixture<'a> {
    url: &'a str,
    books: PgPaidStorage,
    checkout: PgCheckout,
    accounts: PgAccounts,
    source: &'a PgSelectedChapterSource<S3PrivateStore>,
    owner: i64,
    book: i64,
    pinned: ChapterVersionRef,
}

impl Fixture<'_> {
    async fn candidate(&self) -> TariffCandidate {
        self.books
            .inspect_owned_tariff_candidate(self.owner, self.book, self.pinned)
            .await
            .unwrap()
            .unwrap()
    }

    fn receipts(&self) -> i64 {
        let chapter = self.pinned.chapter_id.get();
        scalar(
            self.url,
            &format!(
                "SELECT count(*) FROM chapter_tariff_transition_receipts WHERE chapter_id={chapter}"
            ),
        )
    }

    async fn prepare_paid(&self) -> TariffCandidate {
        let before = self.candidate().await;
        assert_eq!(before.price_amount, 0);
        let key = generate_session_token();
        let command = ManualTariffChange {
            actor: self.owner,
            book: self.book,
            expected: &before,
            new_price: 175,
            command_key: &key,
        };
        switch_verified_manual_tariff(&self.books, self.source, command)
            .await
            .unwrap();
        let mut expected = before;
        expected.price_amount = 175;
        expected.chapter_revision += 1;
        let paid = self.candidate().await;
        assert_eq!(paid, expected);
        paid
    }

    async fn opening_first(
        &self,
        opening: ManualTariffChange<'_>,
        purchase: &PurchaseCommand,
    ) -> (OpeningResult, CheckoutResult) {
        // The opening obtains Book UPDATE before it waits on this Chapter.
        let chapter = self.pinned.chapter_id.get();
        let (gate, pid) = RowGate::hold(
            self.url,
            &format!("SELECT id FROM chapters WHERE id={chapter} FOR UPDATE"),
            &chapter.to_string(),
        );
        let open = switch_verified_manual_tariff(&self.books, self.source, opening);
        let buy = self.checkout.checkout_once(purchase);
        timeout(Duration::from_secs(30), async {
            tokio::join!(open, async {
                let opener = waiting_for(self.url, pid, "SELECT v.id FROM chapters c").await;
                let (result, ()) = tokio::join!(buy, async {
                    let buyer = waiting_for(self.url, opener, "SELECT b.id FROM books b").await;
                    assert_ne!(buyer, pid);
                    gate.release();
                });
                result
            })
        })
        .await
        .expect("opening-first same-edition race must terminate")
    }

    async fn purchase_first(
        &self,
        opening: ManualTariffChange<'_>,
        purchase: &PurchaseCommand,
    ) -> (OpeningResult, CheckoutResult) {
        // Checkout holds Book SHARE and the paid offer while waiting on Wallet.
        let buyer = purchase.actor_id.get();
        let (gate, pid) = RowGate::hold(
            self.url,
            &format!(
                "SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer} FOR UPDATE"
            ),
            "600",
        );
        let open = switch_verified_manual_tariff(&self.books, self.source, opening);
        let buy = self.checkout.checkout_once(purchase);
        let (bought, opened) = timeout(Duration::from_secs(30), async {
            tokio::join!(buy, async {
                let buyer = waiting_for(self.url, pid, "SELECT balance_minor").await;
                let (result, ()) = tokio::join!(open, async {
                    let opener =
                        waiting_for(self.url, buyer, "SELECT b.id FROM books b JOIN users").await;
                    assert_ne!(opener, pid);
                    gate.release();
                });
                result
            })
        })
        .await
        .expect("purchase-first same-edition race must terminate");
        (opened, bought)
    }

    async fn run(&self, opener_first: bool) {
        let paid = self.prepare_paid().await;
        let placement = if paid.pack_id.is_some() {
            "pack"
        } else {
            "single"
        };
        let order = if opener_first { "open" } else { "buy" };
        let (buyer, _) = user(
            &self.accounts,
            &format!("drop-u-tariff-{placement}-{order}@tor-ci.example"),
        )
        .await;
        pg(
            self.url,
            &format!(
                "INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency)
                 VALUES({buyer},600,'RUB')"
            ),
        );
        let purchase = PurchaseCommand::new(
            PositiveId::new(buyer).unwrap(),
            WalletId::new(buyer).unwrap(),
            self.pinned,
            MoneyMinor::new(175).unwrap(),
            IdempotencyKey::parse(&generate_session_token()).unwrap(),
        )
        .unwrap();
        let key = generate_session_token();
        let command = ManualTariffChange {
            actor: self.owner,
            book: self.book,
            expected: &paid,
            new_price: 0,
            command_key: &key,
        };
        let count = self.receipts();
        let (opened, bought) = if opener_first {
            self.opening_first(command, &purchase).await
        } else {
            self.purchase_first(command, &purchase).await
        };
        let receipt = opened.unwrap();
        assert_eq!(self.receipts(), count + 1);
        assert_eq!(
            self.books.replay_manual_tariff(command).await.unwrap(),
            Some(receipt)
        );
        let mut expected = paid;
        expected.price_amount = 0;
        expected.chapter_revision += 1;
        assert_eq!(self.candidate().await, expected);
        self.check_purchase(buyer, opener_first, &purchase, bought)
            .await;
    }

    async fn check_purchase(
        &self,
        buyer: i64,
        opener_first: bool,
        command: &PurchaseCommand,
        bought: CheckoutResult,
    ) {
        let chapter = self.pinned.chapter_id.get();
        let version = self.pinned.version_id.get();
        assert!(self
            .checkout
            .published_chapter_offer(chapter)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            scalar(
                self.url,
                &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}")
            ),
            1
        );
        if opener_first {
            assert!(matches!(bought, Err(CheckoutError::Inaccessible)));
            assert!(matches!(
                self.checkout.checkout_once(command).await,
                Err(CheckoutError::Inaccessible)
            ));
            assert_eq!(money_snapshot(self.url, buyer), "600|0|0|0");
            return;
        }
        let receipt = bought.unwrap();
        assert_eq!(receipt.pinned, self.pinned);
        assert_eq!(receipt.amount.get(), 175);
        assert_eq!(receipt.balance_after.get(), 425);
        let replay = self.checkout.checkout_once(command).await.unwrap();
        assert!(replay.replayed);
        assert_eq!(replay.purchase_id, receipt.purchase_id);
        assert_eq!(replay.pinned, self.pinned);
        assert_eq!(money_snapshot(self.url, buyer), "425|1|1|1");
        assert_eq!(
            pg(
                self.url,
                &format!(
                    "SELECT f.version_id,l.active_version_id
                     FROM chapter_purchase_facts f
                     JOIN library_purchased_chapters l ON l.purchase_id=f.id
                     WHERE f.user_id={buyer} AND f.chapter_id={chapter}"
                )
            ),
            format!("{version}|{version}")
        );
        self.check_historical_read(buyer, receipt.purchase_id.get())
            .await;
    }

    async fn check_historical_read(&self, buyer: i64, purchase: i64) {
        let catalog = PgCatalog::connect(self.url).await.unwrap();
        let rights = PgDirectEntitlements::new(catalog.pool().clone());
        let actor = Actor {
            user_id: PositiveId::new(buyer).unwrap(),
        };
        let id = Some(PositiveId::new(purchase).unwrap());
        let read = |actor| {
            read_paid_encrypted_chapter_source(
                &rights,
                &self.books,
                self.source,
                actor,
                self.pinned.chapter_id,
                id,
            )
        };
        let actual = read(actor).await.unwrap();
        assert_eq!(actual.pinned, self.pinned);
        assert_eq!(actual.text, "PACK catalog member 1 😀");
        let outsider = Actor {
            user_id: PositiveId::new(self.owner).unwrap(),
        };
        assert!(matches!(read(outsider).await, Err(DeliveryError::Denied)));
        pg(
            self.url,
            &format!(
                "INSERT INTO chapter_purchase_revocations(purchase_id,reversal_reference,reason)
                 VALUES({purchase},'ci:drop-u-tariff-text:{purchase}','refund')"
            ),
        );
        assert!(matches!(read(actor).await, Err(DeliveryError::Denied)));
    }
}

/// Both forced orders are repeated in selected PACK and restored SINGLE.
/// Also exercise the actual D/B/G purchased-source path after opening.
pub(super) async fn verify(
    url: &str,
    member: &EncryptedPackMember,
    source: &PgSelectedChapterSource<S3PrivateStore>,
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
        checkout: PgCheckout::new(pool.clone()),
        accounts: PgAccounts::from_pool(pool),
        source,
        owner,
        book,
        pinned: member.pinned,
    };
    fixture.run(true).await;
    fixture.run(false).await;
}
