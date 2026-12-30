//! FLOW-NEXT: mixed occurrence authority against the real legacy HTTP collector.
//! This is an independent test boundary, not a production compact endpoint.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tor_ads::{
    domain::editorial::{
        Action, Administrator, CampaignSpec, Command as EditorialCommand, Receipt,
    },
    repositories::editorial::PgEditorial,
    services::editorial::Editorial,
};

use tor_recommendations::{
    domain::{
        exposure::ExposureError,
        flow_engine::witness::{Key, Keyring, Tag},
    },
    repositories::exposure::{EngineReceipt, PgFlowEngine},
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
    sql(
        &f.url,
        &format!("UPDATE books SET admin_hold=false WHERE id={}", f.book),
    );
    check_engine(&f, &catalog, &admin, &store, &resumed).await;
    f.cleanup().await;
}

async fn check_engine(
    f: &Fixture,
    catalog: &PgCatalog,
    admin: &Administrator,
    store: &PgEditorial,
    active: &Receipt,
) {
    let pool = catalog.pool();
    let epoch = sql(
        &f.url,
        "SELECT max(epoch) FROM flow_observation_epochs WHERE NOT retired",
    )
    .parse::<i64>()
    .unwrap();
    let engine = PgFlowEngine::new(pool);
    let key = Key::new(1, [5; 32]).unwrap();
    let keys = Keyring::new(key.clone(), None).unwrap();
    let ad = card(f.book, PromotionSlot::ALL[0], active);
    let mut stale = ad;
    stale.editorial.as_mut().unwrap().revision -= 1;
    let organic = CardObservation {
        book_id: f.book,
        surface: ExposureSurface::Home,
        editorial: None,
    };
    assert_eq!(
        engine.register_mixed(&keys, &[organic, stale], epoch).await,
        Err(ExposureError::Forbidden)
    );
    let runtime = f
        .runtime
        .clone()
        .with_compact_engine(Keyring::new(key, None).unwrap());
    let (compact, tag) = trial_home_tag(runtime.clone(), [organic, ad, ad]).await;
    let digest: Tag = Sha256::digest(tag).into();
    assert_eq!(
        sql(
            &f.url,
            &format!(
                "SELECT count(*) FROM flow_engine_shadow_links WHERE page=decode('{}','hex')",
                hex::encode(digest)
            )
        ),
        "3"
    );
    let mut frame = vec![1, 3, 1, 0];
    frame.extend_from_slice(&tag);
    frame.extend_from_slice(&[0, 0, 7]); // Click all three, no synthesized views.
    check_compact_rejections(&f.app, &compact, &frame).await;
    check_reading_protocol_isolation(&compact, tag).await;
    private(
        &send_compact(&compact, ORIGIN, &frame).await,
        StatusCode::NO_CONTENT,
    );
    assert_eq!(
        engine.append_mixed(&keys, &frame, None, epoch).await,
        Ok(EngineReceipt::Existing([0, 0, 7]))
    );
    assert_eq!(
        engine
            .append_shadow(&keys, &frame, None, epoch, false)
            .await,
        Ok(EngineReceipt::Existing([0, 0, 7]))
    );
    frame[2] = 3;
    assert_eq!(
        engine
            .append_shadow(&keys, &frame, None, epoch, false)
            .await,
        Ok(EngineReceipt::Stored([0, 0, 1]))
    );
    frame[2] = 1;
    command(store, admin, Action::Pause, active).await;
    private(
        &send_compact(&compact, ORIGIN, &frame).await,
        StatusCode::NO_CONTENT,
    );
    assert_eq!(
        engine.append_mixed(&keys, &frame, None, epoch).await,
        Ok(EngineReceipt::Existing([0, 0, 7]))
    );
    frame[38] = 3;
    private(
        &send_compact(&compact, ORIGIN, &frame).await,
        StatusCode::CONFLICT,
    );
    assert_eq!(
        engine.append_mixed(&keys, &frame, None, epoch).await,
        Ok(EngineReceipt::Conflict)
    );
    frame[2] = 2;
    frame[38] = 7;
    private(
        &send_compact(&compact, ORIGIN, &frame).await,
        StatusCode::NO_CONTENT,
    );
    assert_eq!(
        engine.append_mixed(&keys, &frame, None, epoch).await,
        Ok(EngineReceipt::Existing([0, 0, 1]))
    );
    let worker = runtime.spawn_compact_worker().expect("trial enabled");
    // All test HTTP operations above have returned; this fixture sends no new
    // callbacks after requesting the worker to stop.
    assert!(worker.shutdown_after_http_drained().await);
    assert_eq!(
        sql(
            &f.url,
            &format!(
                "SELECT campaign_id||'|'||slot||'|'||opportunities||'|'||clicks
                 FROM flow_engine_hourly WHERE book_id={} ORDER BY campaign_id",
                f.book
            ),
        ),
        format!("0||1|1\n{}|home_promo_strip|2|2", active.campaign_id)
    );
    clean_engine(f, tag);

    let legacy = f.proof().await;
    private(
        &f.send(
            "POST",
            API,
            "",
            ORIGIN,
            &payload(&legacy, "click").to_string(),
        )
        .await,
        StatusCode::NO_CONTENT,
    );
}

async fn trial_home_tag(runtime: Runtime, cards: [CardObservation; 3]) -> (Router, Tag) {
    let home = move |axum::Extension(issuer): axum::Extension<Arc<dyn ObservationIssuer>>| async move {
        let mut html = "<html><head></head><body>".to_owned();
        for card in cards {
            let proof = issuer.issue(card).expect("live trusted renderer issuer");
            html.push_str(&format!("<article data-flow-proof=\"{proof}\"></article>"));
        }
        html.push_str("</body></html>");
        axum::response::Html(html)
    };
    let app = runtime.attach(Router::new().route("/", axum::routing::get(home)));
    let response = app
        .clone()
        .oneshot(Request::get("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let bytes = to_bytes(response.into_body(), 32 * 1024).await.unwrap();
    let html = std::str::from_utf8(&bytes).unwrap();
    let (marker, rest) = html
        .split_once("<meta name=\"tor-flow-page\" content=\"")
        .expect("compact witness missing; inspect the CI compact marker omission reason")
        .1
        .split_once('"')
        .unwrap();
    assert!(rest.starts_with(" data-cards=\"3\">"));
    assert!(html.contains("/assets/flow-observations.js"));
    let tag = URL_SAFE_NO_PAD.decode(marker).unwrap().try_into().unwrap();
    (app, tag)
}

async fn check_compact_rejections(legacy: &Router, compact: &Router, frame: &[u8]) {
    private(
        &send_compact(legacy, ORIGIN, frame).await,
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
    );
    private(
        &send_compact(compact, "http://127.0.0.1:3110", frame).await,
        StatusCode::FORBIDDEN,
    );
    private(
        &send_compact(compact, ORIGIN, &[0; 597]).await,
        StatusCode::PAYLOAD_TOO_LARGE,
    );
    private(
        &send_compact(compact, ORIGIN, &[]).await,
        StatusCode::BAD_REQUEST,
    );
}

// A real page tag is not a reading grant. The disabled v3 path must not
// enter the v1 database admission path or emit a success acknowledgement.
async fn check_reading_protocol_isolation(compact: &Router, tag: Tag) {
    use tor_recommendations::domain::flow_engine::reading_session::{
        transport::SignedFrame, ReadingFrame,
    };
    let frame = ReadingFrame::new(30, 5, 1, 0x8001).unwrap();
    let bytes = SignedFrame { tag, frame }.encode();
    private(
        &send_compact(compact, ORIGIN, &bytes).await,
        StatusCode::FORBIDDEN,
    );
    private(
        &send_compact(compact, ORIGIN, &bytes[..51]).await,
        StatusCode::BAD_REQUEST,
    );
    private(
        &send_compact(compact, "http://127.0.0.1:3110", &bytes).await,
        StatusCode::FORBIDDEN,
    );
}

async fn send_compact(app: &Router, origin: &str, frame: &[u8]) -> Response {
    app.clone()
        .oneshot(
            Request::post(API)
                .header(header::ORIGIN, origin)
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header("x-tor-observation", "1")
                .body(Body::from(frame.to_vec()))
                .unwrap(),
        )
        .await
        .unwrap()
}

fn clean_engine(f: &Fixture, tag: Tag) {
    let digest: Tag = Sha256::digest(tag).into();
    let shard = digest[0] % 16;
    let hex = hex::encode(digest);
    let book = f.book;
    sql(
        &f.url,
        &format!(
            "BEGIN;
             DELETE FROM flow_engine_receipts WHERE page=decode('{hex}','hex');
             DELETE FROM flow_engine_pages WHERE digest=decode('{hex}','hex');
             UPDATE flow_engine_capacity SET live_cards=live_cards-3 WHERE shard={shard};
             DELETE FROM flow_engine_hourly WHERE book_id={book};
             COMMIT"
        ),
    );
}
