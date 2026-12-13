//! Replay the exact diagnostic runtime index implementation.
#[path = "../../../crates/ads/src/repositories/editorial/home_rank/bitmap.rs"]
mod bitmap;
#[path = "../../../crates/ads/src/repositories/editorial/home_rank/model.rs"]
mod model;
mod pg_bridge;
#[path = "../../../crates/ads/src/repositories/editorial/home_rank/ranked.rs"]
mod ranked;
mod resident;
#[path = "../../../crates/ads/src/repositories/editorial/home_rank/select.rs"]
mod select;

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--pg-bridge") => pg_bridge::run(),
        Some("--resident") => resident::run(),
        _ => panic!("missing diagnostic mode"),
    }
}
