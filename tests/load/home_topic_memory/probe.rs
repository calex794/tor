//! Compile the exact checked-out selector and test-only retrieval with rustc.
#[path = "../../../crates/ads/src/repositories/editorial/home_rank/bitmap.rs"]
mod bitmap;
#[path = "../../../crates/ads/src/repositories/editorial/home_rank/blocks.rs"]
mod blocks;
#[path = "../../../crates/ads/src/repositories/editorial/home_rank/compact.rs"]
mod compact;
#[path = "../../../crates/ads/src/repositories/editorial/home_rank/model.rs"]
mod model;
#[path = "../../../crates/ads/src/repositories/editorial/home_rank/ranked.rs"]
mod ranked;
#[path = "../../../crates/ads/src/repositories/editorial/home_rank/select.rs"]
mod select;
