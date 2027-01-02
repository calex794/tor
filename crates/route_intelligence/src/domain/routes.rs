use super::*;
mod classifier;
pub use classifier::classify;

use CostClass::{CheapRead as Read, Free, Write};
use ProductArea::{Auth, Catalog, Dashboard, Reading, Social, System};
use RouteMatchKind::{Exact, Prefix};
use TrafficSurface::{Api, PublicPage as Page, Service, Static};

// The data and dense indexes are generated together from route_registry/*.tsv.
// No route IDs, registry lengths or classifier arms are maintained by hand.
include!(concat!(env!("OUT_DIR"), "/ril_registry.rs"));

pub const fn registry() -> &'static [RouteRegistration] {
    &ROUTES
}
