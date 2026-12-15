//! FLOW-NEXT: mixed occurrence authority against the real legacy HTTP collector.
//! This is an independent test boundary, not a production compact endpoint.
use super::*;
use std::collections::BTreeMap;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tor_ads::{
    domain::editorial::{
        Action, Administrator, CampaignSpec, Command as EditorialCommand, Receipt,
    },
    repositories::editorial::PgEditorial,
    services::editorial::Editorial,
};

#[path = "../../../recommendations/tests/flow_next_page_model.rs"]
mod page_model;

type Totals = BTreeMap<(&'static str, i64, &'static str), (i64, i64)>;

async fn command(
    store: &PgEditorial,
    admin: &Administrator,
    action: Action,
    receipt: &Receipt,
) -> Receipt {
    Editorial::new(store)
        .execute(
            admin,
            &generate_session_token(),
            &EditorialCommand {
                action,
                campaign_id: Some(receipt.campaign_id),
                expected_revision: receipt.revision,
                details: None,
            },
        )
        .await
        .unwrap()
}

async fn campaign(
    store: &PgEditorial,
    admin: &Administrator,
    book: i64,
    slot: PromotionSlot,
) -> Receipt {
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let draft = Editorial::new(store)
        .execute(
            admin,
            &generate_session_token(),
            &EditorialCommand {
                action: Action::Create,
                campaign_id: None,
                expected_revision: 0,
                details: Some(CampaignSpec {
                    book_id: book,
                    slot,
                    starts_at: (now - time::Duration::minutes(1)).format(&Rfc3339).unwrap(),
                    ends_at: (now + time::Duration::hours(1)).format(&Rfc3339).unwrap(),
                    priority: 20,
                    daily_view_target: None,
                }),
            },
        )
        .await
        .unwrap();
    command(store, admin, Action::Activate, &draft).await
}

fn card(book: i64, slot: PromotionSlot, receipt: &Receipt) -> CardObservation {
    CardObservation {
        book_id: book,
        surface: slot.surface(),
        editorial: Some(EditorialPlacement {
            campaign_id: receipt.campaign_id,
            revision: receipt.revision,
            slot,
        }),
    }
}

async fn register(f: &Fixture, cards: &[CardObservation]) -> Vec<String> {
    let proofs: Vec<_> = cards
        .iter()
        .map(|&card| f.issuer.issue(card).unwrap())
        .collect();
    for (proof, card) in proofs.iter().zip(cards) {
        for _ in 0..100 {
            if f.store.describe(proof).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(f.store.describe(proof).await.unwrap().card, *card);
    }
    proofs
}

async fn check(
    f: &Fixture,
    store: &PgEditorial,
    cards: &[CardObservation],
    proofs: &[String],
    visible: bool,
    expected: u128,
) {
    // Reuse the canonical compact codec. The public/basic anonymous fixture's
    // book visibility is an independent scenario input, not a replacement ACL.
    let manifest = page_model::pack(cards).unwrap();
    let decoded = page_model::unpack(&manifest).unwrap();
    assert_eq!(decoded, cards);
    assert_eq!(proofs.len(), decoded.len());
    let mut compact = 0_u128;
    let mut legacy = 0_u128;
    for (index, (card, proof)) in decoded.iter().zip(proofs).enumerate() {
        let bit = 1_u128 << index;
        let allowed = card.editorial.is_none() || store.allowed(card).await.unwrap();
        if allowed && visible {
            compact |= bit;
        }
        let response = f
            .send(
                "POST",
                API,
                "",
                ORIGIN,
                &payload(proof, "click").to_string(),
            )
            .await;
        let status = if expected & bit != 0 {
            legacy |= bit;
            StatusCode::NO_CONTENT
        } else {
            StatusCode::FORBIDDEN
        };
        private(&response, status);
    }
    assert_eq!(compact, expected);
    assert_eq!(legacy, compact);
}

fn accumulate(totals: &mut Totals, cards: &[CardObservation], accepted: u128) {
    for (index, card) in cards.iter().enumerate() {
        let (campaign, slot) = card
            .editorial
            .map_or((0, ""), |e| (e.campaign_id, e.slot.as_str()));
        let total = totals
            .entry((card.surface.as_str(), campaign, slot))
            .or_default();
        total.0 += 1;
        total.1 += i64::from(accepted & (1_u128 << index) != 0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn compact_mixed_occurrences_match_live_editorial_http_authority() {
    let f = Fixture::with_editorial_guard(true).await;
    sql(
        &f.url,
        &format!(
            "INSERT INTO account_roles(user_id,role) VALUES({},'administrator')",
            f.actor
        ),
    );
    let catalog = PgCatalog::connect(&f.url).await.unwrap();
    let store = PgEditorial::new(catalog.pool());
    let admin = Administrator {
        user_id: f.actor,
        session_digest: session_token_digest(f.cookie.strip_prefix("tor-dev-session=").unwrap()),
    };
    let mut receipts = Vec::new();
    for slot in PromotionSlot::ALL {
        receipts.push(campaign(&store, &admin, f.book, slot).await);
    }
    let organic = CardObservation {
        book_id: f.book,
        surface: ExposureSurface::Home,
        editorial: None,
    };
    let mut stale = card(f.book, PromotionSlot::ALL[0], &receipts[0]);
    stale.editorial.as_mut().unwrap().revision -= 1;
    let wrong_slot = card(f.book, PromotionSlot::ALL[0], &receipts[1]);
    // The same book at distinct organic and editorial occurrences is not a set.
    let cards = vec![
        organic,
        card(f.book, PromotionSlot::ALL[0], &receipts[0]),
        card(f.book, PromotionSlot::ALL[1], &receipts[1]),
        organic,
        card(f.book, PromotionSlot::ALL[2], &receipts[2]),
        card(f.book, PromotionSlot::ALL[3], &receipts[3]),
        stale,
        wrong_slot,
    ];
    let mut totals = Totals::new();
    let initial = register(&f, &cards).await;
    let after_pause = register(&f, &cards).await;
    let after_resume = register(&f, &cards).await;
    let on_hold = register(&f, &cards).await;
    check(&f, &store, &cards, &initial, true, 0x3f).await;
    accumulate(&mut totals, &cards, 0x3f);

    let paused = command(&store, &admin, Action::Pause, &receipts[0]).await;
    check(&f, &store, &cards, &after_pause, true, 0x3d).await;
    accumulate(&mut totals, &cards, 0x3d);

    let resumed = command(&store, &admin, Action::Activate, &paused).await;
    check(&f, &store, &cards, &after_resume, true, 0x3d).await;
    accumulate(&mut totals, &cards, 0x3d);

    let mut refreshed = cards.clone();
    refreshed[1] = card(f.book, PromotionSlot::ALL[0], &resumed);
    let fresh_proofs = register(&f, &refreshed).await;
    check(&f, &store, &refreshed, &fresh_proofs, true, 0x3f).await;
    accumulate(&mut totals, &refreshed, 0x3f);

    sql(
        &f.url,
        &format!("UPDATE books SET admin_hold=true WHERE id={}", f.book),
    );
    check(&f, &store, &cards, &on_hold, false, 0).await;
    accumulate(&mut totals, &cards, 0);
    let expected = totals
        .into_iter()
        .map(|((surface, campaign, slot), (opportunities, clicks))| {
            format!("{surface}|{campaign}|{slot}|{opportunities}|{clicks}|0|{clicks}|0")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let actual = sql(
        &f.url,
        &format!(
            "SELECT surface||'|'||campaign_id||'|'||slot||'|'||sum(opportunities)||'|'||
                    sum(rendered)||'|'||sum(views)||'|'||sum(clicks)||'|'||sum(replayed)
             FROM flow_observation_hourly WHERE book_id={}
             GROUP BY surface,campaign_id,slot ORDER BY surface,campaign_id,slot",
            f.book
        ),
    );
    assert_eq!(actual, expected);
    println!("FLOW_NEXT_EDITORIAL_ORACLE_OK occurrences=40 scenarios=5 slots=4");
    f.cleanup().await;
}
