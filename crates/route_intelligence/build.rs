//! Compile the route registry from ordered, reviewed domain declarations.
#![forbid(unsafe_code)]

#[path = "build_support/route_registry.rs"]
mod route_registry;

use std::{env, fs, path::PathBuf};

fn main() {
    let source = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("route_registry");
    // Watching the directory detects additions and removals, not only edits.
    println!("cargo:rerun-if-changed={}", source.display());
    println!("cargo:rerun-if-changed=build_support/route_registry.rs");
    let rows = route_registry::load(&source).unwrap_or_else(|error| panic!("{error}"));
    let (registry, classifier) = route_registry::render(&rows);
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(output.join("ril_registry.rs"), registry).expect("write generated RIL registry");
    fs::write(output.join("ril_classifier.rs"), classifier).expect("write generated RIL classifier");
}
