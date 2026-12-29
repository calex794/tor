use super::*;

// Compare the candidate-first hint with the former live join before and after
// changes to publication authority, including exclusion of the current book.
#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn live_candidate_hint_matches_join_across_authority_changes() {
    let f = Fixture::new().await;
    let book = f.book("hint-authority", "basic").await;
    let other = f.book("hint-other", "basic").await;
    let slot = PromotionSlot::BookDetailRelated;
    let active = f.active(book, slot, 1).await;
    let _draft = f.create(other, slot, 3).await;
    for phase in 0..4 {
        if phase == 1 || phase == 2 {
            sqlx::query("UPDATE books SET admin_hold=$2 WHERE id=$1")
                .bind(book)
                .bind(phase == 1)
                .execute(&f.pool)
                .await
                .unwrap();
        } else if phase == 3 {
            f.act(&active, Action::Pause, 4).await.unwrap();
        }
        for host in [None, Some(book), Some(other)] {
            let expected: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM editorial_campaigns c
                 JOIN rec_materializable_books b ON b.id=c.book_id
                 WHERE c.slot=$1 AND c.status='active'
                   AND c.starts_at<=now() AND c.ends_at>now()
                   AND ($2::bigint IS NULL OR c.book_id<>$2))",
            )
            .bind(slot.as_str())
            .bind(host)
            .fetch_one(&f.pool)
            .await
            .unwrap();
            assert_eq!(
                f.store.has_live_candidates(slot, host).await.unwrap(),
                expected
            );
            if (phase == 0 || phase == 2) && host != Some(book) {
                assert!(expected, "visible active campaign must remain discoverable");
            }
        }
    }
    f.clean().await;
}
