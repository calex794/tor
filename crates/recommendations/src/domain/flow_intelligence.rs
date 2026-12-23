//! Bounded estimation primitives. No collector, runtime feature flag or storage.
mod audience;
pub use audience::{AudienceSketch, ReachSketch, Scope, DEFAULT_REACH_PRECISION};
