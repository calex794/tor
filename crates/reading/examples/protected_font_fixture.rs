//! Offline acceptance fixture for actual, operator-provided NEwBOO fonts.
//! No application route or user/chapter data is involved.
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use tor_reading::{
    domain::protected_text::PROFILE_COUNT,
    repositories::protected_fonts::FontCatalog,
};

fn main() {
    let root = PathBuf::from(std::env::args_os().nth(1).expect("absolute font directory"));
    let catalog = FontCatalog::load(&root).unwrap_or_else(|error| {
        panic!("private catalog rejected: {error:?}");
    });
    let sample = "Жёлтый ёж, Щука, A Z 19 — «текст» № € ₽.";
    let mut fixtures = Vec::with_capacity(PROFILE_COUNT);
    for index in 0..PROFILE_COUNT {
        let font = catalog.get(index).expect("complete catalog");
        let html = font.render(sample).expect("supported fixture");
        assert!(!html.contains("Жёлтый"));
        fixtures.push(serde_json::json!({
            "id": font.id(),
            "html": html,
            "size": font.bytes().len(),
            "sha256": hex::encode(Sha256::digest(font.bytes())),
        }));
    }
    assert!(catalog.get(PROFILE_COUNT).is_none());
    println!(
        "{}",
        serde_json::json!({
            "profile_count": PROFILE_COUNT,
            "total_bytes": catalog.total_bytes(),
            "fixtures": fixtures,
        })
    );
}
