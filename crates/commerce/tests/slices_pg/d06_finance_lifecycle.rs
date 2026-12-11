//! FUZZ-11B: bounded generated finance lifecycle against real PostgreSQL.
//! No external payout, bank, live wallet or production database.
use super::d06_refund_approval::{
    RefundFixture, d06_approval_cleanup, d06_approval_fixture, issue_refund_step_up,
};
use super::{chapter_with_offer, command};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tor_commerce::{
    domain::money::{CheckoutError, CheckoutRepository, IdempotencyKey, PurchaseReceipt},
    repositories::{
        checkout::PgCheckout,
        creator_finance::{CreatorFinanceError, PgCreatorFinance},
        creator_payout_posting::{PgCreatorPayoutPosting, payout_step_up_payload_digest},
        refund_approvals::PgDirectRefundApprovals,
    },
};

const SEEDS: [u64; 4] = [
    0x544f_522d_4d4f_4e30,
    0x9e37_79b9_7f4a_7c15,
    0xd1b5_4a32_d192_ed02,
    0x94d0_49bb_1331_11eb,
];
const TOKEN: &str = "PPPPPPPPPPPPPPPPPPPPPPPPPPPPPPPPPPPPPPPPPPP";
const REASON: &str = "Synthetic finance lifecycle";

struct Model {
    balance: i64,
    reserved: i64,
    refunded: bool,
    payouts: i64,
    purchases: Vec<(i64, i64, i64, i64)>,
    ledger: Vec<(&'static str, i64, i64)>,
}

impl Model {
    fn new(f: &RefundFixture) -> Self {
        Self {
            balance: 700,
            reserved: 0,
            refunded: false,
            payouts: 0,
            purchases: vec![(f.purchase, f.chapter, f.version, 300)],
            ledger: vec![("chapter_purchase", -300, 700)],
        }
    }

    fn movement(&mut self, kind: &'static str, delta: i64) {
        self.balance += delta;
        self.ledger.push((kind, delta, self.balance));
        assert!(self.balance >= self.reserved && self.reserved >= 0);
    }

    fn purchase(&mut self, receipt: PurchaseReceipt, chapter: i64, version: i64, price: i64) {
        assert!(!receipt.replayed);
        assert_eq!(receipt.amount.get(), price);
        assert_eq!(receipt.pinned.chapter_id.get(), chapter);
        assert_eq!(receipt.pinned.version_id.get(), version);
        self.movement("chapter_purchase", -price);
        assert_eq!(receipt.balance_after.get(), self.balance);
        self.purchases
            .push((receipt.purchase_id.get(), chapter, version, price));
    }

    async fn verify(&self, f: &RefundFixture) {
        let totals = PgCreatorFinance::new(f.pool.clone())
            .totals(f.buyer)
            .await
            .unwrap();
        assert_eq!(totals.wallet_balance_minor, self.balance);
        assert_eq!(totals.reserved_minor, self.reserved);
        assert_eq!(totals.available_minor, self.balance - self.reserved);
        assert_eq!(totals.gross_minor, 0);
        let entries: Vec<(String, i64, i64)> = sqlx::query_as(
            "SELECT kind,delta_minor,balance_after_minor FROM reader_wallet_entries
             WHERE user_id=$1 ORDER BY id",
        )
        .bind(f.buyer)
        .fetch_all(&f.pool)
        .await
        .unwrap();
        let actual: Vec<_> = entries
            .iter()
            .map(|(kind, delta, after)| (kind.as_str(), *delta, *after))
            .collect();
        assert_eq!(actual, self.ledger);
        let facts: Vec<(i64, i64, i64, i64)> = sqlx::query_as(
            "SELECT id,chapter_id,version_id,amount_minor
             FROM chapter_purchase_facts WHERE user_id=$1 ORDER BY id",
        )
        .bind(f.buyer)
        .fetch_all(&f.pool)
        .await
        .unwrap();
        assert_eq!(facts, self.purchases);
        let effects: (i64, i64, i64) = sqlx::query_as(
            "SELECT
               (SELECT count(*) FROM finance_direct_refund_postings WHERE purchase_id=$2),
               (SELECT count(*) FROM chapter_purchase_revocations WHERE purchase_id=$2),
               (SELECT count(*) FROM finance_creator_payout_postings p
                JOIN finance_creator_payout_requests q ON q.id=p.payout_request_id
                WHERE q.user_id=$1)",
        )
        .bind(f.buyer)
        .bind(f.purchase)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(
            effects,
            (
                i64::from(self.refunded),
                i64::from(self.refunded),
                self.payouts
            )
        );
        for &(purchase, chapter, version, _) in &self.purchases {
            let readable: bool =
                sqlx::query_scalar("SELECT tor_purchase_version_readable($1,$2,$3,$4)")
                    .bind(f.buyer)
                    .bind(purchase)
                    .bind(chapter)
                    .bind(version)
                    .fetch_one(&f.pool)
                    .await
                    .unwrap();
            assert_eq!(readable, !(purchase == f.purchase && self.refunded));
        }
    }
}

async fn reserve(f: &RefundFixture, model: &mut Model, amount: i64) -> i64 {
    let finance = PgCreatorFinance::new(f.pool.clone());
    let key = IdempotencyKey::parse(&format!("{}8", "M".repeat(42))).unwrap();
    let first = finance.reserve_once(f.buyer, amount, &key).await.unwrap();
    assert!(first.created);
    model.reserved = amount;
    model.verify(f).await;
    let replay = finance.reserve_once(f.buyer, amount, &key).await.unwrap();
    assert!(!replay.created);
    assert_eq!(replay.id, first.id);
    assert_eq!(
        finance.reserve_once(f.buyer, amount + 1, &key).await,
        Err(CreatorFinanceError::Conflict)
    );
    model.verify(f).await;
    first.id
}

async fn refund(f: &RefundFixture, model: &mut Model) {
    let (session, proof) = issue_refund_step_up(f, REASON).await;
    let repo = PgDirectRefundApprovals::new(f.pool.clone());
    let (a, b) = tokio::join!(
        repo.approve_once(f.moderator, &session, &proof, f.request, 1, REASON),
        repo.approve_once(f.moderator, &session, &proof, f.request, 1, REASON)
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.replayed, b.replayed);
    assert_eq!(a.purchase_id, f.purchase);
    assert_eq!(a.purchase_id, b.purchase_id);
    assert_eq!((a.credited_minor, b.credited_minor), (300, 300));
    model.refunded = true;
    model.movement("chapter_refund", 300);
    model.verify(f).await;
}

async fn post(f: &RefundFixture, model: &mut Model, request: i64, amount: i64) {
    let session: [u8; 32] =
        Sha256::digest(format!("fuzz11b:payout:{}", f.moderator).as_bytes()).into();
    let payload = payout_step_up_payload_digest(f.moderator, request, amount, REASON);
    let proof = Sha256::digest(TOKEN.as_bytes());
    // Test-only issuance fixture. Line A separately verifies real password step-up.
    sqlx::query(
        "INSERT INTO sessions(user_id,token_hash,expires_at,step_up_proof_hash,
           step_up_scope,step_up_resource_id,step_up_revision,step_up_payload_digest,
           step_up_issued_at,step_up_expires_at)
         VALUES($1,$2,clock_timestamp()+interval '1 hour',$3,
           'finance.payout.post.v1',$4,$5,$6,
           clock_timestamp(),clock_timestamp()+interval '5 minutes')",
    )
    .bind(f.moderator)
    .bind(session.as_slice())
    .bind(proof.as_slice())
    .bind(request)
    .bind(amount)
    .bind(payload.as_slice())
    .execute(&f.pool)
    .await
    .unwrap();
    let repo = PgCreatorPayoutPosting::new(f.pool.clone());
    let (a, b) = tokio::join!(
        repo.approve_once(f.moderator, &session, TOKEN, request, amount, REASON),
        repo.approve_once(f.moderator, &session, TOKEN, request, amount, REASON)
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.replayed, b.replayed);
    assert_eq!(a.wallet_entry_id, b.wallet_entry_id);
    assert_eq!((a.amount_minor, b.amount_minor), (amount, amount));
    assert_eq!(a.recipient_user_id, f.buyer);
    model.reserved -= amount;
    model.payouts += 1;
    model.movement("creator_payout_debit", -amount);
    model.verify(f).await;
}

async fn scenario(tag: &str, seed: u64) {
    let f = d06_approval_fixture(tag, 86400).await;
    sqlx::query(
        "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
         VALUES($1,'ru','Synthetic payout participant','public',$2,'basic')",
    )
    .bind(format!("ci:fuzz11b:owner:{}", f.buyer))
    .bind(f.buyer)
    .execute(&f.pool)
    .await
    .unwrap();
    let book: i64 = sqlx::query_scalar("SELECT book_id FROM chapters WHERE id=$1")
        .bind(f.chapter)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let amount = 100 + i64::try_from(seed % 101).unwrap();
    let price = 100 + i64::try_from((seed >> 8) % 151).unwrap();
    let (chapter, version) = chapter_with_offer(&f.pool, book, 2, price).await;
    let mut model = Model::new(&f);
    model.verify(&f).await;
    // Both orders have adequate funds; every successful command must agree
    // with the independent balance, journal and immutable-purchase model.
    let request = if seed & 1 == 0 {
        let request = reserve(&f, &mut model, amount).await;
        refund(&f, &mut model).await;
        request
    } else {
        refund(&f, &mut model).await;
        reserve(&f, &mut model, amount).await
    };
    if seed & 2 == 0 {
        post(&f, &mut model, request, amount).await;
    }

    let checkout = PgCheckout::new(f.pool.clone()).with_creator_posting(true);
    let reacquire = command(f.buyer, f.chapter, f.version, 300, 'R');
    let receipt = checkout.checkout_once(&reacquire).await.unwrap();
    assert_ne!(receipt.purchase_id.get(), f.purchase);
    model.purchase(receipt, f.chapter, f.version, 300);
    model.verify(&f).await;
    let original = checkout
        .checkout_once(&command(f.buyer, f.chapter, f.version, 300, 'Q'))
        .await
        .unwrap();
    assert!(original.replayed);
    assert_eq!(original.purchase_id.get(), f.purchase);
    assert_eq!(original.balance_after.get(), 700);
    let replay = checkout.checkout_once(&reacquire).await.unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.purchase_id, receipt.purchase_id);
    assert_eq!(replay.balance_after, receipt.balance_after);
    model.verify(&f).await;

    let stale = command(f.buyer, chapter, version, price + 1, 'A');
    assert_eq!(
        checkout.checkout_once(&stale).await,
        Err(CheckoutError::StaleOffer)
    );
    model.verify(&f).await;
    let left = command(f.buyer, chapter, version, price, 'A');
    let right = command(f.buyer, chapter, version, price, 'B');
    let (a, b) = tokio::join!(
        checkout.checkout_once(&left),
        checkout.checkout_once(&right)
    );
    let (winning, accepted) = match (a, b) {
        (Ok(accepted), Err(CheckoutError::AlreadyOwned)) => (&left, accepted),
        (Err(CheckoutError::AlreadyOwned), Ok(accepted)) => (&right, accepted),
        other => panic!("expected exactly one purchase: {other:?}"),
    };
    model.purchase(accepted, chapter, version, price);
    model.verify(&f).await;
    let replay = checkout.checkout_once(winning).await.unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.purchase_id, accepted.purchase_id);
    let mut conflict = winning.clone();
    conflict.expected_price = tor_commerce::domain::money::MoneyMinor::new(price + 1).unwrap();
    assert_eq!(
        checkout.checkout_once(&conflict).await,
        Err(CheckoutError::DuplicateKeyDifferentRequest)
    );
    model.verify(&f).await;

    if seed & 2 != 0 {
        post(&f, &mut model, request, amount).await;
    }
    assert_eq!(model.balance, 700 - price - amount);
    assert_eq!(model.purchases.len(), 3);
    assert_eq!(model.ledger.len(), 5);
    model.verify(&f).await;
    let history = PgCreatorFinance::new(f.pool.clone())
        .history(f.buyer)
        .await
        .unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, request);
    assert_eq!(history[0].state, "posted");
    assert_eq!(history[0].amount_minor, amount);
    d06_approval_cleanup(f).await;
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn d_06_fuzz_11b_generated_finance_lifecycle() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL required");
    assert!(
        url == "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci",
        "refuse every non-fixture database"
    );
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    tokio::time::timeout(Duration::from_secs(60), async {
        for (index, seed) in SEEDS.into_iter().enumerate() {
            eprintln!("FUZZ-11B case={index} seed={seed:016x}");
            scenario(&format!("fuzz11b_{nonce}_{index}"), seed).await;
        }
    })
    .await
    .expect("bounded finance lifecycle");
    println!("FUZZ-11B_OK sequences=4");
}
