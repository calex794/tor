//! The generated dispatch and registry must track the exact declaration order.
#[path = "../build_support/route_registry.rs"]
mod codegen;

use std::path::Path;
use tor_route_intelligence::{classify, registry};

const READ: &str = "/books/{id}\tGET\t/books/\tPrefix\tPage\tReading\tRead\n";
const WRITE: &str = "/login\tPOST\t/login/\tExact\tPage\tAuth\tWrite\n";

#[test]
fn reordered_declarations_cannot_create_swapped_indices() {
    for input in [format!("{READ}{WRITE}"), format!("{WRITE}{READ}")] {
        let rows = codegen::parse(&input).unwrap();
        let (table, dispatch) = codegen::render(&rows);
        for (index, row) in rows.iter().enumerate() {
            assert!(dispatch.contains(&format!(
                "(Some({:?}), {:?}) => Some({index}),",
                row.template, row.method
            )));
        }
        let expected = rows
            .iter()
            .map(|row| {
                format!("RouteRegistration::new({:?}, {:?}", row.template, row.method)
            })
            .collect::<Vec<_>>();
        assert!(table.find(&expected[0]).unwrap() < table.find(&expected[1]).unwrap());
    }
}

#[test]
fn malformed_and_duplicate_rows_fail_generation() {
    for input in [
        String::new(),
        format!("{READ}{READ}"),
        READ.replace("/books/\t", "/books/{id}/\t"),
        WRITE.replace("\tWrite", "\tFree"),
        READ.replace("\tPage", "\tUnknown"),
        READ.replace("\tRead", "\tRead; arbitrary_code"),
        READ.replace("\tGET", "\tHEAD"),
    ] {
        assert!(codegen::parse(&input).is_err(), "{input}");
    }
}

#[test]
fn generated_files_and_runtime_match_all_declarations() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("route_registry");
    let rows = codegen::load(&root).unwrap();
    let (table, dispatch) = codegen::render(&rows);
    assert_eq!(table, include_str!(concat!(env!("OUT_DIR"), "/ril_registry.rs")));
    assert_eq!(
        dispatch,
        include_str!(concat!(env!("OUT_DIR"), "/ril_classifier.rs"))
    );
    assert_eq!(rows.len(), registry().len());
    for (row, route) in rows.iter().zip(registry()) {
        assert_eq!(row.template, route.template);
        assert_eq!(row.method, route.method);
        assert_eq!(row.family, route.family);
        let passport = classify(Some(route.template), route.method);
        assert!(passport.route_known);
        assert_eq!(passport.route_family, route.family);
        assert_eq!(passport.route_match_kind, route.match_kind);
        assert_eq!(passport.traffic_surface, route.surface);
        assert_eq!(passport.product_area, route.area);
        assert_eq!(passport.cost_class, route.cost);
        assert_eq!(passport.risk_hint, route.risk);
        if route.method == "GET" {
            assert_eq!(classify(Some(route.template), "HEAD"), passport);
        }
    }
    assert!(!classify(None, "GET").route_known);
    assert!(!classify(Some("/books/123"), "GET").route_known);
}
