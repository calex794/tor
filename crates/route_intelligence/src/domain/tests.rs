use super::*;
use std::collections::HashSet;
#[test]
fn registry_is_finite_and_classifies_each_declared_method() {
    let mut unique = HashSet::new();
    for registered in registry() {
        assert!(unique.insert((registered.template, registered.method)));
        let p = classify(Some(registered.template), registered.method);
        assert!(p.route_known, "{:?}", registered);
        assert_eq!(p.route_family, registered.family);
        assert_eq!(p.route_match_kind, registered.match_kind);
        assert_eq!(p.traffic_surface, registered.surface);
        assert_eq!(p.product_area, registered.area);
        assert_eq!(p.cost_class, registered.cost);
        assert_eq!(p.risk_hint, registered.risk);
        assert_eq!(p.ril_taxonomy_version, RIL_TAXONOMY_VERSION);
        assert_eq!(p.ril_classifier_version, RIL_CLASSIFIER_VERSION);
        assert_eq!(
            p.route_known_definition_version,
            ROUTE_KNOWN_DEFINITION_VERSION
        );
    }
    // C-08 adds reviewed session-bound FREE open acknowledgement.
    // S3-ADMIN adds a reviewed GET/POST connection profile.
    // AUTH-04b adds two reviewed administrator session routes.
    // AUTH-UI-01 adds the integrity-pinned dialog asset; MAIL-01 adds four routes.
    // AUTH-PROFILE-04a plus two reviewed mail activation routes.
    // Includes guest preference, mail resend, administrator traffic and refund rejection routes.
    // HOME-05F3 adds exact administrator GET/POST policy routes.
    assert_eq!(unique.len(), 487);
}

#[test]
fn home_policy_admin_has_only_reviewed_get_and_post_routes() {
    let path = "/odmen/promotion/home";
    let get = classify(Some(path), "GET");
    let post = classify(Some(path), "POST");
    assert!(get.route_known && post.route_known);
    for passport in [get, post] {
        assert_eq!(passport.traffic_surface, TrafficSurface::Admin);
        assert_eq!(passport.product_area, ProductArea::Admin);
        assert_eq!(passport.route_family, "/odmen/");
    }
    assert_eq!(classify(Some(path), "GET").cost_class, CostClass::CheapRead);
    assert_eq!(classify(Some(path), "POST").cost_class, CostClass::Write);
    assert!(!classify(Some(path), "DELETE").route_known);
    assert!(!classify(Some("/odmen/promotion/home/extra"), "GET").route_known);
}
#[path = "tests/route_guardrails.rs"]
mod route_guardrails;
#[test]
fn public_private_and_write_routes_are_distinct() {
    assert_eq!(
        classify(Some("/read/{id}/want-continuation"), "POST").cost_class,
        CostClass::Write
    );
    let organic_post = classify(Some("/api/v1/discovery/activate"), "POST");
    let organic_asset = classify(Some("/assets/organic_discovery.js"), "GET");
    let free_reader_asset = classify(Some("/assets/newboo-free-reader.js"), "GET");
    assert!(free_reader_asset.route_known);
    assert_eq!(free_reader_asset.traffic_surface, TrafficSurface::Static);
    assert_eq!(free_reader_asset.cost_class, CostClass::Free);
    assert!(!classify(Some("/assets/newboo-free-reader.js"), "POST").route_known);
    assert!(organic_post.route_known && organic_asset.route_known);
    assert_eq!(organic_post.cost_class, CostClass::Write);
    assert_eq!(organic_post.product_area, ProductArea::Recommendations);
    assert_eq!(organic_asset.traffic_surface, TrafficSurface::Static);
    let like_get = classify(Some("/books/{id}/like"), "GET");
    let like_post = classify(Some("/books/{id}/like"), "POST");
    assert_eq!(like_get.cost_class, CostClass::CheapRead);
    assert_eq!(like_post.cost_class, CostClass::Write);
    assert_eq!(like_post.route_family, "/books/");
    let get = classify(Some("/login"), "GET");
    let post = classify(Some("/login"), "POST");
    assert_eq!(get.product_area, ProductArea::Auth);
    assert_eq!(get.cost_class, CostClass::CheapRead);
    assert_eq!(post.cost_class, CostClass::Write);
    assert_eq!(
        classify(Some("/read/{id}/place"), "POST").cost_class,
        CostClass::Write
    );
    assert_eq!(
        classify(Some("/read/{id}/complete"), "POST").cost_class,
        CostClass::Write
    );
    assert_eq!(
        classify(Some("/api/v1/me/progress/purchased/complete"), "GET").cost_class,
        CostClass::CheapRead
    );
    assert_eq!(
        classify(Some("/api/v1/me/progress/purchased/complete"), "POST").cost_class,
        CostClass::Write
    );
    assert_eq!(
        classify(Some("/me/library"), "GET").product_area,
        ProductArea::Reading
    );
    assert_eq!(
        classify(Some("/me/purchases"), "GET").product_area,
        ProductArea::Reading
    );
    assert_eq!(
        classify(Some("/me/books"), "GET").product_area,
        ProductArea::Dashboard
    );
    assert_eq!(
        classify(Some("/me/books"), "POST").cost_class,
        CostClass::Write
    );
    assert_eq!(classify(Some("/me/books/{id}"), "GET").route_family, "/me/");
    assert_eq!(
        classify(Some("/me/books/{id}/settings/sources"), "GET").cost_class,
        CostClass::CheapRead
    );
    assert_eq!(
        classify(Some("/me/books/{id}/settings/sources"), "POST").cost_class,
        CostClass::Write
    );
    assert_eq!(
        classify(Some("/me/books/{id}/chapters/{chapter_id}/release"), "GET").cost_class,
        CostClass::CheapRead
    );
    assert_eq!(
        classify(Some("/me/books/{id}/chapters/{chapter_id}/release"), "POST").cost_class,
        CostClass::Write
    );
    let draft_get = classify(Some("/me/books/{id}/chapters/{chapter_id}/edit"), "GET");
    let draft_post = classify(Some("/me/books/{id}/chapters/{chapter_id}/edit"), "POST");
    assert_eq!(draft_get.route_family, "/me/");
    assert_eq!(draft_get.cost_class, CostClass::CheapRead);
    assert_eq!(draft_post.route_family, "/me/");
    assert_eq!(draft_post.cost_class, CostClass::Write);
    assert_eq!(
        classify(Some("/me/books/{id}/chapters/new"), "GET").product_area,
        ProductArea::Dashboard
    );
    assert_eq!(
        classify(Some("/me/books/{id}/chapters"), "POST").cost_class,
        CostClass::Write
    );
    assert_eq!(
        classify(Some("/me/books/{id}/publish"), "POST").cost_class,
        CostClass::Write
    );
    assert_eq!(
        classify(Some("/api/v1/books"), "GET").traffic_surface,
        TrafficSurface::Api
    );
    assert_eq!(
        classify(Some("/catalog"), "HEAD").cost_class,
        CostClass::CheapRead
    );
}
#[test]
fn unknown_and_unregistered_method_never_get_normal_labels() {
    for (route, method) in [
        (Some("/odmen/secret/{id}"), "GET"),
        (Some("/read/{id}"), "POST"),
        (Some("/login"), "DELETE"),
        (None, "GET"),
        (Some("/books/123456"), "GET"), // raw paths cannot masquerade as MatchedPath
    ] {
        let p = classify(route, method);
        assert!(!p.route_known);
        assert_eq!(p.route_family, "/unknown/");
        assert_eq!(p.route_decision, RouteDecision::Diagnostics);
        assert_eq!(p.route_match_kind, RouteMatchKind::Unknown);
        assert_ne!(p.risk_hint, RiskHint::Normal);
    }
}
#[test]
fn one_hundred_thousand_ids_do_not_create_new_label_series() {
    // Axum reports this STATIC template for every /books/<id>.
    let unique_families: HashSet<_> = (0..100_000_u64)
        .map(|_| {
            let p = classify(Some("/books/{id}"), "GET");
            assert_eq!(p.route_match_kind, RouteMatchKind::Prefix);
            (
                p.route_family,
                p.product_area.as_str(),
                p.cost_class.as_str(),
            )
        })
        .collect();
    assert_eq!(unique_families.len(), 1);
    assert_eq!(unique_families.into_iter().next().unwrap().0, "/books/");
}
#[test]
fn bounded_latency_and_status_buckets() {
    let p = classify(Some("/api/v1/books"), "GET");
    assert_eq!(
        RouteObservation::new(p, 200, Duration::from_millis(1)).status_bucket,
        StatusBucket::Success
    );
    assert_eq!(
        RouteObservation::new(p, 404, Duration::from_millis(20)).latency_bucket,
        LatencyBucket::Under100Ms
    );
    assert_eq!(
        RouteObservation::new(p, 503, Duration::from_secs(3)).latency_bucket,
        LatencyBucket::Slow
    );
    assert_eq!(
        RouteObservation::new(p, 503, Duration::from_secs(3)).status_bucket,
        StatusBucket::ServerError
    );
}
#[test]
fn passports_cannot_embed_query_or_user_values() {
    let p = classify(Some("/books/{id}"), "GET");
    let s = format!("{p:?}");
    assert!(!s.contains("access_token"));
    assert!(!s.contains("presigned"));
    assert!(!s.contains("book_slug"));
    assert_eq!(p.route_family, "/books/");
}
#[test]
fn f_05_private_ranking_routes_are_known_bounded_and_not_catalog_events() {
    for (template, method, surface, cost) in [
        (
            "/me/rankings",
            "GET",
            TrafficSurface::PublicPage,
            CostClass::CheapRead,
        ),
        (
            "/me/rankings/choice",
            "POST",
            TrafficSurface::PublicPage,
            CostClass::Write,
        ),
        (
            "/me/rankings/resume",
            "POST",
            TrafficSurface::PublicPage,
            CostClass::Write,
        ),
        (
            "/api/v1/me/rankings",
            "GET",
            TrafficSurface::Api,
            CostClass::CheapRead,
        ),
        (
            "/api/v1/me/rankings/choice",
            "POST",
            TrafficSurface::Api,
            CostClass::Write,
        ),
        (
            "/api/v1/me/rankings/resume",
            "POST",
            TrafficSurface::Api,
            CostClass::Write,
        ),
    ] {
        let route = classify(Some(template), method);
        assert!(route.route_known, "{template} must have RIL taxonomy");
        assert_eq!(route.product_area, ProductArea::Recommendations);
        assert_eq!(route.traffic_surface, surface);
        assert_eq!(route.cost_class, cost);
        assert_eq!(route.risk_hint, RiskHint::Normal);
        assert_ne!(route.route_family, "/unknown/");
    }
    assert!(!classify(Some("/api/v1/me/rankings"), "POST").route_known);
}

#[test]
fn e_08_private_member_preview_is_read_only_mail_route() {
    let page = classify(Some("/me/books/{id}/preview"), "GET");
    assert!(page.route_known);
    assert_eq!(page.product_area, ProductArea::Mail);
    assert_eq!(page.cost_class, CostClass::CheapRead);
    assert!(!classify(Some("/me/books/{id}/preview"), "POST").route_known);
}

#[test]
fn e_08_admin_room_read_routes_are_audited_and_read_only() {
    for template in [
        "/odmen/mail/groups",
        "/odmen/mail/groups/{id}",
        "/odmen/mail/book-rooms",
        "/odmen/mail/book-rooms/{id}",
    ] {
        let route = classify(Some(template), "GET");
        assert!(route.route_known);
        assert_eq!(route.traffic_surface, TrafficSurface::Admin);
        assert_eq!(route.product_area, ProductArea::Admin);
        assert_eq!(route.cost_class, CostClass::CheapRead);
        assert!(!classify(Some(template), "POST").route_known);
    }
}

#[test]
fn s049_share_report_routes_are_admin_traffic_without_any_public_alias() {
    for (template, method) in [
        ("/odmen/recommendation-reports", "GET"),
        ("/odmen/recommendation-reports/{share_id}/decision", "POST"),
    ] {
        let route = classify(Some(template), method);
        assert!(route.route_known);
        assert_eq!(route.traffic_surface, TrafficSurface::Admin);
        assert_eq!(route.product_area, ProductArea::Admin);
    }
    assert!(!classify(Some("/odmen/recommendation-reports"), "POST").route_known);
}

#[test]
fn s049_book_complaint_routes_are_classified_and_admin_only_on_private_surface() {
    for (template, method) in [
        ("/books/{id}/report", "GET"),
        ("/books/{id}/report", "POST"),
    ] {
        let route = classify(Some(template), method);
        assert!(route.route_known);
        assert_eq!(route.traffic_surface, TrafficSurface::PublicPage);
        assert_eq!(route.product_area, ProductArea::Social);
    }
    for (template, method) in [
        ("/odmen/book-reports", "GET"),
        ("/odmen/book-reports/{report_id}/decision", "POST"),
    ] {
        let route = classify(Some(template), method);
        assert!(route.route_known);
        assert_eq!(route.traffic_surface, TrafficSurface::Admin);
        assert_eq!(route.product_area, ProductArea::Admin);
    }
    assert!(!classify(Some("/odmen/book-reports"), "POST").route_known);
}

#[test]
fn s049_comment_appeal_private_and_independent_admin_routes_are_distinct() {
    for (template, method) in [
        ("/me/comment-appeals", "GET"),
        ("/me/comment-appeals/{hide_event_id}", "POST"),
    ] {
        let r = classify(Some(template), method);
        assert!(r.route_known);
        assert_eq!(r.traffic_surface, TrafficSurface::PublicPage);
        assert_eq!(r.product_area, ProductArea::Dashboard);
    }
    for (template, method) in [
        ("/odmen/book-comment-appeals", "GET"),
        ("/odmen/book-comment-appeals/{appeal_id}/decision", "POST"),
    ] {
        let r = classify(Some(template), method);
        assert!(r.route_known);
        assert_eq!(r.traffic_surface, TrafficSurface::Admin);
        assert_eq!(r.product_area, ProductArea::Admin);
    }
    assert!(!classify(Some("/odmen/book-comment-appeals"), "POST").route_known);
}

#[test]
fn s049_paid_comment_reports_are_administrator_only_routes() {
    for (template, method) in [
        ("/odmen/paid-comment-reports", "GET"),
        ("/odmen/paid-comment-reports/{report_id}/decision", "POST"),
    ] {
        let route = classify(Some(template), method);
        assert!(route.route_known);
        assert_eq!(route.traffic_surface, TrafficSurface::Admin);
        assert_eq!(route.product_area, ProductArea::Admin);
    }
    assert!(!classify(Some("/odmen/paid-comment-reports"), "POST").route_known);
}

#[test]
fn s049_paid_appeals_author_and_independent_admin_routes_are_distinct() {
    for (template, method) in [
        ("/me/paid-comment-appeals", "GET"),
        ("/me/paid-comment-appeals/{hide_event_id}", "POST"),
    ] {
        let route = classify(Some(template), method);
        assert!(route.route_known);
        assert_eq!(route.traffic_surface, TrafficSurface::PublicPage);
        assert_eq!(route.product_area, ProductArea::Dashboard);
    }
    for (template, method) in [
        ("/odmen/paid-comment-appeals", "GET"),
        ("/odmen/paid-comment-appeals/{appeal_id}/decision", "POST"),
    ] {
        let route = classify(Some(template), method);
        assert!(route.route_known);
        assert_eq!(route.traffic_surface, TrafficSurface::Admin);
        assert_eq!(route.product_area, ProductArea::Admin);
    }
    assert!(!classify(Some("/odmen/paid-comment-appeals"), "POST").route_known);
}

#[test]
fn s049_free_comment_report_route_is_reader_scoped_not_administrator() {
    for method in ["GET", "POST"] {
        let route = classify(
            Some("/reader/{chapter_id}/comments/{comment_id}/report"),
            method,
        );
        assert!(route.route_known);
        assert_eq!(route.traffic_surface, TrafficSurface::PublicPage);
        assert_eq!(route.product_area, ProductArea::Social);
    }
}

#[test]
fn s049_free_comment_admin_review_routes_are_not_general_moderator_routes() {
    for (template, method) in [
        ("/odmen/free-comment-reports", "GET"),
        ("/odmen/free-comment-reports/{report_id}/decision", "POST"),
    ] {
        let route = classify(Some(template), method);
        assert!(route.route_known);
        assert_eq!(route.traffic_surface, TrafficSurface::Admin);
        assert_eq!(route.product_area, ProductArea::Admin);
    }
    assert!(!classify(Some("/odmen/free-comment-reports"), "POST").route_known);
}

#[test]
fn s049_independent_free_comment_appeals_route_guard_distinction() {
    for (template, method) in [
        ("/me/free-comment-appeals", "GET"),
        ("/me/free-comment-appeals/{hide_event_id}", "POST"),
    ] {
        let route = classify(Some(template), method);
        assert!(route.route_known);
        assert_eq!(route.traffic_surface, TrafficSurface::PublicPage);
        assert_eq!(route.product_area, ProductArea::Dashboard);
    }
    for (template, method) in [
        ("/odmen/free-comment-appeals", "GET"),
        ("/odmen/free-comment-appeals/{appeal_id}/decision", "POST"),
    ] {
        let route = classify(Some(template), method);
        assert!(route.route_known);
        assert_eq!(route.traffic_surface, TrafficSurface::Admin);
        assert_eq!(route.product_area, ProductArea::Admin);
    }
    assert!(!classify(Some("/odmen/free-comment-appeals"), "POST").route_known);
}

#[test]
fn g_07_administrator_dead_letter_retry_is_write_only_admin_traffic() {
    let route = "/api/v1/odmen/jobs/{id}/retry";
    let passport = classify(Some(route), "POST");
    assert!(passport.route_known);
    assert_eq!(passport.traffic_surface, TrafficSurface::Admin);
    assert_eq!(passport.product_area, ProductArea::Admin);
    assert_eq!(passport.cost_class, CostClass::Write);
    assert!(!classify(Some(route), "GET").route_known);
}

#[test]
fn s036_refunds_are_administrator_only_not_buyer_self_service() {
    for method in ["GET", "POST"] {
        assert!(!classify(Some("/me/refunds"), method).route_known);
    }
    for (template, method) in [
        ("/odmen/finance/refunds", "GET"),
        ("/odmen/finance/refunds/user/{id}", "GET"),
        ("/odmen/finance/refunds/prepare", "POST"),
        ("/odmen/finance/refunds/approve", "POST"),
    ] {
        let route = classify(Some(template), method);
        assert!(route.route_known);
        assert_eq!(route.traffic_surface, TrafficSurface::Admin);
        assert_eq!(route.product_area, ProductArea::Billing);
    }
}

#[test]
fn s039_admin_quote_is_private_read_without_an_http_post() {
    let quote = classify(Some("/odmen/finance/payouts/{id}/quote"), "GET");
    assert!(quote.route_known);
    assert_eq!(quote.traffic_surface, TrafficSurface::Admin);
    assert_eq!(quote.cost_class, CostClass::CheapRead);
    assert!(!classify(Some("/odmen/finance/payouts/{id}/quote"), "POST").route_known);
}

#[test]
fn audience_books_is_an_exact_read_only_administrator_route() {
    let route = classify(Some("/odmen/audience/books"), "GET");
    assert!(route.route_known);
    assert_eq!(route.traffic_surface, TrafficSurface::Admin);
    assert_eq!(route.product_area, ProductArea::Admin);
    assert_eq!(route.route_match_kind, RouteMatchKind::Exact);
    assert_eq!(route.cost_class, CostClass::ExpensiveRead);
    for (template, method) in [
        ("/odmen/audience/books", "POST"),
        ("/odmen/audience/books/export", "GET"),
        ("/odmen/audience/export", "GET"),
    ] {
        assert!(!classify(Some(template), method).route_known);
    }
}

#[test]
fn audience_groups_is_an_exact_read_only_administrator_route() {
    let route = classify(Some("/odmen/audience/groups"), "GET");
    assert!(route.route_known);
    assert_eq!(route.traffic_surface, TrafficSurface::Admin);
    assert_eq!(route.product_area, ProductArea::Admin);
    assert_eq!(route.route_match_kind, RouteMatchKind::Exact);
    assert_eq!(route.cost_class, CostClass::ExpensiveRead);
    for (template, method) in [
        ("/odmen/audience/groups", "POST"),
        ("/odmen/audience/groups/export", "GET"),
    ] {
        assert!(!classify(Some(template), method).route_known);
    }
}

#[test]
fn audience_returns_is_an_exact_read_only_administrator_route() {
    let route = classify(Some("/odmen/audience/returns"), "GET");
    assert!(route.route_known);
    assert_eq!(route.traffic_surface, TrafficSurface::Admin);
    assert_eq!(route.product_area, ProductArea::Admin);
    assert_eq!(route.route_match_kind, RouteMatchKind::Exact);
    assert_eq!(route.cost_class, CostClass::ExpensiveRead);
    for (template, method) in [
        ("/odmen/audience/returns", "POST"),
        ("/odmen/audience/returns/export", "GET"),
        ("/odmen/audience/returns/{user_id}", "GET"),
    ] {
        assert!(!classify(Some(template), method).route_known);
    }
}

#[test]
fn g09_storage_reconciliation_is_admin_only_and_mutations_are_classified() {
    let read = classify(Some("/odmen/storage/g09"), "GET");
    let action = classify(
        Some("/odmen/storage/g09/{direction}/{scope}/{action}"),
        "POST",
    );
    assert!(read.route_known && action.route_known);
    assert_eq!(read.traffic_surface, TrafficSurface::Admin);
    assert_eq!(action.traffic_surface, TrafficSurface::Admin);
    assert_eq!(read.product_area, ProductArea::Admin);
    assert_eq!(action.product_area, ProductArea::Admin);
    assert_eq!(read.cost_class, CostClass::CheapRead);
    assert_eq!(action.cost_class, CostClass::Write);
    assert!(!classify(Some("/odmen/storage/g09"), "POST").route_known);
    assert!(
        !classify(
            Some("/odmen/storage/g09/{direction}/{scope}/{action}"),
            "GET"
        )
        .route_known
    );
}

#[test]
fn canonical_reading_admin_route_has_no_public_or_write_alias() {
    let route = classify(Some("/odmen/audience/reading"), "GET");
    assert!(route.route_known);
    assert_eq!(route.traffic_surface, TrafficSurface::Admin);
    assert_eq!(route.cost_class, CostClass::ExpensiveRead);
    for (path, method) in [
        ("/odmen/audience/reading", "POST"),
        ("/odmen/audience/reading/export", "GET"),
        ("/odmen/audience/reading/{user_id}", "GET"),
    ] {
        assert!(!classify(Some(path), method).route_known);
    }
}

#[test]
fn contextual_model_controls_are_exact_admin_routes_not_reader_events() {
    for path in [
        "/api/v1/odmen/recommendations/contextual",
        "/odmen/recommendations/contextual",
    ] {
        for (method, cost) in [("GET", CostClass::CheapRead), ("POST", CostClass::Write)] {
            let route = classify(Some(path), method);
            assert!(route.route_known);
            assert_eq!(route.traffic_surface, TrafficSurface::Admin);
            assert_eq!(route.cost_class, cost);
            assert_eq!(route.route_match_kind, RouteMatchKind::Exact);
        }
        assert!(!classify(Some(path), "DELETE").route_known);
    }
    assert!(!classify(Some("/api/v1/recommendations/contextual"), "POST").route_known);
}

#[test]
fn search_analytics_has_only_two_exact_private_routes() {
    for (path, method, cost) in [
        ("/odmen/audience/seo", "GET", CostClass::ExpensiveRead),
        ("/odmen/audience/seo/refresh", "POST", CostClass::Write),
    ] {
        let p = classify(Some(path), method);
        assert!(p.route_known);
        assert_eq!(p.traffic_surface, TrafficSurface::Admin);
        assert_eq!(p.route_match_kind, RouteMatchKind::Exact);
        assert_eq!(p.cost_class, cost);
    }
    for (path, method) in [
        ("/odmen/audience/seo", "POST"),
        ("/odmen/audience/seo/refresh", "GET"),
        ("/odmen/audience/seo/export", "GET"),
    ] {
        assert!(!classify(Some(path), method).route_known);
    }
}

#[test]
fn s039_admin_post_is_exact_internal_wallet_write() {
    let post = classify(Some("/odmen/finance/payouts/{id}/post"), "POST");
    assert!(post.route_known);
    assert_eq!(post.traffic_surface, TrafficSurface::Admin);
    assert_eq!(post.product_area, ProductArea::Admin);
    assert_eq!(post.cost_class, CostClass::Write);
    assert!(!classify(Some("/odmen/finance/payouts/{id}/post"), "GET").route_known);
}

#[path = "tests/s349.rs"]
mod s349;
