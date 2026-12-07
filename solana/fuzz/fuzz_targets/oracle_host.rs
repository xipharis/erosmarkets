//! The listing rules' byte parsers (`eros-oracle-core::host`, rule 3 and 4 inputs): no input may
//! panic, and the outputs keep their documented shape.
#![no_main]
#![allow(clippy::arithmetic_side_effects)]

use eros_oracle_core::host::*;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let cut = usize::from(*data.first().unwrap_or(&0)).min(data.len());
    let (a, b) = data.split_at(cut);
    let _ = is_valid_host(a);
    let (_code, host) = host_of(a);
    // The host is a slice of the URL.
    assert!(host.len() <= a.len());
    let _ = check_template(a);
    let _ = is_valid_url_param(b);
    let from = usize::from(*data.get(1).unwrap_or(&0));
    if let Some(i) = index_of(a, b, from) {
        assert!(i >= from && a.get(i..i + b.len()) == Some(b));
    }
    let _ = substitute(a, b);
});
