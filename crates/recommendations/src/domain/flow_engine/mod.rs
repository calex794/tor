//! Bounded page protocol primitives. The collector owns durable admission and projection.
pub mod audience;
pub mod heartbeat;
pub mod manifest;
pub mod projection;
pub mod reading_session;
pub mod wire;
pub mod witness;
