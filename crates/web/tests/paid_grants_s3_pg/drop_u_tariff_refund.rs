//! Actual D-06 financial approval across the B/G same-edition tariff CAS.
//! No synthetic revocation rows, real funds, or production activation.
use super::*;
use tor_accounts::services::security::verify_password_for_step_up;
use tor_books::repositories::paid_storage::{ManualTariffChange, TariffCandidate};
use tor_commerce::repositories::{
    direct_exposure::{DirectGrantKind, PgDirectFirstExposure},
    refund_approvals::{
        approval_step_up_payload_digest, DirectRefundApproveError, PgDirectRefundApprovals,
    },
    refund_requests::PgDirectRefundRequests,
};
use tor_contracts::paid_delivery::Actor;
use tor_reading::services::paid_delivery::read_paid_encrypted_chapter_source;
use tor_web::paid_author_publish::switch_verified_manual_tariff;

const REASON: &str = "DROP-U unopened purchase";
const EXPECTED: &str = "PACK catalog member 1 😀";

struct AdminCleanup<'a> {
    url: &'a str,
    actor: i64,
}

impl Drop for AdminCleanup<'_> {
    fn drop(&mut self) {
        pg(
            self.url,
            &format!(
                "UPDATE account_roles SET is_active=FALSE
                 WHERE user_id={} AND role='administrator'",
                self.actor
            ),
        );
    }
}

struct Fixture<'a> {
    url: &'a str,
    accounts: PgAccounts,
    books: PgPaidStorage,
    checkout: PgCheckout,
    requests: PgDirectRefundRequests,
    approvals: PgDirectRefundApprovals,
    exposure: PgDirectFirstExposure,
    rights: PgDirectEntitlements,
    authority: PgFreeS3Ref,
    pinned: ChapterVersionRef,
    owner: i64,
    book: i64,
    admin: i64,
    admin_digest: [u8; 32],
}

impl Fixture<'_> {
    async fn candidate(&self) -> TariffCandidate {
        self.books
            .inspect_owned_tariff_candidate(self.owner, self.book, self.pinned)
            .await
            .unwrap()
            .unwrap()
    }

    async fn switch(
        &self,
        source: &PgSelectedChapterSource<S3PrivateStore>,
        before: &TariffCandidate,
        price: i64,
    ) -> TariffCandidate {
        let key = generate_session_token();
        let command = ManualTariffChange {
            actor: self.owner,
            book: self.book,
            expected: before,
            new_price: price,
            command_key: &key,
        };
        switch_verified_manual_tariff(&self.books, source, command)
            .await
            .unwrap();
        let mut expected = before.clone();
        expected.price_amount = price;
        expected.chapter_revision += 1;
        let actual = self.candidate().await;
        assert_eq!(actual, expected);
        actual
    }

    fn balance(&self, buyer: i64) -> i64 {
        scalar(
            self.url,
            &format!("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}"),
        )
    }

    async fn buy(&self, placement: &str, tag: &str) -> (PositiveId, PositiveId) {
        let (buyer, _) = user(
            &self.accounts,
            &format!("drop-u-refund-{placement}-{tag}@tor-ci.example"),
        )
        .await;
        pg(
            self.url,
            &format!(
                "INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency)
                 VALUES({buyer},600,'RUB')"
            ),
        );
        let actor = PositiveId::new(buyer).unwrap();
        let command = PurchaseCommand::new(
            actor,
            WalletId::new(buyer).unwrap(),
            self.pinned,
            MoneyMinor::new(175).unwrap(),
            IdempotencyKey::parse(&generate_session_token()).unwrap(),
        )
        .unwrap();
        let purchase = self.checkout.checkout_once(&command).await.unwrap();
        assert_eq!(purchase.pinned, self.pinned);
        assert_eq!(purchase.balance_after.get(), 425);
        let id = purchase.purchase_id.get();
        assert_eq!(
            pg(
                self.url,
                &format!(
                    "SELECT gross_minor,platform_fee_minor,creator_pool_minor
                     FROM finance_chapter_postings WHERE purchase_id={id}"
                ),
            ),
            "175|35|140"
        );
        (actor, PositiveId::new(id).unwrap())
    }

    async fn request(&self, buyer: PositiveId, purchase: PositiveId) -> i64 {
        let key = IdempotencyKey::parse(&generate_session_token()).unwrap();
        let receipt = self
            .requests
            .request_once(buyer.get(), purchase.get(), &key, REASON)
            .await
            .unwrap();
        assert!(receipt.created);
        let replay = self
            .requests
            .request_once(buyer.get(), purchase.get(), &key, REASON)
            .await
            .unwrap();
        assert!(!replay.created);
        assert_eq!(replay.request_id, receipt.request_id);
        receipt.request_id
    }

    async fn step_up(&self, request: i64) -> String {
        // The password belongs only to the disposable user() fixture.
        let hash = pg(
            self.url,
            &format!("SELECT password_hash FROM users WHERE id={}", self.admin),
        );
        let password =
            verify_password_for_step_up("S034RealStorageE2EPassword2026", &hash).unwrap();
        let intent = approval_step_up_payload_digest(self.admin, request, 1, REASON);
        self.accounts
            .issue_administrator_refund_step_up(
                self.admin,
                &self.admin_digest,
                &password,
                request,
                1,
                &intent,
            )
            .await
            .unwrap()
    }

    fn refund_facts(&self, purchase: PositiveId) -> String {
        let id = purchase.get();
        pg(
            self.url,
            &format!(
                "SELECT
                    (SELECT count(*) FROM reader_wallet_entries
                     WHERE purchase_id={id} AND kind='chapter_refund'),
                    (SELECT COALESCE(sum(delta_minor),0) FROM reader_wallet_entries
                     WHERE purchase_id={id} AND kind='chapter_refund'),
                    (SELECT count(*) FROM chapter_purchase_revocations
                     WHERE purchase_id={id} AND reason='refund'),
                    (SELECT count(*) FROM finance_direct_refund_postings
                     WHERE purchase_id={id}),
                    (SELECT COALESCE(sum(platform_reversal_minor),0)
                     FROM finance_direct_refund_postings WHERE purchase_id={id}),
                    (SELECT COALESCE(sum(amount_minor),0)
                     FROM finance_direct_refund_creator_reversals WHERE purchase_id={id})"
            ),
        )
    }

    async fn run(&self, source: &PgSelectedChapterSource<S3PrivateStore>, placement: &str) {
        let initial = self.candidate().await;
        assert_eq!(initial.price_amount, 0);
        assert_eq!(initial.pack_id.is_some(), placement == "pack");
        let paid = self.switch(source, &initial, 175).await;
        let (buyer, purchase) = self.buy(placement, "unopened").await;
        let (opened_buyer, opened_purchase) = self.buy(placement, "exposed").await;
        let free = self.switch(source, &paid, 0).await;
        assert!(self
            .rights
            .readable_purchase_detail(buyer, self.pinned.chapter_id, purchase)
            .await
            .unwrap()
            .is_some());
        // Both requests originate AFTER the real PAID -> FREE transaction.
        // Do not issue the unopened buyer any protected text or grant.
        let request = self.request(buyer, purchase).await;
        let opened_request = self.request(opened_buyer, opened_purchase).await;
        let read = |actor, id| {
            read_paid_encrypted_chapter_source(
                &self.rights,
                &self.books,
                source,
                Actor { user_id: actor },
                self.pinned.chapter_id,
                Some(id),
            )
        };
        let protected = read(opened_buyer, opened_purchase).await.unwrap();
        assert_eq!(protected.pinned, self.pinned);
        assert_eq!(protected.text, EXPECTED);
        // Same C-06 commit-before-release barrier as the HTTP paid reader.
        self.exposure
            .record(
                opened_buyer,
                self.pinned.chapter_id,
                self.pinned.version_id,
                Some(opened_purchase),
                DirectGrantKind::Chapter,
            )
            .await
            .unwrap();
        let opened_proof = self.step_up(opened_request).await;
        assert_eq!(
            self.approvals
                .approve_once(
                    self.admin,
                    &self.admin_digest,
                    &opened_proof,
                    opened_request,
                    1,
                    REASON,
                )
                .await,
            Err(DirectRefundApproveError::AlreadyOpened)
        );
        assert_eq!(self.balance(opened_buyer.get()), 425);
        assert_eq!(self.refund_facts(opened_purchase), "0|0|0|0|0|0");

        let proof = self.step_up(request).await;
        let approved = self
            .approvals
            .approve_once(self.admin, &self.admin_digest, &proof, request, 1, REASON)
            .await
            .unwrap();
        assert_eq!(approved.purchase_id, purchase.get());
        assert_eq!(approved.credited_minor, 175);
        assert_eq!(approved.revision, 3);
        assert!(!approved.replayed);
        assert_eq!(self.balance(buyer.get()), 600);
        assert_eq!(self.refund_facts(purchase), "1|175|1|1|35|140");
        let replay = self
            .approvals
            .approve_once(self.admin, &self.admin_digest, &proof, request, 1, REASON)
            .await
            .unwrap();
        assert!(replay.replayed);
        assert_eq!(replay.credited_minor, 175);
        assert_eq!(self.balance(buyer.get()), 600);
        assert_eq!(self.refund_facts(purchase), "1|175|1|1|35|140");
        assert!(matches!(
            read(buyer, purchase).await,
            Err(DeliveryError::Denied)
        ));
        assert_eq!(
            self.exposure
                .record(
                    buyer,
                    self.pinned.chapter_id,
                    self.pinned.version_id,
                    Some(purchase),
                    DirectGrantKind::Chapter,
                )
                .await,
            Err(DeliveryError::Denied)
        );
        // Revoking a purchase must NOT suppress independent current FREE access.
        assert_eq!(
            read_current_encrypted_free_source(&self.authority, source, self.pinned, None)
                .await
                .unwrap()
                .as_deref(),
            Some(EXPECTED)
        );
        let closed_again = self.switch(source, &free, 175).await;
        assert!(matches!(
            read(buyer, purchase).await,
            Err(DeliveryError::Denied)
        ));
        assert_eq!(
            read(opened_buyer, opened_purchase).await.unwrap().text,
            EXPECTED
        );
        assert!(
            read_current_encrypted_free_source(&self.authority, source, self.pinned, None)
                .await
                .unwrap()
                .is_none()
        );
        let final_state = self.switch(source, &closed_again, 0).await;
        let mut expected = initial;
        expected.chapter_revision += 4;
        assert_eq!(final_state, expected);
        assert_eq!(self.refund_facts(purchase), "1|175|1|1|35|140");
        assert_eq!(self.balance(buyer.get()), 600);
        assert_eq!(self.balance(opened_buyer.get()), 425);
        assert!(matches!(
            read(buyer, purchase).await,
            Err(DeliveryError::Denied)
        ));
        assert_eq!(
            scalar(
                self.url,
                &format!(
                    "SELECT count(*) FROM chapter_versions WHERE chapter_id={}",
                    self.pinned.chapter_id.get()
                ),
            ),
            1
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
    assert!(url.ends_with("/tor_ci") && url.contains("@127.0.0.1:5432/"));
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
    let (admin, token) = user(&accounts, "drop-u-refund-admin@tor-ci.example").await;
    pg(
        url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active)
             VALUES({admin},'administrator',TRUE)"
        ),
    );
    let _cleanup = AdminCleanup { url, actor: admin };
    // Explicit isolated policy, not production terms or retroactive mutation.
    pg(
        url,
        &format!(
            "BEGIN;
             INSERT INTO finance_direct_refund_policy_catalog
                (version,approval_reference,approved_by_user_id,approved_at,effective_at,window_seconds)
             VALUES('ci:drop-u-refund:{book}','ci:drop-u-refund-approved:{book}',{admin},
                    now()-INTERVAL '2 days',now()-INTERVAL '1 day',86400);
             INSERT INTO finance_revenue_terms
                (book_id,policy_version,platform_fee_bps,refund_policy_version,refund_window_seconds)
             VALUES({book},'ci:drop-u-revenue:{book}',2000,'ci:drop-u-refund:{book}',86400);
             INSERT INTO finance_revenue_term_states(book_id,policy_version)
             VALUES({book},'ci:drop-u-revenue:{book}');
             COMMIT;"
        ),
    );
    let fixture = Fixture {
        url,
        accounts,
        books: PgPaidStorage::new(pool.clone()),
        checkout: PgCheckout::new(pool.clone()).with_creator_posting(true),
        requests: PgDirectRefundRequests::new(pool.clone()),
        approvals: PgDirectRefundApprovals::new(pool.clone()),
        exposure: PgDirectFirstExposure::new(pool.clone()),
        rights: PgDirectEntitlements::new(pool.clone()),
        authority: PgFreeS3Ref::new(pool),
        pinned: member.pinned,
        owner,
        book,
        admin,
        admin_digest: session_token_digest(&token),
    };
    let initial = selections.selection(member, STORE).await.unwrap();
    assert!(initial.pack.is_none());
    assert!(selections
        .compare_and_select(member, STORE, initial.generation, Some(pack_id))
        .await
        .unwrap());
    fixture.run(source, "pack").await;
    assert!(selections
        .compare_and_select(member, STORE, initial.generation + 1, None)
        .await
        .unwrap());
    fixture.run(failed, "single").await;
    println!("DROP_U_TARIFF_REFUND_SINGLE_PACK_OK");
}
