//! Static, allocation-free classification generated from the same route data.
//! Takes Axum's MatchedPath template, NEVER a raw request path.
//! HEAD is equivalent to GET for classification; Axum enforces the HTTP method.
use super::*;

include!(concat!(env!("OUT_DIR"), "/ril_classifier.rs"));
