//! Actual checkout/finalizer interleaving against the same Book fence.
use super::*;
use std::io::{BufRead, BufReader};
use std::process::Child;
use tokio::time::{sleep, timeout, Duration};
use tor_contracts::paid_delivery::ChapterVersionPort;

pub(super) struct RowGate(Child);

impl RowGate {
    pub(super) fn hold(url: &str, sql: &str, expected: &str) -> (Self, i32) {
        let mut gate = Self(
            Command::new("stdbuf")
                .args([
                    "-oL",
                    "psql",
                    "-XqAt",
                    "-v",
                    "ON_ERROR_STOP=1",
                    "--dbname",
                    url,
                ])
                .env("PGCONNECT_TIMEOUT", "4")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut input = gate.0.stdin.take().unwrap();
        writeln!(
            input,
            "BEGIN;\nSET LOCAL statement_timeout='5s';\nSELECT pg_backend_pid();\n{sql};"
        )
        .unwrap();
        gate.0.stdin = Some(input);
        let mut out = BufReader::new(gate.0.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let pid = line.trim().parse().unwrap();
        line.clear();
        out.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), expected);
        gate.0.stdout = Some(out.into_inner());
        (gate, pid)
    }

    pub(super) fn release(mut self) {
        let mut input = self.0.stdin.take().unwrap();
        input.write_all(b"COMMIT;\n\\q\n").unwrap();
        drop(input);
        assert!(self.0.wait().unwrap().success());
    }
}

impl Drop for RowGate {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(super) async fn waiting_for(url: &str, blocker: i32, prefix: &str) -> i32 {
    timeout(Duration::from_secs(10), async {
        loop {
            let pid = pg(
                url,
                &format!(
                    "SELECT pid FROM pg_stat_activity WHERE state='active'
                       AND {blocker}=ANY(pg_blocking_pids(pid))
                       AND query LIKE '{prefix}%' ORDER BY pid LIMIT 1"
                ),
            );
            if !pid.is_empty() {
                return pid.parse().unwrap();
            }
            sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("missing blocked statement: {prefix} behind {blocker}"))
}

pub(super) async fn verify_orders(
    url: &str,
    (accounts, owner): (&PgAccounts, i64),
    storage: (&PgStorageRegistry, &S3PrivateStore, &ContentKek),
    publisher: &PgFreeAuthorPublisher<S3FreeChapterStore>,
) {
    let pool = accounts.pool();
    let books = PgPaidStorage::new(pool.clone());
    let checkout = PgCheckout::new(pool.clone());
    let scheduler = PgAuthoring::new(pool.clone());
    for opener_first in [true, false] {
        let label = if opener_first { "opener" } else { "buyer" };
        let (buyer, _) = user(accounts, &format!("opening-race-{label}@tor-ci.example")).await;
        let book = scalar(
            url,
            &format!(
                "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
                 VALUES('ci:opening-race-{label}','ru','Opening race','public',{owner},'basic') RETURNING id"
            ),
        );
        let chapter = scalar(
            url,
            &format!(
                "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
                 VALUES({book},1,'Opening race','public','paid',175) RETURNING id"
            ),
        );
        let object_id = if opener_first {
            "a18bf0c4-2026-4050-8354-000000000031"
        } else {
            "a18bf0c4-2026-4050-8354-000000000032"
        };
        let (edition, object) =
            write_encrypted_edition(storage, url, (chapter, 1, TEXT_V2, object_id)).await;
        books
            .attach_verified_and_publish(
                owner,
                book,
                edition,
                &object,
                PaidPublication::Publish {
                    expected_current: None,
                },
            )
            .await
            .unwrap();
        let original = books.encrypted_chapter(edition).await.unwrap().unwrap();
        let ciphertext = storage.1.get_verified(&original.object).await.unwrap();
        let now = scalar(
            url,
            "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
        );
        let mut tx = pool.begin().await.unwrap();
        PgAuthoring::persist_paid_opening_slot(&mut tx, book, 1, now / 60 * 60 - 60, 1)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        pg(
            url,
            &format!(
                "INSERT INTO book_paid_opening_execution_caps(book_id,policy_revision,enabled,remaining_openings)
                 VALUES({book},1,true,1);
                 INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency)
                 VALUES({buyer},600,'RUB')"
            ),
        );
        let claim = scheduler
            .claim_paid_opening_slot_at(now)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claim.book_id, book);
        let mut tx = pool.begin().await.unwrap();
        let reserved = PgPaidStorage::reserve_paid_opening_free_version(&mut tx, &claim, edition)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        publisher
            .stage_paid_opening_single_text(&claim, edition, reserved, TEXT_V2)
            .await
            .unwrap();
        let command = PurchaseCommand::new(
            PositiveId::new(buyer).unwrap(),
            WalletId::new(buyer).unwrap(),
            edition,
            MoneyMinor::new(175).unwrap(),
            IdempotencyKey::parse(&generate_session_token()).unwrap(),
        )
        .unwrap();
        let open = publisher.promote_paid_opening_single(&claim, edition, reserved);
        let buy = checkout.checkout_once(&command);
        let (published, purchase) = if opener_first {
            // Gate the cap row, reached only after the finalizer has the
            // Book and Slot locked and has fetched the exact MinIO bytes.
            let (gate, pid) = RowGate::hold(
                url,
                &format!(
                    "SELECT remaining_openings FROM book_paid_opening_execution_caps
                     WHERE book_id={book} AND policy_revision=1 FOR UPDATE"
                ),
                "1",
            );
            timeout(Duration::from_secs(30), async {
                tokio::join!(open, async {
                    let opener = waiting_for(
                        url,
                        pid,
                        "SELECT authorization_id FROM book_paid_opening_execution_caps",
                    )
                    .await;
                    let (purchase, ()) = tokio::join!(buy, async {
                        let checkout = waiting_for(url, opener, "SELECT b.id FROM books b").await;
                        assert_ne!(checkout, pid);
                        gate.release();
                    });
                    purchase
                })
            })
            .await
            .expect("opener-first checkout must terminate")
        } else {
            let (gate, pid) = RowGate::hold(
                url,
                &format!(
                    "SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer} FOR UPDATE"
                ),
                "600",
            );
            let (purchase, opened) = timeout(Duration::from_secs(30), async {
                tokio::join!(buy, async {
                    let checkout = waiting_for(url, pid, "SELECT balance_minor").await;
                    let (opened, ()) = tokio::join!(open, async {
                        let opener =
                            waiting_for(url, checkout, "SELECT id FROM books WHERE id=").await;
                        assert_ne!(opener, pid);
                        gate.release();
                    });
                    opened
                })
            })
            .await
            .expect("buyer-first opening must terminate");
            (opened, purchase)
        };
        assert_eq!(published.unwrap(), reserved.get());
        assert_eq!(
            pg(
                url,
                &format!(
                    "SELECT c.access_level,c.price_amount,p.version_id,cap.remaining_openings,
                       (SELECT count(*) FROM book_paid_opening_transition_receipts
                        WHERE chapter_id={chapter})
                     FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
                     JOIN book_paid_opening_execution_caps cap ON cap.book_id=c.book_id
                     WHERE c.id={chapter}",
                ),
            ),
            format!("free|0|{}|0|1", reserved.get())
        );
        let paid = edition.version_id.get();
        let free = reserved.get();
        let retained = if opener_first { 1 } else { 2 };
        assert_eq!(
            pg(
                url,
                &format!(
                    "SELECT logical_editions,reader_retained_editions,physical_materializations,
                            superseded_unpinned_materializations
                     FROM d001_chapter_logical_counts WHERE chapter_id={chapter}"
                ),
            ),
            format!("{retained}|{retained}|2|{}", 2 - retained)
        );
        let paid_pin = if opener_first { "f" } else { "t" };
        assert_eq!(
            pg(
                url,
                &format!(
                    "SELECT is_published_head,has_direct_purchase,is_logically_retained
                     FROM d001_chapter_materialization_roles
                     WHERE chapter_id={chapter} AND version_id IN ({paid},{free})
                     ORDER BY is_published_head"
                ),
            ),
            format!("f|{paid_pin}|{paid_pin}\nt|f|t")
        );
        if opener_first {
            assert!(matches!(purchase, Err(CheckoutError::Inaccessible)));
            assert_eq!(money_snapshot(url, buyer), "600|0|0|0");
        } else {
            assert_eq!(purchase.unwrap().pinned, edition);
            let version = edition.version_id.get();
            let snapshot = pg(
                url,
                &format!(
                    "SELECT w.balance_minor,f.version_id,l.active_version_id
                     FROM reader_wallet_accounts w
                     JOIN chapter_purchase_facts f ON f.user_id=w.user_id
                     JOIN library_purchased_chapters l ON l.purchase_id=f.id
                     WHERE w.user_id={buyer} AND f.chapter_id={chapter}"
                ),
            );
            assert_eq!(snapshot, format!("425|{version}|{version}"));
            let archived = books.encrypted_chapter(edition).await.unwrap().unwrap();
            assert_eq!(
                storage.1.get_verified(&archived.object).await.unwrap(),
                ciphertext
            );
        }
    }
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_CHECKOUT_BOTH_REAL_BOOK_LOCK_ORDERS_OK"
    )
    .unwrap();
}
