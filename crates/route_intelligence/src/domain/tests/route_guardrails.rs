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
