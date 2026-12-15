//! Cross-feature, HTTP/SQL-independent contracts owned by integration lane I.
#![forbid(unsafe_code)]
pub mod access;
pub mod audience;
pub mod auth;
pub mod drop_pack;
pub mod exposure;
pub mod flow;
pub mod guest_prefix;
pub mod guest_reading;
pub mod mail;
pub mod paid_delivery;
pub mod reader_manifest;
pub mod reader_text;
pub mod recommendation;
