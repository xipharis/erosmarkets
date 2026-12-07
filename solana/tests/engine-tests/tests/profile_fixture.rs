//! CP14: the calibrated 5x test profile as bytes, for listings sent outside Rust (the devnet tool's `write_params`).
//! `tests/fixtures/calibrated_5x.params.bin` is exactly `bytemuck::bytes_of(&calibrated_5x())`, the bytes the CP13
//! stack writes with `write_params`. This test fails whenever the Rust profile and the file differ; regenerate the file
//! with `EROS_WRITE_FIXTURES=1 cargo test -p eros-engine-tests --test profile_fixture` only after a reviewed profile change.
//! A test fixture, not a calibration (owner decision 2026-12-05): the devnet perp labels it synthetic.
#[path = "support/profile.rs"]
mod profile;

use std::path::PathBuf;

#[test]
fn calibrated_5x_fixture_file_matches_the_rust_profile() {
    let bytes = bytemuck::bytes_of(&profile::calibrated_5x()).to_vec();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fixtures/calibrated_5x.params.bin");
    if std::env::var_os("EROS_WRITE_FIXTURES").is_some() {
        std::fs::write(&path, &bytes).unwrap();
    }
    let file = std::fs::read(&path).expect("missing fixture: run with EROS_WRITE_FIXTURES=1 once");
    assert_eq!(file.len(), bytes.len(), "fixture length differs from ParamsS");
    assert!(file == bytes, "fixture bytes differ from profile::calibrated_5x()");
}
