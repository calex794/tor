//! Explicit book choices are account settings, independent of optional analytics.
//! Real A/F HTTP and PostgreSQL; no fake preference store or disabled ACL.
#![forbid(unsafe_code)]
#[path = "recommendation_preferences_http_pg/fixtures.rs"]
mod fixtures;

use axum::{http::StatusCode, response::Response};
use fixtures::*;
#[path = "recommendation_preferences_http_pg/contextual.rs"]
mod contextual;
#[path = "support/isolated_env.rs"]
mod isolated_env;
#[path = "support/collection_retirement.rs"]
mod retirement;
use retirement::{assert_current_schema, optional_snapshot};
use serde_json::{json, Value};
use tor_accounts::services::security::generate_session_token;

async fn receipt(response: Response, revision: i64, hidden: bool) {
    private(&response, StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body["revision"], revision);
    assert_eq!(body["hidden"], hidden);
}

async fn conflict(response: Response, code: &str) {
    private(&response, StatusCode::CONFLICT);
    assert_eq!(json(response).await["error"]["code"], code);
}

fn consent_form(actor: &Actor, enabled: bool, revision: i64, key: &str) -> String {
    format!(
        "enabled={}&expected_revision={revision}&command_key={key}&csrf_token={}",
        if enabled { "1" } else { "" },
        actor.csrf
    )
}

async fn feed(h: &Harness, actor: &Actor) -> Value {
    let response = h.get(actor, "/api/v1/recommendations?limit=20").await;
    private(&response, StatusCode::OK);
    json(response).await
}

fn contains_book(feed: &Value, book: i64) -> bool {
    let book_id = book.to_string();
    feed["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["book_id"].as_str() == Some(book_id.as_str()))
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn explicit_choice_without_subject_has_real_replay_cas_and_actor_isolation() {
    if !fixtures::isolated_ready(
        "explicit_choice_without_subject_has_real_replay_cas_and_actor_isolation",
        true,
    ) {
        return;
    }
    let h = Harness::new(true).await;
    let actor = &h.actor;
    let auth = (ORIGIN, actor.csrf.as_str());
    h.assert_no_analytics_subject(actor);
    let offered = feed(&h, actor).await;
    let book_id = h.book.to_string();
    let card = offered["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["book_id"].as_str() == Some(book_id.as_str()))
        .unwrap();
    assert_eq!(card["feedback_revision"], 0);
    assert!(card["ticket"].is_null());
    h.assert_no_analytics_subject(actor);

    let hide = choice(h.book, true, 0);
    let hide_key = generate_session_token();
    receipt(h.feedback(actor, &hide, &hide_key, auth).await, 1, true).await;
    let state = h.preference(actor);
    let command = h.command(actor, &hide_key);
    assert_eq!(state["hidden"], true);
    assert_eq!(state["revision"], 1);
    h.assert_no_analytics_subject(actor);

    let settings = h.get(actor, "/me/settings?tab=exclusions").await;
    private(&settings, StatusCode::OK);
    let html = text(settings).await;
    assert!(html.contains("он не включает учёт посещений и чтения"));
    assert!(!html.contains("action=\"/me/recommendations/consent\""));
    assert!(!html.contains("data-flow-consent"));
    assert!(html.contains("&lt;script&gt;fixture&lt;/script&gt;"));
    assert!(!html.contains("<script>fixture</script>"));
    assert_eq!(h.preference(actor), state, "GET must not renew the TTL");
    assert!(!contains_book(&feed(&h, actor).await, h.book));
    assert!(contains_book(&feed(&h, &h.other).await, h.book));

    receipt(h.feedback(actor, &hide, &hide_key, auth).await, 1, true).await;
    assert_eq!(h.preference(actor), state);
    assert_eq!(h.command(actor, &hide_key), command);

    conflict(
        h.feedback(actor, &choice(h.book, false, 1), &hide_key, auth)
            .await,
        "IDEMPOTENCY_CONFLICT",
    )
    .await;
    conflict(
        h.feedback(actor, &hide, &generate_session_token(), auth)
            .await,
        "VERSION_CONFLICT",
    )
    .await;
    assert_eq!(h.preference(actor), state);

    // The same key belongs to the other actor's namespace, never to this actor.
    receipt(
        h.feedback(&h.other, &hide, &hide_key, (ORIGIN, &h.other.csrf))
            .await,
        1,
        true,
    )
    .await;
    assert_eq!(h.preference(actor), state);
    assert_eq!(h.preference(&h.other)["hidden"], true);
    h.assert_no_analytics_subject(&h.other);
    let forged = json!({
        "book_id": h.book.to_string(),
        "choice": "clear",
        "expected_revision": 1,
        "user_id": h.other.id,
    });
    private(
        &h.feedback(actor, &forged, &generate_session_token(), auth)
            .await,
        StatusCode::UNPROCESSABLE_ENTITY,
    );
    assert_eq!(h.preference(&h.other)["hidden"], true);

    receipt(
        h.feedback(
            actor,
            &choice(h.book, false, 1),
            &generate_session_token(),
            auth,
        )
        .await,
        2,
        false,
    )
    .await;
    let cleared = h.preference(actor);
    receipt(h.feedback(actor, &hide, &hide_key, auth).await, 1, true).await;
    assert_eq!(
        h.preference(actor),
        cleared,
        "replaying a committed hide must not reverse the later clear"
    );
    assert_eq!(json(h.get(actor, FEEDBACK).await).await, json!([]));
    assert_eq!(h.preference(&h.other)["hidden"], true);
    assert!(contains_book(&feed(&h, actor).await, h.book));
    h.assert_no_analytics_subject(actor);
    h.cleanup();
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn explicit_choice_survives_database_retirement_and_old_client_commands() {
    if !fixtures::isolated_ready(
        "explicit_choice_survives_database_retirement_and_old_client_commands",
        true,
    ) {
        return;
    }
    let h = Harness::new(true).await;
    let actor = &h.actor;
    let auth = (ORIGIN, actor.csrf.as_str());
    assert_current_schema(&h.url);
    h.assert_no_analytics_subject(actor);
    let scope = optional_snapshot(&h.url, actor.id);
    let hide_key = generate_session_token();
    let hide = choice(h.book, true, 0);
    receipt(h.feedback(actor, &hide, &hide_key, auth).await, 1, true).await;
    let preference = h.preference(actor);
    let command = h.command(actor, &hide_key);
    let head_sql = format!(
        "SELECT feedback_epoch FROM rec_preference_accounts WHERE user_id={}",
        actor.id
    );
    let epoch = h.sql(&head_sql);
    assert_eq!(optional_snapshot(&h.url, actor.id), scope);
    for endpoint in [
        "/me/recommendations/consent",
        "/me/recommendations/flow-consent",
    ] {
        for enabled in [false, true] {
            // Even a previously used preference key is not consumed by a
            // tombstone; no consent revision, preference or receipt changes.
            let response = h
                .form(actor, endpoint, &consent_form(actor, enabled, 7, &hide_key))
                .await;
            private(&response, StatusCode::GONE);
            assert_eq!(json(response).await["error"]["code"], "COLLECTION_RETIRED");
            assert_eq!(optional_snapshot(&h.url, actor.id), scope);
            assert_eq!(h.preference(actor), preference);
            assert_eq!(h.command(actor, &hide_key), command);
            assert_eq!(h.sql(&head_sql), epoch);
        }
    }
    let hidden = h.get(actor, FEEDBACK).await;
    private(&hidden, StatusCode::OK);
    let hidden = json(hidden).await;
    assert_eq!(hidden.as_array().unwrap().len(), 1);
    assert_eq!(hidden[0]["book_id"], h.book.to_string());
    assert_eq!(hidden[0]["revision"], 1);
    assert!(!contains_book(&feed(&h, actor).await, h.book));
    assert!(contains_book(&feed(&h, &h.other).await, h.book));
    h.assert_no_analytics_subject(&h.other);
    let settings = text(h.get(actor, "/me/settings?tab=exclusions").await).await;
    assert!(!settings.contains("data-flow-consent"));
    assert!(!settings.contains("/me/recommendations/consent"));
    assert!(!settings.contains("data-rec-ticket"));
    receipt(h.feedback(actor, &hide, &hide_key, auth).await, 1, true).await;
    assert_eq!(h.preference(actor), preference);
    assert_eq!(h.command(actor, &hide_key), command);
    assert_eq!(optional_snapshot(&h.url, actor.id), scope);
    h.cleanup();
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn preferences_keep_origin_csrf_live_acl_and_work_with_operator_collection_off() {
    if !fixtures::isolated_ready(
        "preferences_keep_origin_csrf_live_acl_and_work_with_operator_collection_off",
        false,
    ) {
        return;
    }
    let h = Harness::new(false).await;
    let actor = &h.actor;
    let hide = choice(h.book, true, 0);
    let key = generate_session_token();
    private(
        &h.feedback(actor, &hide, &key, ("https://wrong.invalid", &actor.csrf))
            .await,
        StatusCode::FORBIDDEN,
    );
    private(
        &h.feedback(actor, &hide, &key, (ORIGIN, &generate_session_token()))
            .await,
        StatusCode::FORBIDDEN,
    );
    private(
        &h.send(
            "POST",
            FEEDBACK,
            &format!("tor-dev-csrf={}", actor.csrf),
            (ORIGIN, &actor.csrf),
            &hide.to_string(),
            Some(&key),
        )
        .await,
        StatusCode::UNAUTHORIZED,
    );
    assert_eq!(
        h.sql(&format!(
            "SELECT count(*) FROM rec_book_preferences WHERE user_id={}",
            actor.id
        )),
        "0"
    );
    receipt(
        h.feedback(actor, &hide, &key, (ORIGIN, &actor.csrf)).await,
        1,
        true,
    )
    .await;
    let settings = h.get(actor, "/me/settings?tab=exclusions").await;
    private(&settings, StatusCode::OK);
    assert!(text(settings).await.contains("Вернуть в рекомендации"));
    h.assert_no_analytics_subject(actor);

    h.sql(&format!(
        "UPDATE books SET admin_hold=true WHERE id={}",
        h.book
    ));
    let hidden = h.get(actor, FEEDBACK).await;
    private(&hidden, StatusCode::OK);
    assert_eq!(json(hidden).await, json!([]));
    let settings = text(h.get(actor, "/me/settings?tab=exclusions").await).await;
    assert!(!settings.contains("Preference &amp;"));
    private(
        &h.feedback(
            &h.other,
            &hide,
            &generate_session_token(),
            (ORIGIN, &h.other.csrf),
        )
        .await,
        StatusCode::NOT_FOUND,
    );
    // Clearing an already chosen preference is still allowed after visibility
    // is revoked, without disclosing the now hidden book's title.
    receipt(
        h.feedback(
            actor,
            &choice(h.book, false, 1),
            &generate_session_token(),
            (ORIGIN, &actor.csrf),
        )
        .await,
        2,
        false,
    )
    .await;
    h.sql(&format!(
        "UPDATE users SET account_state='suspended' WHERE id={}",
        actor.id
    ));
    private(&h.get(actor, FEEDBACK).await, StatusCode::UNAUTHORIZED);
    private(
        &h.feedback(
            actor,
            &choice(h.book, true, 2),
            &generate_session_token(),
            (ORIGIN, &actor.csrf),
        )
        .await,
        StatusCode::UNAUTHORIZED,
    );
    assert_eq!(h.preference(actor)["hidden"], false);
    h.assert_no_analytics_subject(actor);
    h.assert_no_analytics_subject(&h.other);
    h.cleanup();
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn explicit_topic_form_is_private_and_exclusions_are_account_scoped() {
    if !fixtures::isolated_ready(
        "explicit_topic_form_is_private_and_exclusions_are_account_scoped",
        true,
    ) {
        return;
    }
    let h = Harness::new(true).await;
    let actor = &h.actor;
    h.sql(&format!(
        "UPDATE books SET tags=ARRAY['home-blocked-topic'] WHERE id={}",
        h.book
    ));
    let settings = h.get(actor, "/me/settings?tab=recommendations").await;
    private(&settings, StatusCode::OK);
    let html = text(settings).await;
    assert!(html.contains("action=\"/me/recommendations/topics\""));
    assert_eq!(
        h.sql(&format!(
            "SELECT count(*) FROM rec_topic_preferences WHERE user_id={}",
            actor.id
        )),
        "0"
    );
    assert!(contains_book(&feed(&h, actor).await, h.book));
    let form = format!(
        "expected_revision=0&csrf_token={}&preferred_genres=Fantasy&preferred_tags=System&preferred_fandoms=Marvel&excluded_genres=&excluded_tags=home-blocked-topic&excluded_fandoms=",
        actor.csrf
    );
    let endpoint = "/me/recommendations/topics";
    private(
        &h.form(actor, endpoint, &form.replace(&actor.csrf, "invalid"))
            .await,
        StatusCode::FORBIDDEN,
    );
    private(&h.form(actor, endpoint, &form).await, StatusCode::SEE_OTHER);
    private(&h.form(actor, endpoint, &form).await, StatusCode::CONFLICT);
    assert!(!contains_book(&feed(&h, actor).await, h.book));
    assert!(contains_book(&feed(&h, &h.other).await, h.book));
    let saved = h.get(actor, "/me/settings?tab=exclusions").await;
    private(&saved, StatusCode::OK);
    let html = text(saved).await;
    assert!(html.contains(">Marvel</textarea>"));
    assert!(html.contains(">home-blocked-topic</textarea>"));
    let preferred = h.get(actor, "/me/settings?tab=recommendations").await;
    private(&preferred, StatusCode::OK);
    let preferred = text(preferred).await;
    assert!(preferred.contains("id=\"rec-preferred_fandoms\""));
    assert!(preferred.contains("<textarea hidden name=\"excluded_tags\">home-blocked-topic</textarea>"));
    assert!(!preferred.contains("id=\"rec-excluded_tags\""));
    let exclusions = h.get(actor, "/me/settings?tab=exclusions").await;
    private(&exclusions, StatusCode::OK);
    let exclusions = text(exclusions).await;
    assert!(exclusions.contains("id=\"rec-excluded_tags\""));
    assert!(exclusions.contains("<textarea hidden name=\"preferred_fandoms\">Marvel</textarea>"));
    assert!(exclusions.contains("id=\"excluded-books\""));
    assert!(!exclusions.contains("id=\"rec-preferred_fandoms\""));
    assert!(!text(h.get(&h.other, "/me/settings?tab=exclusions").await)
        .await
        .contains(">home-blocked-topic</textarea>"));

    // Public handle resolves to a stable account ID. Raw IDs cannot add an
    // undisclosed account, and a stale or older form cannot erase the choice.
    let handle = format!("owner{}", h.other.id);
    h.sql(&format!(
        "INSERT INTO account_settings(user_id,handle) VALUES({},'{}')
         ON CONFLICT(user_id) DO UPDATE SET handle=EXCLUDED.handle",
        h.other.id, handle
    ));
    let next = form.replace("expected_revision=0", "expected_revision=1");
    let raw = format!("{next}&excluded_owners=id%3A{}", h.other.id);
    private(
        &h.form(actor, endpoint, &raw).await,
        StatusCode::BAD_REQUEST,
    );
    let named = format!("{next}&excluded_owners=%40{handle}");
    private(
        &h.form(actor, endpoint, &named).await,
        StatusCode::SEE_OTHER,
    );
    assert_eq!(
        h.sql(&format!(
            "SELECT excluded_owner_ids::text FROM rec_topic_preferences WHERE user_id={}",
            actor.id
        )),
        format!("{{{}}}", h.other.id)
    );
    let saved = text(h.get(actor, "/me/settings?tab=exclusions").await).await;
    assert!(saved.contains(&format!(">id:{}</textarea>", h.other.id)));
    assert!(saved.contains(&format!("@{handle}")));
    let own_handle = format!("owner{}", actor.id);
    h.sql(&format!(
        "INSERT INTO account_settings(user_id,handle) VALUES({},'{}')
         ON CONFLICT(user_id) DO UPDATE SET handle=EXCLUDED.handle",
        actor.id, own_handle
    ));
    let second = next.replace("expected_revision=1", "expected_revision=2");
    let invalid = format!(
        "{second}&excluded_owners=%40{own_handle}%0A%40missing{}",
        actor.id
    );
    private(
        &h.form(actor, endpoint, &invalid).await,
        StatusCode::BAD_REQUEST,
    );
    assert_eq!(
        h.sql(&format!(
            "SELECT revision FROM rec_topic_preferences WHERE user_id={}",
            actor.id
        )),
        "2"
    );
    let mixed = format!(
        "{second}&excluded_owners=id%3A{}%0A%40{}%0A%40{handle}",
        h.other.id,
        own_handle.to_ascii_uppercase()
    );
    private(
        &h.form(actor, endpoint, &mixed).await,
        StatusCode::SEE_OTHER,
    );
    let mut ids = [actor.id, h.other.id];
    ids.sort_unstable();
    assert_eq!(
        h.sql(&format!(
            "SELECT excluded_owner_ids::text FROM rec_topic_preferences WHERE user_id={}",
            actor.id
        )),
        format!("{{{},{}}}", ids[0], ids[1])
    );
    let saved = text(h.get(actor, "/me/settings?tab=exclusions").await).await;
    assert!(saved.contains(&format!("@{own_handle}")));
    assert!(saved.contains(&format!("@{handle}")));
    private(
        &h.form(
            actor,
            endpoint,
            &next.replace("expected_revision=1", "expected_revision=3"),
        )
        .await,
        StatusCode::SEE_OTHER,
    );
    assert_eq!(
        h.sql(&format!(
            "SELECT cardinality(excluded_owner_ids) FROM rec_topic_preferences WHERE user_id={}",
            actor.id
        )),
        "2"
    );
    let clear = format!(
        "{}&excluded_owners=",
        next.replace("expected_revision=1", "expected_revision=4")
    );
    private(
        &h.form(actor, endpoint, &clear).await,
        StatusCode::SEE_OTHER,
    );
    assert_eq!(
        h.sql(&format!(
            "SELECT cardinality(excluded_owner_ids) FROM rec_topic_preferences WHERE user_id={}",
            actor.id
        )),
        "0"
    );
    h.sql(&format!(
        "UPDATE books SET fandoms=ARRAY['FixtureFandom'] WHERE id={}",
        h.book
    ));
    let html = text(h.get(actor, "/me/settings?tab=recommendations").await).await;
    assert!(html.contains("name=\"add_preferred_fandoms\""));
    let chosen = format!(
        "{}&add_preferred_fandoms=FixtureFandom",
        next.replace("expected_revision=1", "expected_revision=5")
    );
    private(
        &h.form(actor, endpoint, &chosen).await,
        StatusCode::SEE_OTHER,
    );
    assert_eq!(
        h.sql(&format!(
            "SELECT preferred_fandoms::text FROM rec_topic_preferences WHERE user_id={}",
            actor.id
        )),
        "{FixtureFandom,Marvel}"
    );
    h.assert_no_analytics_subject(actor);
    h.cleanup();
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_latest_respects_reader_exclusions_without_changing_public_access() {
    if !fixtures::isolated_ready(
        "home_latest_respects_reader_exclusions_without_changing_public_access",
        false,
    ) {
        return;
    }
    let h = Harness::new(false).await;
    let title = "Preference &amp; &lt;script&gt;fixture&lt;/script&gt;";
    let before = h.get(&h.actor, "/").await;
    assert_eq!(before.status(), StatusCode::OK);
    assert_eq!(before.headers()["cache-control"], "no-store");
    assert!(text(before).await.contains(title));
    h.sql(&format!(
        "UPDATE books SET fandoms=ARRAY['home-private-fixture'] WHERE id={};
         INSERT INTO rec_topic_preferences(user_id,revision,excluded_fandoms)
         VALUES({},1,ARRAY['home-private-fixture'])",
        h.book, h.actor.id
    ));
    let excluded = h.get(&h.actor, "/").await;
    assert_eq!(excluded.status(), StatusCode::OK);
    assert_eq!(excluded.headers()["cache-control"], "no-store");
    assert!(!text(excluded).await.contains(title));
    assert!(text(h.get(&h.other, "/").await).await.contains(title));
    let guest = h.send("GET", "/", "", (ORIGIN, ""), "", None).await;
    assert!(text(guest).await.contains(title));
    assert_eq!(
        h.get(&h.actor, &format!("/books/{}", h.book))
            .await
            .status(),
        StatusCode::OK
    );
    h.assert_no_analytics_subject(&h.actor);
    h.cleanup();
}
