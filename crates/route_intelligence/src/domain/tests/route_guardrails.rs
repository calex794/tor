//! Isolated negative route-policy tests for registered administrative and
//! intentionally unimplemented chapter moderation endpoints.
use super::*;

#[test]
fn rec_share_admin_has_only_private_bounded_get_and_post_routes() {
    let page = classify(Some("/odmen/recommendations"), "GET");
    assert!(page.route_known);
    assert_eq!(page.traffic_surface, TrafficSurface::Admin);
    assert_eq!(page.product_area, ProductArea::Admin);
    assert_eq!(page.cost_class, CostClass::CheapRead);
    let save = classify(Some("/odmen/recommendations"), "POST");
    assert!(save.route_known);
    assert_eq!(save.traffic_surface, TrafficSurface::Admin);
    assert_eq!(save.product_area, ProductArea::Admin);
    assert_eq!(save.cost_class, CostClass::Write);
    assert!(!classify(Some("/odmen/recommendations"), "DELETE").route_known);
}

#[test]
fn home_policy_admin_has_only_exact_read_and_write_routes() {
    let path = "/odmen/promotion/home";
    for (method, cost) in [("GET", CostClass::CheapRead), ("POST", CostClass::Write)] {
        let route = classify(Some(path), method);
        assert!(route.route_known);
        assert_eq!(route.route_family, "/odmen/");
        assert_eq!(route.route_match_kind, RouteMatchKind::Exact);
        assert_eq!(route.traffic_surface, TrafficSurface::Admin);
        assert_eq!(route.product_area, ProductArea::Admin);
        assert_eq!(route.cost_class, cost);
    }
    for method in ["PUT", "PATCH", "DELETE"] {
        assert!(!classify(Some(path), method).route_known);
    }
}

#[test]
fn per_chapter_moderation_has_no_registered_routes() {
    assert!(classify(Some("/moderation/books"), "GET").route_known);
    for (route, method) in [
        ("/moderation/chapters", "GET"),
        ("/moderation/chapters/{id}/hold", "POST"),
    ] {
        assert!(
            !classify(Some(route), method).route_known,
            "chapter-level moderation is not a product capability"
        );
    }
}

#[test]
fn author_publication_preferences_are_known_dashboard_writes() {
    for (path, family) in [
        ("/me/books/{id}/settings/chapter-price", "/me/"),
        ("/me/settings/chapter-price", "/me/settings/"),
        ("/me/settings/delayed-publication", "/me/settings/"),
    ] {
        let route = classify(Some(path), "POST");
        assert!(route.route_known);
        assert_eq!(route.route_family, family);
        assert!(!classify(Some(path), "GET").route_known);
        assert_eq!(route.product_area, ProductArea::Dashboard);
        assert_eq!(route.cost_class, CostClass::Write);
    }
}

#[test]
fn encrypted_free_grant_is_a_bounded_expensive_read() {
    let path = "/api/v1/chapters/{id}/free-cipher-grant";
    let passport = classify(Some(path), "GET");
    assert!(passport.route_known);
    assert_eq!(passport.product_area, ProductArea::Reading);
    assert_eq!(passport.traffic_surface, TrafficSurface::Api);
    assert_eq!(passport.cost_class, CostClass::ExpensiveRead);
    assert!(!classify(Some(path), "POST").route_known);
}

#[test]
fn encrypted_free_image_is_a_bounded_expensive_read() {
    let path = "/api/v1/chapters/{id}/free-assets/{asset}";
    let passport = classify(Some(path), "GET");
    assert!(passport.route_known);
    assert_eq!(passport.product_area, ProductArea::Reading);
    assert_eq!(passport.traffic_surface, TrafficSurface::Api);
    assert_eq!(passport.cost_class, CostClass::ExpensiveRead);
    assert!(!classify(Some(path), "POST").route_known);
}

#[test]
fn flow_author_and_commerce_reports_are_expensive_get_only() {
    for (path, area) in [
        ("/books/{id}/stats/reading", ProductArea::Dashboard),
        ("/odmen/audience/commerce", ProductArea::Admin),
    ] {
        let p = classify(Some(path), "GET");
        assert!(p.route_known);
        assert_eq!(p.cost_class, CostClass::ExpensiveRead);
        assert_eq!(p.product_area, area);
        assert!(!classify(Some(path), "POST").route_known);
    }
}

#[test]
fn panda_delivery_is_exact_internal_write_only() {
    for path in [
        "/internal/panda/v1/delivery/claim",
        "/internal/panda/v1/delivery/begin",
        "/internal/panda/v1/delivery/record",
    ] {
        let route = classify(Some(path), "POST");
        assert!(route.route_known);
        assert_eq!(route.route_family, "/internal/panda/");
        assert_eq!(route.route_match_kind, RouteMatchKind::Exact);
        assert_eq!(route.traffic_surface, TrafficSurface::Internal);
        assert_eq!(route.product_area, ProductArea::System);
        assert_eq!(route.cost_class, CostClass::Write);
        for method in ["GET", "HEAD", "PUT", "DELETE"] {
            assert!(!classify(Some(path), method).route_known);
        }
    }
    assert!(!classify(Some("/internal/panda/v1/delivery/send"), "POST").route_known);
}
